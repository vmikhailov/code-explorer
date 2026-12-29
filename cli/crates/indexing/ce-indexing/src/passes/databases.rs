//! Stage 5.6f: `Query` deduplication, `DbSchema` materialization, and `Project -> Database` links.

use ce_ontology::{
    DbSchemaProps, EdgeData, GraphNode, NodeData, NodeKind, RelationshipKind, UsesDbEdgeProps,
};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::graph::NodeIdx;
use crate::ids;
use crate::passes::{GraphPass, PassContext, PassStats};

pub struct DatabasesPass;

impl GraphPass for DatabasesPass {
    fn name(&self) -> &'static str {
        "5.6f_databases"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let mut stats = PassStats::default();
        let prof = ctx.profile_enabled();
        let t0 = std::time::Instant::now();

        // 0. Normalize generic connection-key Database nodes (`DefaultConnection`, `*ConnectionString`)
        //    to their concrete DB names (`orders_db`, `billing_db`) and merge alias duplicates.
        normalize_and_merge_databases(ctx, &mut stats);
        prune_system_catalog_tables_and_schemas(ctx, &mut stats);
        let d0 = t0.elapsed().as_millis();
        let t1 = std::time::Instant::now();

        // 1. Deduplicate identical `Query` nodes by `sql_hash` using tombstone merge.
        let queries = ctx.graph.collect_kind(NodeKind::Query);
        let mut canonical_by_hash: FxHashMap<String, NodeIdx> = FxHashMap::default();
        for qidx in queries {
            let hash = match ctx.graph.data(qidx) {
                NodeData::Query(qp) if !qp.sql_hash.is_empty() => qp.sql_hash.clone(),
                _ => continue,
            };
            if let Some(&canonical) = canonical_by_hash.get(&hash) {
                if ctx.graph.merge_and_tombstone(qidx, canonical) {
                    stats.nodes_pruned += 1;
                }
            } else {
                canonical_by_hash.insert(hash, qidx);
            }
        }

        let d1 = t1.elapsed().as_millis();
        let t2 = std::time::Instant::now();
        // 2. Materialize `Database` nodes for non-test `DbContext` subclasses when their project
        // has no config/explicit `Database` linked yet.
        // (`DbSchema` nodes are materialized once in `link_tables_to_databases` so tables bound
        // to a concrete database do not also get a second orphaned `DbSchema` node.)
        materialize_dbcontext_databases(ctx, &mut stats);
        materialize_const_conn_str_databases(ctx, &mut stats);

        // 3. Consolidate generic ORM database placeholders (e.g. `TypeORM`, `Sequelize`) into
        //    per-project concrete `{Engine}.{project}` `Database` nodes (matching ce1 DatabaseConsolidation).
        let (_proj_inferred_engines, direct_proj_inferred_engines, file_imported_engines_by_proj) =
            consolidate_generic_orm_databases_inner(ctx, &mut stats);

        // Also materialize per-project `{Engine}.{project}` databases for projects that directly
        // depend on concrete DB drivers and had no explicit `Database` node yet.
        let mut projects_with_concrete_db: FxHashSet<NodeIdx> = FxHashSet::default();
        let mut projects_with_concrete_sql_db: FxHashSet<NodeIdx> = FxHashSet::default();
        let mut concrete_db_engines_by_proj: FxHashSet<(NodeIdx, ce_ontology::DatabaseEngineKind)> =
            FxHashSet::default();
        let mut concrete_dbs_by_proj: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
        for db_idx in ctx.graph.collect_kind(NodeKind::Database) {
            let db_is_sql = is_sql_compatible_db(ctx.graph, db_idx);
            let db_eng = match ctx.graph.data(db_idx) {
                NodeData::Database(dp) => dp.engine,
                _ => None,
            };
            if let Some(p) = ctx.graph.owner_project(db_idx) {
                projects_with_concrete_db.insert(p);
                if db_is_sql {
                    projects_with_concrete_sql_db.insert(p);
                }
                if let Some(eng) = db_eng {
                    concrete_db_engines_by_proj.insert((p, eng));
                }
                let entry = concrete_dbs_by_proj.entry(p).or_default();
                if !entry.contains(&db_idx) {
                    entry.push(db_idx);
                }
            }
            for e in ctx.graph.in_edges(db_idx) {
                if let Some(p) = ctx.graph.owner_project(e.from) {
                    projects_with_concrete_db.insert(p);
                    if db_is_sql {
                        projects_with_concrete_sql_db.insert(p);
                    }
                    if let Some(eng) = db_eng {
                        concrete_db_engines_by_proj.insert((p, eng));
                    }
                    let entry = concrete_dbs_by_proj.entry(p).or_default();
                    if !entry.contains(&db_idx) {
                        entry.push(db_idx);
                    }
                }
                if ctx.graph.node(e.from).kind() == NodeKind::Project {
                    projects_with_concrete_db.insert(e.from);
                    if db_is_sql {
                        projects_with_concrete_sql_db.insert(e.from);
                    }
                    if let Some(eng) = db_eng {
                        concrete_db_engines_by_proj.insert((e.from, eng));
                    }
                    let entry = concrete_dbs_by_proj.entry(e.from).or_default();
                    if !entry.contains(&db_idx) {
                        entry.push(db_idx);
                    }
                }
            }
        }
        let mut projects_with_non_test_db_code: FxHashSet<NodeIdx> = FxHashSet::default();
        for qidx in ctx.graph.collect_kind(NodeKind::Query) {
            if !is_test_sql_node(ctx.graph, qidx)
                && let Some(p) = ctx.graph.owner_project(qidx)
            {
                projects_with_non_test_db_code.insert(p);
            }
        }
        for tidx in ctx.graph.collect_kind(NodeKind::Table) {
            if !is_test_sql_node(ctx.graph, tidx)
                && let Some(p) = ctx.graph.owner_project(tidx)
            {
                projects_with_non_test_db_code.insert(p);
            }
        }
        let mut inferred_proj_ids: Vec<NodeIdx> = direct_proj_inferred_engines.keys().copied().collect();
        inferred_proj_ids.sort_by_key(|n| n.0);
        for pidx in inferred_proj_ids {
            if is_non_runtime_or_test_project(ctx.graph, pidx) {
                continue;
            }
            let is_manifest_lib = matches!(
                ctx.graph.data(pidx),
                NodeData::Project(p)
                    if ce_ontology::domain_enums::ProjectRole::from_label(p.role.as_str())
                        == Some(ce_ontology::domain_enums::ProjectRole::Library)
            );
            let has_non_test_db_or_exec_dependent = ctx.graph.in_edges(pidx).any(|e| {
                e.kind == RelationshipKind::DependsOn
                    && matches!(
                        ctx.graph.data(e.from),
                        NodeData::Project(pp)
                            if !pp.is_test
                                && (ce_ontology::domain_enums::ProjectRole::from_label(
                                    pp.role.as_str(),
                                ) != Some(ce_ontology::domain_enums::ProjectRole::Library)
                                    || projects_with_non_test_db_code.contains(&e.from))
                    )
            });
            if is_manifest_lib
                && !has_non_test_db_or_exec_dependent
                && !projects_with_non_test_db_code.contains(&pidx)
            {
                continue;
            }
            let Some(engines) = direct_proj_inferred_engines.get(&pidx) else {
                continue;
            };
            let proj_name = ctx.graph.node(pidx).name.clone();
            let has_imported_sql_driver = file_imported_engines_by_proj
                .get(&pidx)
                .is_some_and(|v| v.iter().any(|e| e.is_sql_compatible()));
            let has_non_test_db_dependent = ctx.graph.in_edges(pidx).any(|e| {
                e.kind == RelationshipKind::DependsOn
                    && projects_with_non_test_db_code.contains(&e.from)
            });
            for &eng in engines {
                if concrete_db_engines_by_proj.contains(&(pidx, eng)) {
                    continue;
                }
                let is_file_imported = file_imported_engines_by_proj
                    .get(&pidx)
                    .is_some_and(|v| v.contains(&eng));
                // Keep cache packages (Redis/Memcached/Valkey) out of `Database` synthesis unless
                // explicitly imported as a direct client in source code.
                if eng.category() == ce_ontology::DatabaseCategoryKind::Cache && !is_file_imported {
                    continue;
                }
                // Do not synthesize a phantom database from an unused manifest package when the
                // project neither imports the driver in any non-test file nor has any non-test
                // query/table activity (directly or in a dependent project).
                if !is_file_imported
                    && !projects_with_non_test_db_code.contains(&pidx)
                    && !has_non_test_db_dependent
                {
                    continue;
                }
                // Do not synthesize a phantom SQL database from an unused manifest package when
                // the project already has a concrete SQL database from ORM config/code or imports
                // another SQL driver in source files.
                if eng.is_sql_compatible()
                    && (projects_with_concrete_sql_db.contains(&pidx) || has_imported_sql_driver)
                    && !is_file_imported
                {
                    continue;
                }
                let scoped_name = format!("{}.{proj_name}", eng.as_str());
                let (scoped_idx, inserted) = ctx.graph.add_node_or_get(GraphNode::new(
                    ids::database_id(&scoped_name),
                    scoped_name,
                    NodeData::Database(ce_ontology::DatabaseProps {
                        engine: Some(eng),
                        category: None,
                        connection_name: None,
                    }),
                ));
                if inserted {
                    stats.nodes_added += 1;
                }
                if ctx
                    .graph
                    .add_edge(
                        pidx,
                        scoped_idx,
                        RelationshipKind::UsesDb,
                        EdgeData::UsesDb(UsesDbEdgeProps {
                            via: Some("package".to_owned()),
                            provider: Some(eng.as_str().to_owned()),
                            ..Default::default()
                        }),
                    )
                    .is_some()
                {
                    stats.edges_added += 1;
                }
                projects_with_concrete_db.insert(pidx);
                concrete_db_engines_by_proj.insert((pidx, eng));
                if eng.is_sql_compatible() {
                    projects_with_concrete_sql_db.insert(pidx);
                }
                let entry = concrete_dbs_by_proj.entry(pidx).or_default();
                if !entry.contains(&scoped_idx) {
                    entry.push(scoped_idx);
                }
            }
        }

        // Projects with surviving non-test `Table` activity (outside non-runtime, browser-storage,
        // and self-framework libraries) bind to an existing dependency's concrete SQL DB when
        // available, or synthesize a project-scoped placeholder `Database.{project}` so runtime
        // services with ORM entities / SQL wrappers still retain `USES_DB` lineage.
        let mut projects_with_table_activity: FxHashSet<NodeIdx> = FxHashSet::default();
        let mut projects_with_sql_activity: FxHashSet<NodeIdx> = FxHashSet::default();
        for qidx in ctx.graph.collect_kind(NodeKind::Query) {
            if is_test_sql_node(ctx.graph, qidx) {
                continue;
            }
            if let Some(p) = ctx.graph.owner_project(qidx) {
                projects_with_sql_activity.insert(p);
            }
        }
        for tidx in ctx.graph.collect_kind(NodeKind::Table) {
            if is_test_sql_node(ctx.graph, tidx) {
                continue;
            }
            if let Some(p) = ctx.graph.owner_project(tidx) {
                projects_with_table_activity.insert(p);
                projects_with_sql_activity.insert(p);
            }
            for e in ctx.graph.in_edges(tidx) {
                if matches!(e.kind, RelationshipKind::ReadsFrom | RelationshipKind::WritesTo)
                    && !is_test_sql_node(ctx.graph, e.from)
                    && let Some(p) = ctx.graph.owner_project(e.from)
                {
                    projects_with_table_activity.insert(p);
                    projects_with_sql_activity.insert(p);
                }
            }
        }
        let mut eco_project_counts: FxHashMap<String, usize> = FxHashMap::default();
        let mut runtime_ecos: FxHashSet<String> = FxHashSet::default();
        let mut has_test_or_docs_project = false;
        for np in ctx.graph.collect_kind(NodeKind::Project) {
            let NodeData::Project(pp) = ctx.graph.data(np) else {
                continue;
            };
            if pp.is_aggregator {
                continue;
            }
            let eco_low = pp.ecosystem.trim().to_ascii_lowercase();
            *eco_project_counts.entry(eco_low.clone()).or_insert(0) += 1;
            let pr = if pp.is_test {
                ce_ontology::domain_enums::ProjectRole::TestSuite
            } else {
                ce_ontology::domain_enums::ProjectRole::from_label(
                    pp.primary_role.as_deref().unwrap_or(pp.role.as_str()),
                )
                .unwrap_or(ce_ontology::domain_enums::ProjectRole::Library)
            };
            if pr.is_runtime_workload() && !pp.is_test {
                runtime_ecos.insert(eco_low);
            }
            if matches!(
                pr,
                ce_ontology::domain_enums::ProjectRole::TestSuite
                    | ce_ontology::domain_enums::ProjectRole::Docs
            ) {
                has_test_or_docs_project = true;
            }
        }
        let has_test_or_docs_or_example_files = ctx.graph.nodes_of_kind(NodeKind::File).any(|fidx| {
            ctx.graph.is_alive(fidx)
                && (matches!(ctx.graph.data(fidx), NodeData::File(fp) if fp.is_test)
                    || ctx
                        .graph
                        .node(fidx)
                        .path
                        .as_deref()
                        .or(ctx.graph.node(fidx).file_path.as_deref())
                        .is_some_and(|p| {
                            ce_semantics::lexicon::is_generic_test_dir(p)
                                || ce_semantics::lexicon::is_non_sample_docs_or_example_path(p)
                        }))
        });

        let mut sql_proj_ids: Vec<NodeIdx> = projects_with_sql_activity.into_iter().collect();
        sql_proj_ids.sort_by_key(|n| n.0);
        for pidx in sql_proj_ids {
            if projects_with_concrete_sql_db.contains(&pidx)
                || is_non_runtime_or_test_project(ctx.graph, pidx)
            {
                continue;
            }
            // If this project depends on workspace storage/data crate(s) that already own concrete
            // SQL-compatible databases, bind to those databases instead of synthesizing a duplicate.
            let mut bound_dbs: Vec<NodeIdx> =
                collect_dependency_concrete_dbs(ctx.graph, pidx, &concrete_dbs_by_proj)
                    .into_iter()
                    .filter(|&d| is_sql_compatible_db(ctx.graph, d))
                    .collect();
            let proj_name = ctx.graph.node(pidx).name.clone();
            let (is_manifest_lib, has_lib_packaging, eco_low) =
                match ctx.graph.data(pidx) {
                    NodeData::Project(p) => {
                        let pr = ce_ontology::domain_enums::ProjectRole::from_label(
                            p.primary_role.as_deref().unwrap_or(p.role.as_str()),
                        );
                        let m_lib = p
                            .manifest_path
                            .as_deref()
                            .is_some_and(|m| !m.trim().is_empty())
                            && matches!(
                                pr,
                                Some(
                                    ce_ontology::domain_enums::ProjectRole::Library
                                        | ce_ontology::domain_enums::ProjectRole::SharedLibrary
                                )
                            );
                        let lib_pkg =
                            pr == Some(ce_ontology::domain_enums::ProjectRole::SharedLibrary)
                                || ce_semantics::lexicon::is_library_packaging_kind(&p.project_type)
                                || ctx.graph.out_edges(pidx).any(|e| {
                                    e.alive
                                        && matches!(
                                            e.kind,
                                            RelationshipKind::Contains
                                                | RelationshipKind::HasEntrypoint
                                        )
                                        && matches!(
                                            ctx.graph.data(e.to),
                                            NodeData::EntryPoint(ep)
                                                if ce_semantics::lexicon::is_library_packaging_kind(
                                                    &ep.kind
                                                )
                                        )
                                });
                        (
                            m_lib,
                            lib_pkg,
                            p.ecosystem.trim().to_ascii_lowercase(),
                        )
                    }
                    _ => (false, false, String::new()),
                };
            let pkg_ident = project_package_ident(ctx.graph, pidx);
            let pkg_is_framework =
                ce_semantics::lexicon::is_exact_known_framework_or_db_package(pkg_ident);
            let has_in_proj_deps = ctx.graph.in_edges(pidx).any(|e| {
                e.kind == RelationshipKind::DependsOn
                    && ctx.graph.is_alive(e.from)
                    && !is_non_runtime_or_test_project(ctx.graph, e.from)
            });
            if bound_dbs.is_empty() && (is_manifest_lib || has_in_proj_deps) {
                bound_dbs =
                    collect_dependent_concrete_dbs(ctx.graph, pidx, &concrete_dbs_by_proj)
                        .into_iter()
                        .filter(|&d| is_sql_compatible_db(ctx.graph, d))
                        .collect();
            }
            if !bound_dbs.is_empty() {
                for db_idx in bound_dbs {
                    let provider = db_provider_str(ctx.graph, db_idx);
                    if ctx
                        .graph
                        .add_edge(
                            pidx,
                            db_idx,
                            RelationshipKind::UsesDb,
                            EdgeData::UsesDb(UsesDbEdgeProps {
                                via: Some("sql".to_owned()),
                                provider,
                                ..Default::default()
                            }),
                        )
                        .is_some()
                    {
                        stats.edges_added += 1;
                    }
                }
                continue;
            }
            let eco_count = eco_project_counts.get(&eco_low).copied().unwrap_or(1);
            let is_tiny_standalone_fixture = !runtime_ecos.contains(&eco_low)
                && eco_count <= 2
                && !has_test_or_docs_project
                && !has_test_or_docs_or_example_files
                && !has_lib_packaging;
            if !projects_with_table_activity.contains(&pidx)
                || (is_manifest_lib && !is_tiny_standalone_fixture)
                || is_browser_storage_only_project(ctx.graph, pidx)
                || pkg_is_framework
            {
                continue;
            }
            let scoped_name = format!("Database.{proj_name}");
            let (db_idx, inserted) = ctx.graph.add_node_or_get(GraphNode::new(
                ids::database_id(&scoped_name),
                scoped_name,
                NodeData::Database(ce_ontology::DatabaseProps::default()),
            ));
            if inserted {
                stats.nodes_added += 1;
            }
            let provider = db_provider_str(ctx.graph, db_idx);
            if ctx
                .graph
                .add_edge(
                    pidx,
                    db_idx,
                    RelationshipKind::UsesDb,
                    EdgeData::UsesDb(UsesDbEdgeProps {
                        via: Some("sql".to_owned()),
                        provider,
                        ..Default::default()
                    }),
                )
                .is_some()
            {
                stats.edges_added += 1;
            }
        }

        // 3a. Consolidate synthetic per-project `{Engine}.{Project}` databases into a unique
        //     non-synthetic canonical database of the same engine (e.g. `sqlserver` or `postgres`),
        //     preventing 5+ duplicate `{Engine}.{Proj}` nodes in multi-project monorepos while
        //     keeping distinct named microservice DBs (`orders_db`, `billing_db`) separate.
        consolidate_synthetic_engine_project_dbs(ctx, &mut stats);

        // 3b. Link owning projects & SemanticStructure to every `Database` (`BELONGS_TO`, `DECLARED_IN`, `USES_DB`).
        let sem_struct = ctx.graph.get_by_id(ids::SEMANTIC_STRUCT_ID);
        let dbs = ctx.graph.collect_kind(NodeKind::Database);
        let mut db_by_name: FxHashMap<String, NodeIdx> = FxHashMap::default();
        let mut proj_dbs: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
        for &db_idx in &dbs {
            db_by_name.insert(ctx.graph.node(db_idx).name.to_ascii_lowercase(), db_idx);
            if let Some(ss) = sem_struct
                && ctx
                    .graph
                    .add_edge(ss, db_idx, RelationshipKind::Contains, EdgeData::None)
                    .is_some()
            {
                stats.edges_added += 1;
            }
            if let Some(fidx) = ctx.graph.owner_file(db_idx)
                && ctx
                    .graph
                    .add_edge(db_idx, fidx, RelationshipKind::DeclaredIn, EdgeData::None)
                    .is_some()
            {
                stats.edges_added += 1;
            }
            let mut projects: Vec<NodeIdx> = Vec::new();
            if let Some(p) = ctx.graph.owner_project(db_idx)
                && !is_infra_project(ctx.graph, p)
            {
                projects.push(p);
                if ctx
                    .graph
                    .add_edge(db_idx, p, RelationshipKind::BelongsTo, EdgeData::None)
                    .is_some()
                {
                    stats.edges_added += 1;
                }
            }
            for e in ctx.graph.in_edges(db_idx) {
                if e.kind == RelationshipKind::Deploys {
                    continue;
                }
                if let Some(p) = ctx.graph.owner_project(e.from)
                    && !is_infra_project(ctx.graph, p)
                {
                    projects.push(p);
                }
                if ctx.graph.node(e.from).kind() == NodeKind::Project
                    && !is_infra_project(ctx.graph, e.from)
                {
                    projects.push(e.from);
                }
            }
            let provider = db_provider_str(ctx.graph, db_idx);
            let via = existing_uses_db_via(ctx.graph, db_idx)
                .or_else(|| has_config_conn_name(ctx.graph, db_idx).then(|| "config".to_owned()))
                .or_else(|| Some("orm".to_owned()));
            for p in projects {
                let entry = proj_dbs.entry(p).or_default();
                if !entry.contains(&db_idx) {
                    entry.push(db_idx);
                }
                if ctx
                    .graph
                    .add_edge(
                        p,
                        db_idx,
                        RelationshipKind::UsesDb,
                        EdgeData::UsesDb(UsesDbEdgeProps {
                            via: via.clone(),
                            provider: provider.clone(),
                            ..Default::default()
                        }),
                    )
                    .is_some()
                {
                    stats.edges_added += 1;
                }
            }
        }

        // 3c. Link ORM repository/DbSet queries (`Function -[:QUERIES_DB]-> Query`) to target `Table`s
        //     via generic entity type bindings (`Member`/`Parameter` `Repository<Entity>` + `Type -[:PERSISTED_IN]-> Table`),
        //     reconcile cross-file entity-named Tables (`OrderEntity` -> `orders`), and propagate
        //     `Function -[:QUERIES_DB]-> Query -[:READS_FROM|WRITES_TO]-> Table`.
        let d2 = t2.elapsed().as_millis();
        let t3 = std::time::Instant::now();
        link_orm_queries_to_tables(ctx, &mut stats);
        let d3 = t3.elapsed().as_millis();
        let t4 = std::time::Instant::now();
        reconcile_entity_table_aliases(ctx, &mut stats);
        let d4 = t4.elapsed().as_millis();
        let t5 = std::time::Instant::now();
        link_entity_fk_references(ctx, &mut stats);
        let d5 = t5.elapsed().as_millis();
        let t6 = std::time::Instant::now();
        propagate_query_table_lineage(ctx, &mut stats);
        let d6 = t6.elapsed().as_millis();
        let t7 = std::time::Instant::now();

        // 4. Table ownership (`Project -[:OWNS]-> Table`) & canonical `Database -[:CONTAINS]-> DbSchema -[:CONTAINS]-> Table`.
        link_tables_to_databases(ctx, &dbs, &db_by_name, &proj_dbs, sem_struct, &mut stats);
        prune_test_only_databases(ctx, &mut stats);
        let d7 = t7.elapsed().as_millis();
        let t8 = std::time::Instant::now();

        // 5. Canonical cloud hosting (`Database -[:HOSTED_IN]-> Cloud`, `ExternalService -[:HOSTED_IN]-> Cloud`).
        link_cloud_providers(ctx, sem_struct, &mut stats);
        // 6. Populate rolled-up provenance (`evidence_ids`, `evidence_count`, `evidence_truncated`)
        //    on `Project -[:USES_DB]-> Database` and `Project -[:OWNS]-> Table`.
        record_project_db_rolled_up_evidence(ctx.graph);
        let d8 = t8.elapsed().as_millis();

        if prof {
            stats.push_sub_timing("norm_merge", d0 as u64, None);
            stats.push_sub_timing("dedup_queries", d1 as u64, None);
            stats.push_sub_timing("dbctx_orm_sql", d2 as u64, None);
            stats.push_sub_timing("link_orm", d3 as u64, None);
            stats.push_sub_timing("reconcile_alias", d4 as u64, None);
            stats.push_sub_timing("fk_refs", d5 as u64, None);
            stats.push_sub_timing("prop_q_lineage", d6 as u64, None);
            stats.push_sub_timing("link_tbl_db", d7 as u64, None);
            stats.push_sub_timing("link_cloud", d8 as u64, None);
        }

        stats
    }
}

#[inline]
fn infer_cloud_with_conn(target: &str) -> Option<&'static str> {
    ce_semantics::typed_bridge::infer_cloud_provider_for_external(target)
}

fn link_cloud_providers(
    ctx: &mut PassContext<'_>,
    sem_struct: Option<NodeIdx>,
    stats: &mut PassStats,
) {
    let link_cloud = |graph: &mut crate::graph::WorkGraph,
                      target_idx: NodeIdx,
                      src_file_hint: Option<NodeIdx>,
                      provider: &str,
                      stats: &mut PassStats| {
        let src_file = graph.owner_file(target_idx).or(src_file_hint);
        let mut cnode = GraphNode::new(
            ids::cloud_id(provider),
            provider,
            NodeData::Cloud(ce_ontology::CloudProps {
                provider: Some(provider.to_owned()),
                resource_type: None,
                binding: None,
                ..Default::default()
            }),
        );
        cnode.file_path = graph
            .node(target_idx)
            .file_path
            .clone()
            .or_else(|| src_file.and_then(|f| graph.node(f).file_path.clone()));
        let (cidx, inserted) = graph.add_node_or_get(cnode);
        if inserted {
            stats.nodes_added += 1;
        }
        if let Some(ss) = sem_struct
            && graph
                .add_edge(ss, cidx, RelationshipKind::Contains, EdgeData::None)
                .is_some()
        {
            stats.edges_added += 1;
        }
        if let Some(fidx) = src_file
            && graph
                .add_edge(cidx, fidx, RelationshipKind::DeclaredIn, EdgeData::None)
                .is_some()
        {
            stats.edges_added += 1;
        }
        if graph
            .add_edge(target_idx, cidx, RelationshipKind::HostedIn, EdgeData::None)
            .is_some()
        {
            stats.edges_added += 1;
        }
    };
    for db_idx in ctx.graph.collect_kind(NodeKind::Database) {
        let (eng, name, conn) = match ctx.graph.data(db_idx) {
            NodeData::Database(dp) => (
                dp.engine,
                ctx.graph.node(db_idx).name.clone(),
                dp.connection_name.clone(),
            ),
            _ => continue,
        };
        if let Some(provider) = ce_semantics::typed_bridge::infer_cloud_provider_for_database(eng, &name)
            .or_else(|| conn.as_deref().and_then(infer_cloud_with_conn))
        {
            link_cloud(ctx.graph, db_idx, None, provider, stats);
        }
    }
    for ext_idx in ctx.graph.collect_kind(NodeKind::ExternalService) {
        let target = match ctx.graph.data(ext_idx) {
            NodeData::ExternalService(ep) => ep.target.clone(),
            _ => ctx.graph.node(ext_idx).name.clone(),
        };
        if let Some(provider) = infer_cloud_with_conn(&target) {
            link_cloud(ctx.graph, ext_idx, None, provider, stats);
        }
    }
    for cs_idx in ctx.graph.collect_kind(NodeKind::CloudService) {
        let provider = match ctx.graph.data(cs_idx) {
            NodeData::CloudService(cp) => cp
                .provider
                .clone()
                .unwrap_or_else(|| ctx.graph.node(cs_idx).name.clone()),
            _ => ctx.graph.node(cs_idx).name.clone(),
        };
        if !provider.is_empty() {
            link_cloud(ctx.graph, cs_idx, None, &provider, stats);
        }
    }
    let mut linked_cfg_clouds: FxHashSet<(NodeIdx, &'static str)> = FxHashSet::default();
    let mut cfg_files: Vec<NodeIdx> = ctx.scratch.config_kv.keys().copied().collect();
    cfg_files.sort_by_key(|n| n.0);
    for fidx in cfg_files {
        let Some(entries) = ctx.scratch.config_kv.get(&fidx) else {
            continue;
        };
        let target = ctx.graph.owner_project(fidx).unwrap_or(fidx);
        for entry in entries {
            let by_val = infer_cloud_with_conn(&entry.value);
            let provider = by_val.or_else(|| {
                entry
                    .key
                    .split([':', '.'])
                    .find_map(|seg| infer_cloud_with_conn(seg.trim()))
            });
            if let Some(provider) = provider
                && linked_cfg_clouds.insert((target, provider))
            {
                link_cloud(ctx.graph, target, Some(fidx), provider, stats);
            }
        }
    }
}

fn reconcile_entity_table_aliases(ctx: &mut PassContext<'_>, stats: &mut PassStats) {
    let mut tables_by_low: FxHashMap<(Option<NodeIdx>, String), NodeIdx> = FxHashMap::default();
    let mut global_tables_by_low: FxHashMap<String, Option<NodeIdx>> = FxHashMap::default();
    for tidx in ctx.graph.collect_kind(NodeKind::Table) {
        let proj = ctx.graph.owner_project(tidx);
        let low = ctx.graph.node(tidx).name.to_ascii_lowercase();
        if low.is_empty() {
            continue;
        }
        tables_by_low.entry((proj, low.clone())).or_insert(tidx);
        global_tables_by_low
            .entry(low)
            .and_modify(|slot| {
                if *slot != Some(tidx) {
                    *slot = None;
                }
            })
            .or_insert(Some(tidx));
    }

    let mut entity_tables: FxHashMap<(Option<NodeIdx>, String), (u8, NodeIdx)> =
        FxHashMap::default();
    let mut global_entity_tables: FxHashMap<String, Option<(u8, NodeIdx)>> = FxHashMap::default();
    let mut record = |proj: Option<NodeIdx>, key_low: String, prio: u8, tidx: NodeIdx| {
        entity_tables
            .entry((proj, key_low.clone()))
            .and_modify(|cur| {
                if prio > cur.0 {
                    *cur = (prio, tidx);
                }
            })
            .or_insert((prio, tidx));
        global_entity_tables
            .entry(key_low)
            .and_modify(|slot| {
                if let Some((cp, ct)) = slot {
                    if prio > *cp {
                        *slot = Some((prio, tidx));
                    } else if prio == *cp && *ct != tidx {
                        *slot = None;
                    }
                }
            })
            .or_insert(Some((prio, tidx)));
    };
    for tidx in ctx.graph.nodes_of_kind(NodeKind::Type) {
        let proj = ctx.graph.owner_project(tidx);
        let tname_low = ctx.graph.node(tidx).name.to_ascii_lowercase();
        for e in ctx.graph.out_edges(tidx) {
            if e.kind == RelationshipKind::PersistedIn
                && ctx.graph.node(e.to).kind() == NodeKind::Table
                && ctx.graph.node(e.to).name.to_ascii_lowercase() != tname_low
            {
                record(proj, tname_low.clone(), 2, e.to);
            }
        }
    }
    let mut dbset_renames: FxHashMap<String, String> = FxHashMap::default();
    for midx in ctx.graph.nodes_of_kind(NodeKind::Member) {
        let m_name = ctx.graph.node(midx).name.clone();
        let m_name_low = m_name.to_ascii_lowercase();
        let (lang, dt_opt) = match ctx.graph.data(midx) {
            NodeData::Member(mp) => (
                mp.language.as_deref().unwrap_or(""),
                mp.data_type.as_deref(),
            ),
            _ => ("", None),
        };
        let Some(raw_dt) = dt_opt else {
            continue;
        };
        let Some(entity_name) = extract_first_generic_type_arg(raw_dt) else {
            continue;
        };
        let profile = ctx.semantics.profile_for_language(lang);
        if crate::semantics::is_generic_type_param_name(entity_name)
            || crate::semantics::is_generic_type_param_name(&m_name)
            || profile
                .entity_set_wrappers
                .iter()
                .any(|w| w.eq_ignore_ascii_case(&m_name))
        {
            continue;
        }
        let entity_low = entity_name.to_ascii_lowercase();
        if m_name_low == entity_low {
            continue;
        }
        let dt_head = raw_dt
            .trim()
            .split('<')
            .next()
            .unwrap_or("")
            .rsplit(['.', ':'])
            .next()
            .unwrap_or("")
            .trim();
        let is_entity_set = profile
            .entity_set_wrappers
            .iter()
            .any(|w| w.eq_ignore_ascii_case(dt_head));
        let proj = ctx.graph.owner_project(midx);
        let mut matched_tbl = None;
        for e in ctx.graph.out_edges(midx) {
            if e.kind == RelationshipKind::AccessesTable
                && ctx.graph.node(e.to).kind() == NodeKind::Table
                && ctx.graph.node(e.to).name.to_ascii_lowercase() == m_name_low
            {
                matched_tbl = Some(e.to);
                break;
            }
        }
        if matched_tbl.is_none() {
            matched_tbl = tables_by_low
                .get(&(proj, m_name_low.clone()))
                .copied()
                .or_else(|| global_tables_by_low.get(&m_name_low).and_then(|o| *o));
        }
        if let Some(tbl_idx) = matched_tbl {
            record(proj, entity_low, 1, tbl_idx);
        } else if is_entity_set {
            dbset_renames.entry(entity_low).or_insert(m_name);
        }
    }
    if entity_tables.is_empty() && global_entity_tables.is_empty() && dbset_renames.is_empty() {
        return;
    }
    for tbl_idx in ctx.graph.collect_kind(NodeKind::Table) {
        let tbl_name = ctx.graph.node(tbl_idx).name.clone();
        let tbl_low = tbl_name.to_ascii_lowercase();
        let tbl_lang = ctx
            .graph
            .owner_file(tbl_idx)
            .and_then(|f| match ctx.graph.data(f) {
                NodeData::File(fp) => fp.language.as_deref(),
                _ => None,
            })
            .unwrap_or("");
        let is_empty_orm_placeholder = matches!(
            ctx.graph.data(tbl_idx),
            NodeData::Table(tp) if tp.database_name.is_none() && tp.schema.is_none()
        );
        if is_empty_orm_placeholder
            && (crate::semantics::is_generic_type_param_name(&tbl_name)
                || ctx
                    .semantics
                    .profile_for_language(tbl_lang)
                    .entity_set_wrappers
                    .iter()
                    .any(|w| w.eq_ignore_ascii_case(&tbl_name)))
        {
            if ctx.graph.tombstone_node(tbl_idx) {
                stats.nodes_pruned += 1;
            }
            continue;
        }
        let proj = ctx.graph.owner_project(tbl_idx);
        let target = entity_tables
            .get(&(proj, tbl_low.clone()))
            .map(|&(_, t)| t)
            .or_else(|| {
                global_entity_tables
                    .get(&tbl_low)
                    .and_then(|o| o.map(|(_, t)| t))
            });
        if let Some(real_tbl) = target {
            if real_tbl != tbl_idx && ctx.graph.merge_and_tombstone(tbl_idx, real_tbl) {
                stats.nodes_pruned += 1;
            }
        } else if let Some(new_name) = dbset_renames.get(&tbl_low) {
            let schema_opt = match ctx.graph.data(tbl_idx) {
                NodeData::Table(tp) => tp.schema.clone().filter(|s| !s.is_empty()),
                _ => None,
            };
            let new_id = ids::table_id(schema_opt.as_deref(), new_name);
            ctx.graph.node_mut(tbl_idx).name = new_name.clone();
            if !ctx.graph.rename_node_id(tbl_idx, new_id.clone())
                && let Some(canonical) = ctx.graph.get_by_id(&new_id)
                && canonical != tbl_idx
                && ctx.graph.merge_and_tombstone(tbl_idx, canonical)
            {
                stats.nodes_pruned += 1;
            }
            stats.refs_resolved += 1;
        }
    }
}

fn propagate_query_table_lineage(ctx: &mut PassContext<'_>, stats: &mut PassStats) {
    let mut to_add: Vec<(NodeIdx, NodeIdx, RelationshipKind)> = Vec::new();
    for qidx in ctx.graph.nodes_of_kind(NodeKind::Query) {
        let fns: Vec<NodeIdx> = ctx
            .graph
            .in_edges(qidx)
            .filter(|e| {
                e.kind == RelationshipKind::QueriesDb
                    && ctx.graph.node(e.from).kind() == NodeKind::Function
            })
            .map(|e| e.from)
            .collect();
        if fns.is_empty() {
            continue;
        }
        let tbl_ops: Vec<(NodeIdx, RelationshipKind)> = ctx
            .graph
            .out_edges(qidx)
            .filter(|e| {
                matches!(
                    e.kind,
                    RelationshipKind::ReadsFrom | RelationshipKind::WritesTo
                ) && ctx.graph.node(e.to).kind() == NodeKind::Table
            })
            .map(|e| (e.to, e.kind))
            .collect();
        for fn_idx in fns {
            for &(tbl_idx, rkind) in &tbl_ops {
                to_add.push((fn_idx, tbl_idx, rkind));
            }
        }
    }
    for (fn_idx, tbl_idx, rkind) in to_add {
        if ctx
            .graph
            .add_edge(fn_idx, tbl_idx, rkind, EdgeData::None)
            .is_some()
        {
            stats.edges_added += 1;
        }
    }
}

/// Resolves ORM repository `Query` calls (`Function -[:QUERIES_DB]-> Query`) to concrete
/// `(Function)-[ReadsFrom|WritesTo]->(Table)` and `(Query)-[ReadsFrom|WritesTo]->(Table)` edges
/// using typed generic member/constructor-parameter declarations (`Repository<Entity>`,
/// `JpaRepository<Entity, ID>`, etc.), `Member -[:ACCESSES_TABLE]-> Table`,
/// `Query -[:USES_TYPE]-> Type`, and `Type -[:PERSISTED_IN]-> Table` mappings.
fn is_dev_or_test_dep(data: &EdgeData) -> bool {
    matches!(
        data,
        EdgeData::Dependency(d)
            if d.scope.as_deref().is_some_and(|s| {
                s.eq_ignore_ascii_case("dev")
                    || s.eq_ignore_ascii_case("test")
                    || s.eq_ignore_ascii_case("optional")
            })
    )
}

fn is_test_sql_node(graph: &crate::graph::WorkGraph, nidx: NodeIdx) -> bool {
    if matches!(graph.data(nidx), NodeData::Function(fp) if fp.is_test)
        || matches!(graph.data(nidx), NodeData::Type(tp) if tp.is_test)
        || matches!(graph.data(nidx), NodeData::File(fp) if fp.is_test)
        || matches!(graph.data(nidx), NodeData::Project(pp) if pp.is_test)
    {
        return true;
    }
    if graph
        .node(nidx)
        .file_path
        .as_deref()
        .or(graph.node(nidx).path.as_deref())
        .is_some_and(|p| {
            ce_semantics::is_generic_test_dir(p) || ce_semantics::is_docs_or_example_dir(p)
        })
    {
        return true;
    }
    if let Some(fidx) = graph.owner_file(nidx)
        && (matches!(graph.data(fidx), NodeData::File(fp) if fp.is_test)
            || graph
                .node(fidx)
                .path
                .as_deref()
                .or(graph.node(fidx).file_path.as_deref())
                .is_some_and(|p| {
                    ce_semantics::is_generic_test_dir(p) || ce_semantics::is_docs_or_example_dir(p)
                }))
    {
        return true;
    }
    if let Some(pidx) = graph.owner_project(nidx)
        && matches!(graph.data(pidx), NodeData::Project(pp) if pp.is_test)
    {
        return true;
    }
    let mut saw_caller = false;
    let mut saw_non_test_caller = false;
    for e in graph.in_edges(nidx) {
        if matches!(
            e.kind,
            RelationshipKind::QueriesDb
                | RelationshipKind::ReadsFrom
                | RelationshipKind::WritesTo
        ) {
            match graph.data(e.from) {
                NodeData::Function(fp) => {
                    saw_caller = true;
                    if !fp.is_test {
                        saw_non_test_caller = true;
                    }
                }
                NodeData::Type(tp) => {
                    saw_caller = true;
                    if !tp.is_test {
                        saw_non_test_caller = true;
                    }
                }
                _ => {}
            }
        }
    }
    saw_caller && !saw_non_test_caller
}

fn collect_dependency_concrete_dbs(
    graph: &crate::graph::WorkGraph,
    root_proj: NodeIdx,
    concrete_dbs_by_proj: &FxHashMap<NodeIdx, Vec<NodeIdx>>,
) -> Vec<NodeIdx> {
    // Index workspace projects by name & package_name plus parent-path -> child-project containment
    // so `Package("@formbricks/database")` resolves to `packages/database` and nested `prisma` stacks.
    let mut proj_by_pkg: FxHashMap<String, Vec<NodeIdx>> = FxHashMap::default();
    let mut proj_paths: Vec<(NodeIdx, String)> = Vec::new();
    for p in graph.nodes_of_kind(NodeKind::Project) {
        if !graph.is_alive(p) {
            continue;
        }
        let ppath = graph
            .node(p)
            .path
            .as_deref()
            .unwrap_or("")
            .replace('\\', "/")
            .trim_matches('/')
            .to_ascii_lowercase();
        if !ppath.is_empty() {
            proj_paths.push((p, ppath.clone()));
        }
        let nm = graph.node(p).name.trim().to_ascii_lowercase();
        if !nm.is_empty() {
            proj_by_pkg.entry(nm).or_default().push(p);
        }
        if let NodeData::Project(pp) = graph.data(p)
            && let Some(pkg) = pp.package_name.as_deref()
        {
            let pk = pkg.trim().to_ascii_lowercase();
            if !pk.is_empty() {
                proj_by_pkg.entry(pk.clone()).or_default().push(p);
                if let Some((_, leaf)) = pk.rsplit_once('/')
                    && !leaf.is_empty()
                    && (ppath == leaf || ppath.ends_with(&format!("/{leaf}")))
                {
                    proj_by_pkg.entry(leaf.to_owned()).or_default().push(p);
                }
            }
        }
    }

    let mut visited: FxHashSet<NodeIdx> = FxHashSet::default();
    let mut frontier: Vec<(NodeIdx, u8)> = vec![(root_proj, 0)];
    visited.insert(root_proj);
    let mut result: Vec<NodeIdx> = Vec::new();
    let mut cursor = 0usize;
    while cursor < frontier.len() {
        let (pidx, depth) = frontier[cursor];
        cursor += 1;
        if depth > 0
            && let Some(dbs) = concrete_dbs_by_proj.get(&pidx)
        {
            for &db_idx in dbs {
                if !result.contains(&db_idx) {
                    result.push(db_idx);
                }
            }
        }
        if depth >= 4 {
            continue;
        }
        for e in graph.out_edges(pidx) {
            if e.kind == RelationshipKind::DependsOn {
                let target_kind = graph.node(e.to).kind();
                if target_kind == NodeKind::Project && visited.insert(e.to) {
                    frontier.push((e.to, depth + 1));
                } else if target_kind == NodeKind::Package {
                    let pk = graph.node(e.to).name.trim().to_ascii_lowercase();
                    if let Some(matches) = proj_by_pkg.get(pk.as_str()) {
                        for &mp in matches {
                            if visited.insert(mp) {
                                frontier.push((mp, depth + 1));
                            }
                        }
                    }
                }
            }
        }
        if let Some((_, parent_path)) = proj_paths.iter().find(|&&(pp, _)| pp == pidx) {
            let prefix = format!("{parent_path}/");
            for &(cp, ref cpath) in &proj_paths {
                if cp != pidx && cpath.starts_with(&prefix) && visited.insert(cp) {
                    frontier.push((cp, depth + 1));
                }
            }
        }
    }
    result.sort_by_key(|n| n.0);
    result
}

fn project_package_ident(graph: &crate::graph::WorkGraph, pidx: NodeIdx) -> &str {
    match graph.data(pidx) {
        NodeData::Project(p) => p
            .package_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&graph.node(pidx).name),
        _ => &graph.node(pidx).name,
    }
}

fn collect_dependent_concrete_dbs(
    graph: &crate::graph::WorkGraph,
    target_proj: NodeIdx,
    concrete_dbs_by_proj: &FxHashMap<NodeIdx, Vec<NodeIdx>>,
) -> Vec<NodeIdx> {
    let mut keys: FxHashSet<String> = FxHashSet::default();
    let pname = graph.node(target_proj).name.trim().to_ascii_lowercase();
    if !pname.is_empty() {
        keys.insert(pname);
    }
    let tpath = graph
        .node(target_proj)
        .path
        .as_deref()
        .unwrap_or("")
        .replace('\\', "/")
        .trim_matches('/')
        .to_ascii_lowercase();
    if let NodeData::Project(pp) = graph.data(target_proj)
        && let Some(pkg) = pp.package_name.as_deref()
    {
        let pk = pkg.trim().to_ascii_lowercase();
        if !pk.is_empty() {
            keys.insert(pk.clone());
            if let Some((_, leaf)) = pk.rsplit_once('/')
                && !leaf.is_empty()
                && (tpath == leaf || tpath.ends_with(&format!("/{leaf}")))
            {
                keys.insert(leaf.to_owned());
            }
        }
    }

    let mut pkg_nodes: Vec<NodeIdx> = Vec::new();
    for pkg_idx in graph.nodes_of_kind(NodeKind::Package) {
        if graph.is_alive(pkg_idx) {
            let pk = graph.node(pkg_idx).name.trim().to_ascii_lowercase();
            if keys.contains(pk.as_str()) {
                pkg_nodes.push(pkg_idx);
            }
        }
    }

    let mut visited: FxHashSet<NodeIdx> = FxHashSet::default();
    let mut frontier: Vec<(NodeIdx, u8)> = vec![(target_proj, 0)];
    visited.insert(target_proj);
    let mut result: Vec<NodeIdx> = Vec::new();
    let mut cursor = 0usize;
    while cursor < frontier.len() {
        let (pidx, depth) = frontier[cursor];
        cursor += 1;
        if depth > 0
            && !is_non_runtime_or_test_project(graph, pidx)
            && let Some(dbs) = concrete_dbs_by_proj.get(&pidx)
        {
            for &db_idx in dbs {
                if !result.contains(&db_idx) {
                    result.push(db_idx);
                }
            }
        }
        if depth >= 4 {
            continue;
        }
        for e in graph.in_edges(pidx) {
            if e.kind == RelationshipKind::DependsOn
                && graph.is_alive(e.from)
                && graph.node(e.from).kind() == NodeKind::Project
                && !is_non_runtime_or_test_project(graph, e.from)
                && visited.insert(e.from)
            {
                frontier.push((e.from, depth + 1));
            }
        }
        if depth == 0 {
            for &pkg_idx in &pkg_nodes {
                for e in graph.in_edges(pkg_idx) {
                    if e.kind == RelationshipKind::DependsOn
                        && graph.is_alive(e.from)
                        && graph.node(e.from).kind() == NodeKind::Project
                        && !is_non_runtime_or_test_project(graph, e.from)
                        && visited.insert(e.from)
                    {
                        frontier.push((e.from, 1));
                    }
                }
            }
            if !tpath.is_empty() {
                for parent_p in graph.nodes_of_kind(NodeKind::Project) {
                    if !graph.is_alive(parent_p) || parent_p == target_proj {
                        continue;
                    }
                    let ppath = graph
                        .node(parent_p)
                        .path
                        .as_deref()
                        .unwrap_or("")
                        .replace('\\', "/")
                        .trim_matches('/')
                        .to_ascii_lowercase();
                    if !ppath.is_empty()
                        && tpath.starts_with(&format!("{ppath}/"))
                        && visited.insert(parent_p)
                    {
                        frontier.push((parent_p, 1));
                    }
                }
            }
        }
    }
    result.sort_by_key(|n| n.0);
    result
}

fn is_docs_or_script_project(graph: &crate::graph::WorkGraph, pidx: NodeIdx) -> bool {
    let NodeData::Project(p) = graph.data(pidx) else {
        return false;
    };
    if matches!(
        ce_ontology::domain_enums::ProjectRole::from_label(
            p.primary_role.as_deref().unwrap_or(p.role.as_str())
        ),
        Some(
            ce_ontology::domain_enums::ProjectRole::Docs
                | ce_ontology::domain_enums::ProjectRole::Script
        )
    ) {
        return true;
    }
    if ce_semantics::lexicon::is_docs_ecosystem(&p.ecosystem)
        || ce_semantics::lexicon::is_docs_ecosystem(&p.project_type)
        || ce_semantics::lexicon::is_script_ecosystem(&p.ecosystem)
        || ce_semantics::lexicon::is_script_ecosystem(&p.project_type)
    {
        return true;
    }
    let rel_path = graph.node(pidx).path.as_deref().unwrap_or("");
    let lower_name = graph.node(pidx).name.to_ascii_lowercase();
    if ce_semantics::lexicon::is_docs_project(rel_path, &lower_name)
        || ce_semantics::lexicon::is_script_project(rel_path, &lower_name)
    {
        return true;
    }
    graph.out_edges(pidx).any(|e| {
        e.kind == RelationshipKind::DependsOn
            && graph.is_alive(e.to)
            && graph.node(e.to).kind() == NodeKind::Package
            && ce_semantics::lexicon::is_docs_package(&graph.node(e.to).name)
    })
}

fn is_non_runtime_or_test_project(graph: &crate::graph::WorkGraph, pidx: NodeIdx) -> bool {
    if is_infra_project(graph, pidx) || is_docs_or_script_project(graph, pidx) {
        return true;
    }
    matches!(
        graph.data(pidx),
        NodeData::Project(p)
            if p.is_test
                || ce_ontology::domain_enums::ProjectRole::from_label(
                    p.primary_role.as_deref().unwrap_or(p.role.as_str())
                )
                .is_some_and(|r| r.is_non_runtime_artifact())
    )
}

fn is_browser_storage_only_project(graph: &crate::graph::WorkGraph, pidx: NodeIdx) -> bool {
    let mut has_browser_storage = false;
    let mut has_server_db_pkg = false;
    for e in graph.out_edges(pidx) {
        if e.kind != RelationshipKind::DependsOn || !graph.is_alive(e.to) {
            continue;
        }
        if graph.node(e.to).kind() == NodeKind::Package {
            let raw_pkg = graph.node(e.to).name.trim();
            if ce_semantics::typed_bridge::is_browser_storage_package(raw_pkg) {
                has_browser_storage = true;
            } else if ce_semantics::typed_bridge::infer_db_engine_from_package(raw_pkg).is_some() {
                has_server_db_pkg = true;
            }
        }
    }
    has_browser_storage && !has_server_db_pkg
}

fn is_infra_project(graph: &crate::graph::WorkGraph, pidx: NodeIdx) -> bool {
    matches!(
        graph.data(pidx),
        NodeData::Project(p)
            if ce_semantics::typed_bridge::is_infra_service_ecosystem(&p.ecosystem)
                || ce_semantics::lexicon::is_infra_ecosystem(&p.ecosystem)
                || ce_semantics::lexicon::is_infra_ecosystem(&p.project_type)
                || ce_ontology::domain_enums::ProjectRole::from_label(
                    p.primary_role.as_deref().unwrap_or(p.role.as_str())
                ) == Some(ce_ontology::domain_enums::ProjectRole::Infra)
    )
}

fn is_sql_compatible_db(graph: &crate::graph::WorkGraph, db_idx: NodeIdx) -> bool {
    match graph.data(db_idx) {
        NodeData::Database(dp) => {
            if let Some(cat) = dp.category {
                cat.is_sql_compatible()
            } else if let Some(eng) = dp.engine {
                eng.is_sql_compatible()
            } else {
                true
            }
        }
        _ => false,
    }
}

fn pick_relational_db(graph: &crate::graph::WorkGraph, candidates: &[NodeIdx]) -> Option<NodeIdx> {
    let sql_only: Vec<NodeIdx> = candidates
        .iter()
        .copied()
        .filter(|&d| is_sql_compatible_db(graph, d))
        .collect();
    if sql_only.is_empty() {
        return None;
    }
    if sql_only.len() == 1 {
        return Some(sql_only[0]);
    }
    sql_only
        .iter()
        .copied()
        .find(|&d| {
            matches!(graph.data(d), NodeData::Database(dp) if dp.connection_name.is_some())
                || !graph.node(d).name.contains('.')
        })
        .or_else(|| sql_only.first().copied())
}

/// Consolidates generic ORM database placeholders (`TypeORM`, `Sequelize`, `EF Core`, etc.)
/// into per-project concrete `{Engine}.{project}` `Database` nodes and links ORM queries to
/// concrete `Table` nodes — shared between full `DatabasesPass` and incremental L5.
pub(crate) fn run_incremental_database_links(ctx: &mut PassContext<'_>) -> PassStats {
    let mut stats = PassStats::default();
    prune_system_catalog_tables_and_schemas(ctx, &mut stats);
    let _ = consolidate_generic_orm_databases_inner(ctx, &mut stats);
    link_orm_queries_to_tables(ctx, &mut stats);
    reconcile_entity_table_aliases(ctx, &mut stats);
    propagate_query_table_lineage(ctx, &mut stats);
    stats
}

type ProjEnginesMap = FxHashMap<NodeIdx, Vec<ce_ontology::DatabaseEngineKind>>;

fn consolidate_generic_orm_databases_inner(
    ctx: &mut PassContext<'_>,
    stats: &mut PassStats,
) -> (ProjEnginesMap, ProjEnginesMap, ProjEnginesMap) {
    let (explicit_sql_engines_by_proj, file_imported_engines_by_proj) =
        collect_project_code_db_signals(ctx);
    let mut proj_inferred_engines: ProjEnginesMap = FxHashMap::default();
    let non_infra_projects: Vec<NodeIdx> = ctx
        .graph
        .collect_kind(NodeKind::Project)
        .into_iter()
        .filter(|&pidx| !is_infra_project(ctx.graph, pidx))
        .collect();
    for &pidx in &non_infra_projects {
        let proj_is_test = matches!(ctx.graph.data(pidx), NodeData::Project(p) if p.is_test);
        let mut engines: Vec<ce_ontology::DatabaseEngineKind> = Vec::new();
        for e in ctx.graph.out_edges(pidx) {
            if e.kind == RelationshipKind::DependsOn
                && ctx.graph.node(e.to).kind() == NodeKind::Package
                && (proj_is_test || !is_dev_or_test_dep(&e.data))
                && let Some(eng) =
                    ce_semantics::typed_bridge::infer_db_engine_from_package(&ctx.graph.node(e.to).name)
                && !engines.contains(&eng)
            {
                engines.push(eng);
            }
        }
        if !engines.is_empty() {
            proj_inferred_engines.insert(pidx, engines);
        }
    }
    let direct_proj_inferred_engines = proj_inferred_engines.clone();
    for _ in 0..8 {
        let mut additions: Vec<(NodeIdx, ce_ontology::DatabaseEngineKind)> = Vec::new();
        for &pidx in &non_infra_projects {
            let is_test_or_agg = matches!(
                ctx.graph.data(pidx),
                NodeData::Project(p) if p.is_test || p.is_aggregator
            );
            if is_test_or_agg {
                continue;
            }
            for e in ctx.graph.out_edges(pidx) {
                if e.kind == RelationshipKind::DependsOn
                    && ctx.graph.node(e.to).kind() == NodeKind::Project
                    && let Some(dep_engines) = proj_inferred_engines.get(&e.to)
                {
                    for &eng in dep_engines {
                        let already = proj_inferred_engines
                            .get(&pidx)
                            .is_some_and(|v| v.contains(&eng));
                        if !already {
                            additions.push((pidx, eng));
                        }
                    }
                }
            }
        }
        if additions.is_empty() {
            break;
        }
        for (pidx, eng) in additions {
            let entry = proj_inferred_engines.entry(pidx).or_default();
            if !entry.contains(&eng) {
                entry.push(eng);
            }
        }
    }

    let initial_dbs = ctx.graph.collect_kind(NodeKind::Database);
    for db_idx in initial_dbs {
        let db_name_now = ctx.graph.node(db_idx).name.clone();
        if !ce_semantics::typed_bridge::is_generic_orm_database_name(&db_name_now) {
            continue;
        }
        let in_edges: Vec<(NodeIdx, RelationshipKind, Option<NodeIdx>)> = ctx
            .graph
            .in_edges(db_idx)
            .map(|e| {
                let owner = ctx.graph.owner_project(e.from).or_else(|| {
                    (ctx.graph.node(e.from).kind() == NodeKind::Project).then_some(e.from)
                });
                (e.from, e.kind, owner)
            })
            .collect();
        let mut consolidated_any = false;
        for &(from_idx, rkind, owner_proj) in &in_edges {
            let Some(pidx) = owner_proj else {
                continue;
            };
            let Some(eng) = pick_preferred_orm_engine(
                pidx,
                &explicit_sql_engines_by_proj,
                &file_imported_engines_by_proj,
                &proj_inferred_engines,
            ) else {
                continue;
            };
            let proj_name = ctx.graph.node(pidx).name.clone();
            let scoped_name = format!("{}.{proj_name}", eng.as_str());
            let (scoped_idx, inserted) = ctx.graph.add_node_or_get(GraphNode::new(
                ids::database_id(&scoped_name),
                scoped_name,
                NodeData::Database(ce_ontology::DatabaseProps {
                    engine: Some(eng),
                    category: None,
                    connection_name: None,
                }),
            ));
            if inserted {
                stats.nodes_added += 1;
            }
            if ctx.graph.add_edge(from_idx, scoped_idx, rkind, EdgeData::None).is_some() {
                stats.edges_added += 1;
            }
            let provider = db_provider_str(ctx.graph, scoped_idx);
            if ctx
                .graph
                .add_edge(
                    pidx,
                    scoped_idx,
                    RelationshipKind::UsesDb,
                    EdgeData::UsesDb(UsesDbEdgeProps {
                        via: Some("orm".to_owned()),
                        provider,
                        ..Default::default()
                    }),
                )
                .is_some()
            {
                stats.edges_added += 1;
            }
            consolidated_any = true;
        }
        if consolidated_any && ctx.graph.tombstone_node(db_idx) {
            stats.nodes_pruned += 1;
        } else if !consolidated_any {
            let has_concrete_sibling = in_edges.iter().any(|(_, _, owner_proj)| {
                owner_proj.is_some_and(|p| proj_inferred_engines.contains_key(&p))
            });
            let has_sql_or_schema = ctx.graph.out_edges(db_idx).any(|e| {
                e.kind == RelationshipKind::Contains
                    && ctx.graph.node(e.to).kind() == NodeKind::DbSchema
            }) || in_edges.iter().any(|&(from_idx, rkind, _)| {
                rkind == RelationshipKind::UsesDb
                    && ctx.graph.node(from_idx).kind() == NodeKind::Query
            });
            if (has_concrete_sibling || !has_sql_or_schema)
                && ctx.graph.tombstone_node(db_idx)
            {
                stats.nodes_pruned += 1;
            }
        }
    }

    (
        proj_inferred_engines,
        direct_proj_inferred_engines,
        file_imported_engines_by_proj,
    )
}

fn collect_project_code_db_signals(ctx: &PassContext<'_>) -> (ProjEnginesMap, ProjEnginesMap) {
    let mut explicit_sql_by_proj: ProjEnginesMap = FxHashMap::default();
    for db_idx in ctx.graph.collect_kind(NodeKind::Database) {
        let db_name = &ctx.graph.node(db_idx).name;
        if ce_semantics::typed_bridge::is_generic_orm_database_name(db_name) {
            continue;
        }
        let eng = match ctx.graph.data(db_idx) {
            NodeData::Database(dp) => dp.engine,
            _ => None,
        };
        let Some(eng) = eng.filter(|e| e.is_sql_compatible()) else {
            continue;
        };
        let mut push_proj = |pidx: NodeIdx| {
            let entry = explicit_sql_by_proj.entry(pidx).or_default();
            if !entry.contains(&eng) {
                entry.push(eng);
            }
        };
        if let Some(p) = ctx.graph.owner_project(db_idx) {
            push_proj(p);
        }
        for e in ctx.graph.in_edges(db_idx) {
            if let Some(p) = ctx.graph.owner_project(e.from) {
                push_proj(p);
            } else if ctx.graph.node(e.from).kind() == NodeKind::Project {
                push_proj(e.from);
            }
        }
    }

    let mut imported_by_proj: FxHashMap<NodeIdx, Vec<ce_ontology::DatabaseEngineKind>> =
        FxHashMap::default();
    for fidx in ctx.graph.collect_kind(NodeKind::File) {
        if is_test_sql_node(ctx.graph, fidx) {
            continue;
        }
        let Some(pidx) = ctx.graph.owner_project(fidx) else {
            continue;
        };
        for e in ctx.graph.out_edges(fidx) {
            if e.kind == RelationshipKind::DependsOn
                && ctx.graph.node(e.to).kind() == NodeKind::Package
                && let Some(eng) = ce_semantics::typed_bridge::infer_db_engine_from_package(
                    &ctx.graph.node(e.to).name,
                )
            {
                let entry = imported_by_proj.entry(pidx).or_default();
                if !entry.contains(&eng) {
                    entry.push(eng);
                }
            }
        }
    }

    (explicit_sql_by_proj, imported_by_proj)
}

fn pick_preferred_orm_engine(
    pidx: NodeIdx,
    explicit_sql: &ProjEnginesMap,
    file_imported: &ProjEnginesMap,
    manifest_inferred: &ProjEnginesMap,
) -> Option<ce_ontology::DatabaseEngineKind> {
    let pick_primary = |engines: &[ce_ontology::DatabaseEngineKind]| {
        engines
            .iter()
            .copied()
            .find(|e| {
                e.category() == ce_ontology::DatabaseCategoryKind::Relational
                    || matches!(e, ce_ontology::DatabaseEngineKind::MongoDb)
            })
            .or_else(|| engines.first().copied())
    };
    if let Some(engines) = explicit_sql.get(&pidx)
        && let Some(eng) = pick_primary(engines)
    {
        return Some(eng);
    }
    if let Some(engines) = file_imported.get(&pidx)
        && let Some(eng) = pick_primary(engines)
    {
        return Some(eng);
    }
    manifest_inferred.get(&pidx).and_then(|v| pick_primary(v))
}

fn link_orm_queries_to_tables(ctx: &mut PassContext<'_>, stats: &mut PassStats) {
    // 1. Index `(project_opt, entity_name_lower) -> (priority, table_idx)`,
    //    global `entity_name_lower -> (priority, table_idx)`,
    //    and direct `table_name_lower -> table_idx`.
    let mut member_set_tables: FxHashSet<NodeIdx> = FxHashSet::default();
    let mut member_entity_tables: Vec<(Option<NodeIdx>, String, NodeIdx)> = Vec::new();
    for m_idx in ctx.graph.collect_kind(NodeKind::Member) {
        let m_name = ctx.graph.node(m_idx).name.clone();
        let inner_low = match ctx.graph.data(m_idx) {
            NodeData::Member(mp) => mp
                .data_type
                .as_deref()
                .and_then(extract_first_generic_type_arg)
                .map(|s| s.to_ascii_lowercase()),
            _ => None,
        };
        let Some(inner_low) = inner_low else {
            continue;
        };
        let proj = ctx.graph.owner_project(m_idx);
        for e in ctx.graph.out_edges(m_idx) {
            if e.kind == RelationshipKind::AccessesTable
                && ctx.graph.node(e.to).kind() == NodeKind::Table
                && ctx.graph.node(e.to).name.eq_ignore_ascii_case(&m_name)
            {
                member_set_tables.insert(e.to);
                member_entity_tables.push((proj, inner_low.clone(), e.to));
            }
        }
    }

    let mut scoped_entity_table: FxHashMap<(Option<NodeIdx>, String), (u8, NodeIdx)> =
        FxHashMap::default();
    let mut global_entity_table: FxHashMap<String, Option<(u8, NodeIdx)>> = FxHashMap::default();
    let mut global_table_by_name: FxHashMap<String, Option<NodeIdx>> = FxHashMap::default();

    let insert_entity_table = |scoped: &mut FxHashMap<(Option<NodeIdx>, String), (u8, NodeIdx)>,
                               global: &mut FxHashMap<String, Option<(u8, NodeIdx)>>,
                               proj: Option<NodeIdx>,
                               key: String,
                               prio: u8,
                               tidx: NodeIdx| {
        scoped
            .entry((proj, key.clone()))
            .and_modify(|existing| {
                if prio > existing.0 {
                    *existing = (prio, tidx);
                }
            })
            .or_insert((prio, tidx));
        global
            .entry(key)
            .and_modify(|slot| {
                if let Some((cur_p, cur_idx)) = slot {
                    if prio > *cur_p {
                        *slot = Some((prio, tidx));
                    } else if prio == *cur_p && *cur_idx != tidx {
                        *slot = None;
                    }
                }
            })
            .or_insert(Some((prio, tidx)));
    };

    for tidx in ctx.graph.collect_kind(NodeKind::Table) {
        let proj = ctx.graph.owner_project(tidx);
        let tname_low = ctx.graph.node(tidx).name.to_ascii_lowercase();
        if !tname_low.is_empty() {
            global_table_by_name
                .entry(tname_low.clone())
                .and_modify(|slot| {
                    if *slot != Some(tidx) {
                        *slot = None;
                    }
                })
                .or_insert(Some(tidx));
        }
        for e in ctx.graph.in_edges(tidx) {
            if e.kind == RelationshipKind::PersistedIn
                && ctx.graph.node(e.from).kind() == NodeKind::Type
            {
                let key = ctx.graph.node(e.from).name.to_ascii_lowercase();
                if key.is_empty() {
                    continue;
                }
                let prio = if !member_set_tables.contains(&tidx)
                    && tname_low != key
                    && tname_low != format!("{key}s")
                {
                    3
                } else if member_set_tables.contains(&tidx) || tname_low == format!("{key}s") {
                    2
                } else {
                    1
                };
                insert_entity_table(
                    &mut scoped_entity_table,
                    &mut global_entity_table,
                    proj,
                    key,
                    prio,
                    tidx,
                );
            }
        }
    }
    for (proj, inner_low, tidx) in member_entity_tables {
        insert_entity_table(
            &mut scoped_entity_table,
            &mut global_entity_table,
            proj,
            inner_low,
            2,
            tidx,
        );
    }
    if scoped_entity_table.is_empty() && global_table_by_name.is_empty() {
        return;
    }

    let lookup_bare_entity_table = |proj: Option<NodeIdx>, entity_name: &str| -> Option<NodeIdx> {
        let trimmed = entity_name.trim();
        if trimmed.is_empty()
            || !trimmed
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
        {
            return None;
        }
        let key = trimmed.to_ascii_lowercase();
        scoped_entity_table
            .get(&(proj, key.clone()))
            .map(|&(_, tidx)| tidx)
            .or_else(|| {
                global_entity_table
                    .get(&key)
                    .and_then(|slot| slot.as_ref().map(|&(_, tidx)| tidx))
            })
    };

    let lookup_entity_table = |proj: Option<NodeIdx>, type_text: &str| -> Option<NodeIdx> {
        let inner = extract_first_generic_type_arg(type_text)?;
        lookup_bare_entity_table(proj, inner)
    };

    // 2. For each Type, map `(type_idx, field_name_lower) -> table_idx` from Members, constructor
    //    Parameters (TS parameter properties / DI), and inherited generic base types (`this`),
    //    plus global `entity_set_member_lower -> table_idx`.
    let mut type_repo_table: FxHashMap<String, NodeIdx> = FxHashMap::default();
    for type_idx in ctx.graph.collect_kind(NodeKind::Type) {
        let proj = ctx.graph.owner_project(type_idx);
        let mut matched_tbl = None;
        if let Some(hints) = ctx.scratch.type_hints.get(&type_idx) {
            for base in &hints.base_types {
                if let Some(tidx) = lookup_entity_table(proj, base) {
                    matched_tbl = Some(tidx);
                    break;
                }
            }
        }
        // Incremental fallback: hydrated repository types (e.g. Spring Data `ArticleRepository`,
        // `OwnerRepository`) carry no `type_hints` in scratch, but their `UsesType -> Entity`
        // (`Entity -[:PersistedIn]-> Table`) or direct `ReadsFrom`/`WritesTo -> Table` edges are
        // already persisted in SQLite. Restrict strictly to interfaces or repository/DAO types so
        // domain services (e.g. `FileStorageService`, `PublicDomainService`) whose rolled-up
        // `WRITES_TO -> Table` edges were persisted by `DerivedEdgesPass` are never misclassified
        // as direct ORM repositories on incremental scans.
        let is_hydrated_repo_type = match ctx.graph.data(type_idx) {
            NodeData::Type(tp) => {
                tp.kind == ce_ontology::TypeKind::Interface || {
                    let low = ctx.graph.node(type_idx).name.to_ascii_lowercase();
                    low.ends_with("repository") || low.ends_with("repo") || low.ends_with("dao")
                }
            }
            _ => false,
        };
        if matched_tbl.is_none()
            && !ctx.scratch.type_hints.contains_key(&type_idx)
            && is_hydrated_repo_type
        {
            let mut single_tbl: Option<NodeIdx> = None;
            let mut ambiguous = false;
            for e in ctx.graph.out_edges(type_idx) {
                let cand = if matches!(
                    e.kind,
                    RelationshipKind::ReadsFrom | RelationshipKind::WritesTo
                ) && ctx.graph.node(e.to).kind() == NodeKind::Table
                {
                    Some(e.to)
                } else if e.kind == RelationshipKind::UsesType
                    && ctx.graph.node(e.to).kind() == NodeKind::Type
                {
                    ctx.graph
                        .out_edges(e.to)
                        .find(|pe| {
                            pe.kind == RelationshipKind::PersistedIn
                                && ctx.graph.node(pe.to).kind() == NodeKind::Table
                        })
                        .map(|pe| pe.to)
                } else {
                    None
                };
                if let Some(tidx) = cand {
                    if let Some(prev) = single_tbl {
                        if prev != tidx {
                            ambiguous = true;
                            break;
                        }
                    } else {
                        single_tbl = Some(tidx);
                    }
                }
            }
            if !ambiguous {
                matched_tbl = single_tbl;
            }
        }
        if let Some(tidx) = matched_tbl {
            type_repo_table
                .entry(ctx.graph.node(type_idx).name.to_ascii_lowercase())
                .or_insert(tidx);
        }
    }
    let resolve_repo_member_table = |proj: Option<NodeIdx>, dt: &str| -> Option<NodeIdx> {
        lookup_entity_table(proj, dt).or_else(|| {
            let short = dt
                .trim()
                .split('<')
                .next()
                .unwrap_or(dt)
                .rsplit(['.', ':'])
                .next()
                .unwrap_or(dt)
                .trim()
                .to_ascii_lowercase();
            type_repo_table.get(&short).copied()
        })
    };
    let mut member_table_map: FxHashMap<(NodeIdx, String), NodeIdx> = FxHashMap::default();
    let mut global_member_table: FxHashMap<String, Option<NodeIdx>> = FxHashMap::default();
    for type_idx in ctx.graph.collect_kind(NodeKind::Type) {
        let proj = ctx.graph.owner_project(type_idx);
        if let Some(hints) = ctx.scratch.type_hints.get(&type_idx) {
            for base in &hints.base_types {
                if let Some(tidx) = lookup_entity_table(proj, base) {
                    member_table_map.insert((type_idx, String::new()), tidx);
                    break;
                }
            }
        }
        for e in ctx.graph.out_edges(type_idx) {
            match e.kind {
                RelationshipKind::HasMember => {
                    if let NodeData::Member(mp) = ctx.graph.data(e.to)
                        && let Some(ref dt) = mp.data_type
                        && let Some(tidx) = resolve_repo_member_table(proj, dt)
                    {
                        let mkey = ctx.graph.node(e.to).name.to_ascii_lowercase();
                        member_table_map.insert((type_idx, mkey.clone()), tidx);
                        global_member_table
                            .entry(mkey)
                            .and_modify(|slot| {
                                if *slot != Some(tidx) {
                                    *slot = None;
                                }
                            })
                            .or_insert(Some(tidx));
                    }
                }
                RelationshipKind::HasMethod => {
                    let is_ctor = matches!(
                        ctx.graph.data(e.to),
                        NodeData::Function(fp)
                            if fp.kind == ce_ontology::FunctionKind::Constructor
                    );
                    if is_ctor {
                        for pe in ctx.graph.out_edges(e.to) {
                            if pe.kind == RelationshipKind::HasParameter
                                && let NodeData::Parameter(pp) = ctx.graph.data(pe.to)
                                && let Some(ref dt) = pp.data_type
                                && let Some(tidx) = resolve_repo_member_table(proj, dt)
                            {
                                let pkey = ctx.graph.node(pe.to).name.to_ascii_lowercase();
                                member_table_map.entry((type_idx, pkey)).or_insert(tidx);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    if member_table_map.is_empty() && global_table_by_name.is_empty() && scoped_entity_table.is_empty() {
        return;
    }

    // 3. Resolve `(fn:Function)-[:QUERIES_DB]->(q:Query)` using `QueryProps.operation` (`READ`/`WRITE`),
    //    receiver member name recorded in `q.name`, or typed `(Query)-[:USES_TYPE]->(Type)`.
    let mut to_add: Vec<(NodeIdx, NodeIdx, RelationshipKind)> = Vec::new();
    for fn_idx in ctx.graph.collect_kind(NodeKind::Function) {
        let owner_type = ctx
            .graph
            .in_edges(fn_idx)
            .find(|e| {
                e.kind == RelationshipKind::HasMethod
                    && ctx.graph.node(e.from).kind() == NodeKind::Type
            })
            .map(|e| e.from);
        let Some(type_idx) = owner_type else {
            continue;
        };
        let fn_proj = ctx.graph.owner_project(fn_idx);

        for e in ctx.graph.out_edges(fn_idx) {
            if e.kind != RelationshipKind::QueriesDb
                || ctx.graph.node(e.to).kind() != NodeKind::Query
            {
                continue;
            }
            let q_idx = e.to;
            let op_is_write = match ctx.graph.data(q_idx) {
                NodeData::Query(qp) if qp.operation == "WRITE" => true,
                NodeData::Query(qp) if qp.operation == "READ" => false,
                _ => continue,
            };
            let q_name = &ctx.graph.node(q_idx).name;
            let recv_field = extract_receiver_member_from_query_name(q_name);
            let target_table = recv_field
                .and_then(|f| {
                    let low = f.to_ascii_lowercase();
                    member_table_map
                        .get(&(type_idx, low.clone()))
                        .copied()
                        .or_else(|| {
                            global_member_table
                                .get(&low)
                                .copied()
                                .flatten()
                                .filter(|&tidx| {
                                    let tproj = ctx.graph.owner_project(tidx);
                                    fn_proj.is_none() || tproj.is_none() || fn_proj == tproj
                                })
                        })
                        .or_else(|| {
                            global_table_by_name
                                .get(&low)
                                .copied()
                                .flatten()
                                .filter(|&tidx| {
                                    let tproj = ctx.graph.owner_project(tidx);
                                    fn_proj.is_none() || tproj.is_none() || fn_proj == tproj
                                })
                        })
                })
                .or_else(|| {
                    ctx.graph.out_edges(q_idx).find_map(|qe| {
                        if qe.kind != RelationshipKind::UsesType
                            || ctx.graph.node(qe.to).kind() != NodeKind::Type
                        {
                            return None;
                        }
                        let ent_low = ctx.graph.node(qe.to).name.to_ascii_lowercase();
                        let ent_proj = fn_proj.or_else(|| ctx.graph.owner_project(qe.to));
                        scoped_entity_table
                            .get(&(ent_proj, ent_low.clone()))
                            .map(|&(_, tidx)| tidx)
                            .or_else(|| {
                                global_entity_table
                                    .get(&ent_low)
                                    .and_then(|slot| slot.as_ref().map(|&(_, tidx)| tidx))
                            })
                    })
                })
                .or_else(|| member_table_map.get(&(type_idx, String::new())).copied());

            if let Some(table_idx) = target_table {
                let rel = if op_is_write {
                    RelationshipKind::WritesTo
                } else {
                    RelationshipKind::ReadsFrom
                };
                to_add.push((fn_idx, table_idx, rel));
                to_add.push((q_idx, table_idx, rel));
            }
        }
    }

    for (from, to, rel) in to_add {
        if ctx.graph.add_edge(from, to, rel, EdgeData::None).is_some() {
            stats.edges_added += 1;
        }
    }

    // 4. Propagate `READS_FROM`/`WRITES_TO` from ORM interface/repository methods (e.g.
    //    `OrderRepository.findByStatus`) to direct service callers (`OrderService.loadOpenOrders`).
    let mut caller_table_rels: Vec<(NodeIdx, NodeIdx, RelationshipKind)> = Vec::new();
    for fn_idx in ctx.graph.collect_kind(NodeKind::Function) {
        let is_iface_repo_method = ctx.graph.in_edges(fn_idx).any(|e| {
            e.kind == RelationshipKind::HasMethod
                && matches!(
                    ctx.graph.data(e.from),
                    NodeData::Type(tp) if tp.kind == ce_ontology::TypeKind::Interface
                )
        });
        if !is_iface_repo_method {
            continue;
        }
        let table_rels: Vec<(NodeIdx, RelationshipKind)> = ctx
            .graph
            .out_edges(fn_idx)
            .filter(|e| {
                matches!(
                    e.kind,
                    RelationshipKind::ReadsFrom | RelationshipKind::WritesTo
                ) && ctx.graph.node(e.to).kind() == NodeKind::Table
            })
            .map(|e| (e.to, e.kind))
            .collect();
        if table_rels.is_empty() {
            continue;
        }
        for ce in ctx.graph.in_edges(fn_idx) {
            if ce.kind == RelationshipKind::Calls
                && ctx.graph.node(ce.from).kind() == NodeKind::Function
            {
                for &(tidx, rel) in &table_rels {
                    caller_table_rels.push((ce.from, tidx, rel));
                }
            }
        }
    }
    for (from, to, rel) in caller_table_rels {
        if ctx.graph.add_edge(from, to, rel, EdgeData::None).is_some() {
            stats.edges_added += 1;
        }
    }

    // 5. Fallback for direct repository member method calls (e.g. `repo.save(...)`,
    //    `this.invoiceRepository.update(...)`) captured in `call_slices`.
    //    Strictly scoped to typed repository/DbSet members declared on `type_idx` itself so local
    //    in-memory collections (e.g. `subscriptions.Remove(...)`) never link to unrelated DB tables.
    let mut fn_owner_type: FxHashMap<NodeIdx, NodeIdx> = FxHashMap::default();
    for tidx in ctx.graph.nodes_of_kind(NodeKind::Type) {
        for e in ctx.graph.out_edges(tidx) {
            if e.kind == RelationshipKind::HasMethod
                && ctx.graph.node(e.to).kind() == NodeKind::Function
            {
                fn_owner_type.insert(e.to, tidx);
            }
        }
    }
    let mut slice_table_rels: Vec<(NodeIdx, NodeIdx, RelationshipKind)> = Vec::new();
    for cs in &ctx.scratch.call_slices {
        let Some(recv_raw) = cs.receiver.as_deref() else {
            continue;
        };
        let fn_lang = match ctx.graph.data(cs.caller) {
            NodeData::Function(fp) | NodeData::Test(fp) => fp.language.as_deref().unwrap_or(""),
            _ => "",
        };
        let profile = ctx.semantics.ce_profile_for_language(fn_lang);
        let Some(rel) = classify_orm_repo_call(profile, &cs.callee_name) else {
            continue;
        };

        let fn_proj = ctx.graph.owner_project(cs.caller);
        let recv_low = recv_raw
            .rsplit('.')
            .next()
            .unwrap_or(recv_raw)
            .trim()
            .to_ascii_lowercase();

        // 5a. Typed repository/DbSet member on enclosing type (`this.workspaceRepository.update(...)`).
        let mut resolved_tidx = fn_owner_type
            .get(&cs.caller)
            .and_then(|&type_idx| member_table_map.get(&(type_idx, recv_low.clone())).copied());

        // 5b. Chained `dataSource.getRepository(WorkspaceEntity).update(...)` (TypeORM / MikroORM).
        if resolved_tidx.is_none()
            && let Some(entity_ident) = extract_get_repository_entity(recv_raw)
        {
            resolved_tidx = lookup_bare_entity_table(fn_proj, entity_ident);
        }

        // 5c. `EntityManager` / transaction manager first-arg entity (`manager.update(WorkspaceEntity, ...)`).
        if resolved_tidx.is_none()
            && cs.arg_index == 0
            && is_entity_manager_receiver(&recv_low)
        {
            resolved_tidx = lookup_bare_entity_table(fn_proj, &cs.raw_expr);
        }

        if let Some(tidx) = resolved_tidx {
            slice_table_rels.push((cs.caller, tidx, rel));
        }
    }

    // 5d. Cover 0-arg chained `dataSource.getRepository(WorkspaceEntity).find()` calls present in
    //     `unresolved_refs` even when no `call_slices` arguments were emitted.
    for uref in &ctx.scratch.unresolved_refs {
        if uref.kind != RelationshipKind::Calls {
            continue;
        }
        let Some(recv_raw) = uref.receiver.as_deref() else {
            continue;
        };
        let Some(entity_ident) = extract_get_repository_entity(recv_raw) else {
            continue;
        };
        let fn_lang = match ctx.graph.data(uref.source) {
            NodeData::Function(fp) | NodeData::Test(fp) => fp.language.as_deref().unwrap_or(""),
            _ => "",
        };
        let profile = ctx.semantics.ce_profile_for_language(fn_lang);
        if let Some(rel) = classify_orm_repo_call(profile, &uref.target_name)
            && let Some(tidx) =
                lookup_bare_entity_table(ctx.graph.owner_project(uref.source), entity_ident)
        {
            slice_table_rels.push((uref.source, tidx, rel));
        }
    }

    for (from, to, rel) in slice_table_rels {
        if ctx.graph.add_edge(from, to, rel, EdgeData::None).is_some() {
            stats.edges_added += 1;
        }
    }
}

/// Extracts the entity class identifier from a chained TypeORM/MikroORM repository lookup
/// receiver such as `this.coreDataSource.getRepository(WorkspaceEntity)` or
/// `manager.getTreeRepository(CategoryEntity)`.
fn extract_get_repository_entity(receiver: &str) -> Option<&str> {
    const CALL_PREFIXES: &[&str] = &[
        "getRepository(",
        "getTreeRepository(",
        "getMongoRepository(",
        "getCustomRepository(",
    ];
    for prefix in CALL_PREFIXES {
        if let Some(pos) = receiver.rfind(prefix) {
            let after = &receiver[pos + prefix.len()..];
            let close = after.find(')')?;
            let inside = after[..close].trim();
            let first = inside.split(',').next()?.trim();
            if !first.is_empty() {
                return Some(first);
            }
        }
    }
    None
}

/// Returns `true` when a lowercased receiver name represents a TypeORM/JPA/SQLAlchemy-style
/// `EntityManager` / transactional manager whose first argument is the target entity class.
fn is_entity_manager_receiver(recv_low: &str) -> bool {
    recv_low.ends_with("manager") || matches!(recv_low, "em" | "tx" | "trx")
}

fn classify_orm_repo_call(
    profile: &ce_semantics::LanguageSemanticProfile,
    method: &str,
) -> Option<RelationshipKind> {
    let short = method.rsplit('.').next().unwrap_or(method).trim();
    if profile.is_orm_write_method(short) {
        Some(RelationshipKind::WritesTo)
    } else if profile.is_orm_read_method(short) {
        Some(RelationshipKind::ReadsFrom)
    } else {
        None
    }
}

fn db_provider_str(graph: &crate::graph::WorkGraph, db_idx: NodeIdx) -> Option<String> {
    match graph.data(db_idx) {
        NodeData::Database(dp) => dp.engine.map(|e| e.as_str().to_owned()),
        _ => None,
    }
}

fn materialize_dbcontext_databases(ctx: &mut PassContext<'_>, stats: &mut PassStats) {
    let mut projects_with_db: FxHashSet<NodeIdx> = FxHashSet::default();
    for db_idx in ctx.graph.collect_kind(NodeKind::Database) {
        if let Some(p) = ctx.graph.owner_project(db_idx) {
            projects_with_db.insert(p);
        }
        for e in ctx.graph.in_edges(db_idx) {
            if let Some(p) = ctx.graph.owner_project(e.from) {
                projects_with_db.insert(p);
            }
        }
    }
    let db_ctx_hints: Vec<(NodeIdx, String, Option<String>)> = ctx
        .scratch
        .type_hints
        .iter()
        .filter_map(|(&tidx, h)| {
            if !ctx.graph.is_alive(tidx) || (!h.is_db_context && h.base_types.is_empty()) {
                return None;
            }
            if let Some(owner) = ctx.graph.owner_project(tidx)
                && projects_with_db.contains(&owner)
            {
                return None;
            }
            let lang = match ctx.graph.data(tidx) {
                NodeData::Type(tp) if !tp.is_test => tp.language.as_deref().unwrap_or(""),
                _ => return None,
            };
            let prof = ctx.semantics.profile_for_language(lang);
            let is_db_ctx = h.is_db_context
                || h.base_types.iter().any(|b| {
                    let short = b
                        .split('<')
                        .next()
                        .unwrap_or(b)
                        .rsplit(['.', ':'])
                        .next()
                        .unwrap_or(b)
                        .trim();
                    prof.db_context_bases
                        .iter()
                        .any(|k| k.eq_ignore_ascii_case(short))
                });
            if !is_db_ctx {
                return None;
            }
            let node = ctx.graph.node(tidx);
            Some((tidx, node.name.clone(), node.file_path.clone()))
        })
        .collect();
    for (tidx, tname, file_path) in db_ctx_hints {
        let db_name = tname
            .strip_suffix("DbContext")
            .or_else(|| tname.strip_suffix("Context"))
            .filter(|s| !s.is_empty())
            .unwrap_or(&tname)
            .to_owned();
        let mut db_node = GraphNode::new(
            ids::database_id(&db_name),
            db_name,
            NodeData::Database(ce_ontology::DatabaseProps::default()),
        );
        if let Some(fp) = file_path {
            db_node = db_node.with_file_path(fp);
        }
        let (db_idx, inserted) = ctx.graph.add_node_or_get(db_node);
        if inserted {
            stats.nodes_added += 1;
        }
        let provider = db_provider_str(ctx.graph, db_idx);
        if ctx
            .graph
            .add_edge(
                tidx,
                db_idx,
                RelationshipKind::UsesDb,
                EdgeData::UsesDb(UsesDbEdgeProps {
                    via: Some("efcore".to_owned()),
                    provider,
                    ..Default::default()
                }),
            )
            .is_some()
        {
            stats.edges_added += 1;
        }
    }
}

/// Traces SQL-compatible `Database` affinity per `Function`/`Type` from direct driver/ORM
/// `USES_DB` edges, `Query -[:USES_DB]-> Database` links, and backward call-chain / SQL-argument
/// propagation through database helper wrappers (up to 4 hops along `CALLS`).
fn compute_callable_sql_dbs(ctx: &PassContext<'_>) -> FxHashMap<NodeIdx, Vec<NodeIdx>> {
    let mut callable_dbs: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
    let record = |map: &mut FxHashMap<NodeIdx, Vec<NodeIdx>>, n: NodeIdx, db: NodeIdx| {
        let entry = map.entry(n).or_default();
        if !entry.contains(&db) {
            entry.push(db);
        }
    };

    // 1. Direct `Function|Type -[:USES_DB]-> Database` (SQL-compatible only).
    for db_idx in ctx.graph.nodes_of_kind(NodeKind::Database) {
        if !is_sql_compatible_db(ctx.graph, db_idx) {
            continue;
        }
        for e in ctx.graph.in_edges(db_idx) {
            if e.kind != RelationshipKind::UsesDb {
                continue;
            }
            match ctx.graph.node(e.from).kind() {
                NodeKind::Function => record(&mut callable_dbs, e.from, db_idx),
                NodeKind::Type => {
                    record(&mut callable_dbs, e.from, db_idx);
                    for me in ctx.graph.out_edges(e.from) {
                        if me.kind == RelationshipKind::HasMethod
                            && ctx.graph.node(me.to).kind() == NodeKind::Function
                        {
                            record(&mut callable_dbs, me.to, db_idx);
                        }
                    }
                }
                NodeKind::Query => {
                    for qe in ctx.graph.in_edges(e.from) {
                        if qe.kind == RelationshipKind::QueriesDb
                            && ctx.graph.node(qe.from).kind() == NodeKind::Function
                        {
                            record(&mut callable_dbs, qe.from, db_idx);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    if callable_dbs.is_empty() {
        return callable_dbs;
    }

    // 2. Identify functions accepting `ParameterNature::SqlQuery` or directly executing SQL,
    //    plus callers passing SQL-like arguments in `call_slices`.
    let mut sql_param_fns: FxHashSet<NodeIdx> = FxHashSet::default();
    for p in &ctx.scratch.fn_params {
        if p.nature == Some(ce_ontology::ParameterNature::SqlQuery) {
            sql_param_fns.insert(p.function);
        }
    }
    let mut sql_callers: FxHashSet<NodeIdx> = FxHashSet::default();
    for cs in &ctx.scratch.call_slices {
        if cs
            .resolved_value
            .as_deref()
            .is_some_and(ce_semantics::looks_like_sql)
            || ce_semantics::looks_like_sql(&cs.raw_expr)
        {
            sql_callers.insert(cs.caller);
        }
    }
    for fn_idx in ctx.graph.nodes_of_kind(NodeKind::Function) {
        if ctx.graph.out_edges(fn_idx).any(|e| {
            matches!(
                e.kind,
                RelationshipKind::QueriesDb
                    | RelationshipKind::ReadsFrom
                    | RelationshipKind::WritesTo
            )
        }) {
            sql_callers.insert(fn_idx);
        }
    }

    // 3. Propagate SQL-compatible DB affinity backward along `caller -[:CALLS]-> callee`
    //    when `callee` is a SQL wrapper/helper (accepts a SQL param or is called by a SQL caller).
    for _ in 0..4 {
        let mut additions: Vec<(NodeIdx, NodeIdx)> = Vec::new();
        for (&callee, dbs) in &callable_dbs {
            if ctx.graph.node(callee).kind() != NodeKind::Function {
                continue;
            }
            let callee_accepts_sql = sql_param_fns.contains(&callee);
            for e in ctx.graph.in_edges(callee) {
                if e.kind != RelationshipKind::Calls
                    || ctx.graph.node(e.from).kind() != NodeKind::Function
                {
                    continue;
                }
                let caller = e.from;
                if !(callee_accepts_sql || sql_callers.contains(&caller)) {
                    continue;
                }
                for &db_idx in dbs {
                    let already = callable_dbs
                        .get(&caller)
                        .is_some_and(|v| v.contains(&db_idx));
                    if !already {
                        additions.push((caller, db_idx));
                    }
                }
            }
        }
        if additions.is_empty() {
            break;
        }
        for (caller, db_idx) in additions {
            record(&mut callable_dbs, caller, db_idx);
        }
    }

    callable_dbs
}

fn link_tables_to_databases(
    ctx: &mut PassContext<'_>,
    dbs: &[NodeIdx],
    db_by_name: &FxHashMap<String, NodeIdx>,
    proj_dbs: &FxHashMap<NodeIdx, Vec<NodeIdx>>,
    sem_struct: Option<NodeIdx>,
    stats: &mut PassStats,
) {
    let callable_sql_dbs = compute_callable_sql_dbs(ctx);
    let sql_dbs: Vec<NodeIdx> = dbs
        .iter()
        .copied()
        .filter(|&d| is_sql_compatible_db(ctx.graph, d))
        .collect();

    let tables_for_own = ctx.graph.collect_kind(NodeKind::Table);
    for tidx in tables_for_own {
        let (db_name_hint, schema_hint) = match ctx.graph.data(tidx) {
            NodeData::Table(tp) => (
                tp.database_name.clone(),
                tp.schema.clone().filter(|s| !s.is_empty()),
            ),
            _ => (None, None),
        };
        let mut owner_projects: Vec<NodeIdx> = Vec::new();
        let mut direct_query_dbs: Vec<NodeIdx> = Vec::new();
        let mut caller_evidenced_dbs: Vec<NodeIdx> = Vec::new();
        for e in ctx.graph.in_edges(tidx) {
            if e.kind == RelationshipKind::PersistedIn {
                if let Some(p) = ctx.graph.owner_project(e.from) {
                    owner_projects.push(p);
                }
                if let Some(t_dbs) = callable_sql_dbs.get(&e.from) {
                    for &d in t_dbs {
                        if !caller_evidenced_dbs.contains(&d) {
                            caller_evidenced_dbs.push(d);
                        }
                    }
                }
            } else if matches!(e.kind, RelationshipKind::ReadsFrom | RelationshipKind::WritesTo) {
                match ctx.graph.node(e.from).kind() {
                    NodeKind::Query => {
                        for qe in ctx.graph.out_edges(e.from) {
                            if qe.kind == RelationshipKind::UsesDb
                                && ctx.graph.node(qe.to).kind() == NodeKind::Database
                                && is_sql_compatible_db(ctx.graph, qe.to)
                                && !direct_query_dbs.contains(&qe.to)
                            {
                                direct_query_dbs.push(qe.to);
                            }
                        }
                    }
                    NodeKind::Function | NodeKind::Type => {
                        if !is_test_sql_node(ctx.graph, e.from)
                            && let Some(f_dbs) = callable_sql_dbs.get(&e.from)
                        {
                            for &d in f_dbs {
                                if !caller_evidenced_dbs.contains(&d) {
                                    caller_evidenced_dbs.push(d);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        if owner_projects.is_empty()
            && let Some(p) = ctx.graph.owner_project(tidx)
        {
            owner_projects.push(p);
        }
        owner_projects.sort_by_key(|n| n.0);
        owner_projects.dedup();
        for &pidx in &owner_projects {
            if ctx
                .graph
                .add_edge(pidx, tidx, RelationshipKind::Owns, EdgeData::None)
                .is_some()
            {
                stats.edges_added += 1;
            }
        }

        // Evidence-based attribution hierarchy (strictly SQL-compatible databases only; NEVER Cache/Redis):
        // 1. Explicit `Table.database_name` (from L4 driver rule / ORM / DDL) matching a SQL-compatible DB
        //    (by exact name or by matching engine in the table's project).
        // 2. Direct `Query -[:USES_DB]-> Database` edge from a SQL sink call.
        // 3. Call-chain / library / argument-traced DB from callers accessing this table (`callable_sql_dbs`).
        // 4. Project-scoped SQL-compatible DB fallback (for `.sql` DDL / ORM entities without inline sink).
        // 5. Unowned workspace fallback ONLY when the table has no owner project and there is a single SQL DB.
        let hint_db = db_name_hint.as_deref().and_then(|hint| {
            let low = hint.to_ascii_lowercase();
            db_by_name
                .get(&low)
                .copied()
                .filter(|&d| is_sql_compatible_db(ctx.graph, d))
                .or_else(|| {
                    let hint_eng = ce_ontology::DatabaseEngineKind::from_label(hint)?;
                    if !hint_eng.is_sql_compatible() {
                        return None;
                    }
                    owner_projects.iter().find_map(|p| {
                        let list = proj_dbs.get(p)?;
                        let matching: Vec<NodeIdx> = list
                            .iter()
                            .copied()
                            .filter(|&d| {
                                matches!(ctx.graph.data(d), NodeData::Database(dp) if dp.engine == Some(hint_eng))
                            })
                            .collect();
                        pick_relational_db(ctx.graph, &matching)
                    })
                })
        });
        let matched_db = hint_db
            .or_else(|| pick_relational_db(ctx.graph, &direct_query_dbs))
            .or_else(|| pick_relational_db(ctx.graph, &caller_evidenced_dbs))
            .or_else(|| {
                owner_projects.iter().find_map(|p| {
                    let list = proj_dbs.get(p)?;
                    pick_relational_db(ctx.graph, list)
                })
            })
            .or_else(|| {
                (owner_projects.is_empty() && sql_dbs.len() == 1).then(|| sql_dbs[0])
            });
        if let Some(db_idx) = matched_db {
            let db_name = ctx.graph.node(db_idx).name.clone();
            if let NodeData::Table(tp) = ctx.graph.data_mut(tidx)
                && tp.database_name.is_none()
            {
                tp.database_name = Some(db_name.clone());
            }
            let schema_name = schema_hint.clone().unwrap_or_else(|| "default".to_owned());
            let schema_key = format!("{db_name}:{schema_name}");
            let (sidx, inserted) = ctx.graph.add_node_or_get(GraphNode::new(
                ids::db_schema_id(&schema_key),
                schema_name.clone(),
                NodeData::DbSchema(DbSchemaProps {
                    schema_name,
                    database_name: Some(db_name),
                }),
            ));
            if inserted {
                stats.nodes_added += 1;
            }
            if ctx
                .graph
                .add_edge(db_idx, sidx, RelationshipKind::Contains, EdgeData::None)
                .is_some()
            {
                stats.edges_added += 1;
            }
            if ctx
                .graph
                .add_edge(sidx, tidx, RelationshipKind::Contains, EdgeData::None)
                .is_some()
            {
                stats.edges_added += 1;
            }
        } else if let Some(schema_name) = schema_hint.clone() {
            let (sidx, inserted) = ctx.graph.add_node_or_get(GraphNode::new(
                ids::db_schema_id(&schema_name),
                schema_name.clone(),
                NodeData::DbSchema(DbSchemaProps {
                    schema_name,
                    database_name: None,
                }),
            ));
            if inserted {
                stats.nodes_added += 1;
            }
            if ctx
                .graph
                .add_edge(sidx, tidx, RelationshipKind::Contains, EdgeData::None)
                .is_some()
            {
                stats.edges_added += 1;
            }
        }
        if let Some(ds_name) = schema_hint
            && !ds_name.eq_ignore_ascii_case("default")
            && !ds_name.eq_ignore_ascii_case("public")
            && !ds_name.eq_ignore_ascii_case("dbo")
        {
            let mut ds_node = GraphNode::new(
                ids::dataset_id(&ds_name),
                ds_name.clone(),
                NodeData::DataSet(ce_ontology::TableProps {
                    schema: Some(ds_name),
                    ..Default::default()
                }),
            );
            ds_node.file_path = ctx.graph.node(tidx).file_path.clone();
            let tbl_file = ctx.graph.owner_file(tidx);
            let tbl_proj = ctx.graph.owner_project(tidx);
            let (ds_idx, inserted) = ctx.graph.add_node_or_get(ds_node);
            if inserted {
                ctx.graph.set_owner(ds_idx, tbl_file, tbl_proj, 0);
                stats.nodes_added += 1;
            }
            if let Some(ss) = sem_struct
                && ctx
                    .graph
                    .add_edge(ss, ds_idx, RelationshipKind::Contains, EdgeData::None)
                    .is_some()
            {
                stats.edges_added += 1;
            }
            if let Some(fidx) = tbl_file
                && ctx
                    .graph
                    .add_edge(ds_idx, fidx, RelationshipKind::DeclaredIn, EdgeData::None)
                    .is_some()
            {
                stats.edges_added += 1;
            }
            if ctx
                .graph
                .add_edge(ds_idx, tidx, RelationshipKind::Contains, EdgeData::None)
                .is_some()
            {
                stats.edges_added += 1;
            }
            if ctx
                .graph
                .add_edge(tidx, ds_idx, RelationshipKind::DeclaredIn, EdgeData::None)
                .is_some()
            {
                stats.edges_added += 1;
            }
        }
    }
}

fn has_config_conn_name(graph: &crate::graph::WorkGraph, db_idx: NodeIdx) -> bool {
    matches!(graph.data(db_idx), NodeData::Database(dp) if dp.connection_name.is_some())
}

fn existing_uses_db_via(graph: &crate::graph::WorkGraph, db_idx: NodeIdx) -> Option<String> {
    graph.in_edges(db_idx).find_map(|e| {
        if e.kind == RelationshipKind::UsesDb
            && let EdgeData::UsesDb(props) = &e.data
        {
            props.via.clone()
        } else {
            None
        }
    })
}

fn is_generic_db_key(name: &str) -> bool {
    let tail = name
        .rsplit(['.', ':'])
        .next()
        .unwrap_or(name)
        .trim()
        .to_ascii_lowercase();
    tail == "defaultconnection"
        || tail.ends_with("connectionstring")
        || (tail.ends_with("connection") && tail.len() <= 24)
}

fn extract_db_name_from_conn_str(raw: &str) -> Option<String> {
    for part in raw.split(';') {
        if let Some((k, v)) = part.split_once('=') {
            let kl = k.trim().to_ascii_lowercase();
            if kl == "database" || kl == "initial catalog" {
                let val = v.trim();
                if !val.is_empty() {
                    return Some(val.to_owned());
                }
            }
        }
    }
    if let Some((_, after)) = raw.trim().split_once("://")
        && let Some((_, path)) = after.split_once('/')
    {
        let db = path.split(['?', '#']).next().unwrap_or("").trim();
        if !db.is_empty() && !db.contains('/') {
            return Some(db.to_owned());
        }
    }
    None
}

fn consolidate_synthetic_engine_project_dbs(ctx: &mut PassContext<'_>, stats: &mut PassStats) {
    let proj_names: FxHashSet<String> = ctx
        .graph
        .nodes_of_kind(NodeKind::Project)
        .map(|p| ctx.graph.node(p).name.to_ascii_lowercase())
        .collect();

    let dbs = ctx.graph.collect_kind(NodeKind::Database);
    let mut concrete_named_by_engine: FxHashMap<ce_ontology::DatabaseEngineKind, Vec<NodeIdx>> =
        FxHashMap::default();
    let mut placeholder_dbs: Vec<(NodeIdx, ce_ontology::DatabaseEngineKind)> = Vec::new();
    let mut synthetic_dbs: Vec<(NodeIdx, ce_ontology::DatabaseEngineKind)> = Vec::new();

    for &db_idx in &dbs {
        let (eng_opt, has_conn) = match ctx.graph.data(db_idx) {
            NodeData::Database(dp) => (dp.engine, dp.connection_name.is_some()),
            _ => continue,
        };
        let Some(eng) = eng_opt else {
            continue;
        };
        let name = &ctx.graph.node(db_idx).name;
        let prefix = format!("{}.", eng.as_str());
        let is_synthetic_proj_db = !has_conn
            && name.len() > prefix.len()
            && name[..prefix.len()].eq_ignore_ascii_case(&prefix)
            && proj_names.contains(&name[prefix.len()..].to_ascii_lowercase());
        if is_synthetic_proj_db {
            synthetic_dbs.push((db_idx, eng));
        } else if !has_conn && is_engine_or_driver_placeholder_db_name(name, eng) {
            placeholder_dbs.push((db_idx, eng));
        } else {
            concrete_named_by_engine.entry(eng).or_default().push(db_idx);
        }
    }

    // 1. Merge engine-only / driver-qualified placeholders (`PostgreSQL`, `marten:postgres`, etc.)
    //    and synthetic `{Engine}.{Project}` DBs into the unique concrete named DB of the same
    //    engine when one exists in the workspace.
    let mut remaining_placeholders_by_engine: FxHashMap<
        ce_ontology::DatabaseEngineKind,
        Vec<NodeIdx>,
    > = FxHashMap::default();
    for (db_idx, eng) in placeholder_dbs {
        if let Some(canon_list) = concrete_named_by_engine.get(&eng)
            && canon_list.len() == 1
        {
            let target = canon_list[0];
            if target != db_idx
                && ctx.graph.is_alive(target)
                && ctx.graph.merge_and_tombstone(db_idx, target)
            {
                stats.nodes_pruned += 1;
            }
        } else {
            remaining_placeholders_by_engine
                .entry(eng)
                .or_default()
                .push(db_idx);
        }
    }

    // When multiple placeholders of the same engine remain (e.g. `PostgreSQL` + `marten:postgres`)
    // with no unique concrete named DB, coalesce them into a single engine placeholder.
    for (eng, mut plist) in remaining_placeholders_by_engine {
        if plist.len() <= 1 {
            continue;
        }
        plist.sort_by_key(|d| d.0);
        let canonical = plist
            .iter()
            .copied()
            .find(|&d| ctx.graph.node(d).name.eq_ignore_ascii_case(eng.as_str()))
            .unwrap_or(plist[0]);
        for db_idx in plist {
            if db_idx != canonical
                && ctx.graph.is_alive(db_idx)
                && ctx.graph.is_alive(canonical)
                && ctx.graph.merge_and_tombstone(db_idx, canonical)
            {
                stats.nodes_pruned += 1;
            }
        }
    }

    let mut remaining_by_engine: FxHashMap<ce_ontology::DatabaseEngineKind, Vec<NodeIdx>> =
        FxHashMap::default();
    for (db_idx, eng) in synthetic_dbs {
        if let Some(canon_list) = concrete_named_by_engine.get(&eng)
            && canon_list.len() == 1
        {
            let target = canon_list[0];
            if target != db_idx
                && ctx.graph.is_alive(target)
                && ctx.graph.merge_and_tombstone(db_idx, target)
            {
                stats.nodes_pruned += 1;
            }
        } else if concrete_named_by_engine
            .get(&eng)
            .is_none_or(Vec::is_empty)
        {
            remaining_by_engine.entry(eng).or_default().push(db_idx);
        }
    }

    // 2. When NO non-synthetic DB exists for engine `E` and multiple synthetic `{E}.{Proj}` DBs
    //    exist, merge only synthetic DBs whose owning projects share a `Project -[:DEPENDS_ON]-> Project`
    //    relationship (so `Api -> Infrastructure.EF` consolidates, while independent microservices
    //    `OrderService` and `BillingService` keep separate DBs).
    let mut proj_by_name_low: FxHashMap<String, NodeIdx> = FxHashMap::default();
    for pidx in ctx.graph.nodes_of_kind(NodeKind::Project) {
        proj_by_name_low.insert(ctx.graph.node(pidx).name.to_ascii_lowercase(), pidx);
    }
    let proj_depends_on = |a: NodeIdx, b: NodeIdx| -> bool {
        ctx.graph
            .out_edges(a)
            .any(|e| e.kind == RelationshipKind::DependsOn && e.to == b)
            || ctx
                .graph
                .out_edges(b)
                .any(|e| e.kind == RelationshipKind::DependsOn && e.to == a)
    };
    let mut merge_pairs: Vec<(NodeIdx, NodeIdx)> = Vec::new();
    for (eng, mut synth_list) in remaining_by_engine {
        if synth_list.len() <= 1 {
            continue;
        }
        synth_list.sort_by_key(|d| d.0);
        let prefix = format!("{}.", eng.as_str());
        let db_proj: Vec<(NodeIdx, Option<NodeIdx>)> = synth_list
            .iter()
            .map(|&d| {
                let n = &ctx.graph.node(d).name;
                let p = n
                    .get(prefix.len()..)
                    .and_then(|s| proj_by_name_low.get(&s.to_ascii_lowercase()).copied());
                (d, p)
            })
            .collect();
        // Connected components over `proj_depends_on`.
        let mut visited = vec![false; db_proj.len()];
        for start in 0..db_proj.len() {
            if visited[start] {
                continue;
            }
            visited[start] = true;
            let mut comp = vec![start];
            let mut head = 0;
            while head < comp.len() {
                let cur = comp[head];
                head += 1;
                if let Some(cp) = db_proj[cur].1 {
                    for nxt in 0..db_proj.len() {
                        if !visited[nxt]
                            && let Some(np) = db_proj[nxt].1
                            && proj_depends_on(cp, np)
                        {
                            visited[nxt] = true;
                            comp.push(nxt);
                        }
                    }
                }
            }
            if comp.len() <= 1 {
                continue;
            }
            let Some(canonical) = comp
                .iter()
                .map(|&i| db_proj[i].0)
                .max_by_key(|&d| (ctx.graph.in_edges(d).count(), std::cmp::Reverse(d.0)))
            else {
                continue;
            };
            for &i in &comp {
                let db_idx = db_proj[i].0;
                if db_idx != canonical {
                    merge_pairs.push((db_idx, canonical));
                }
            }
        }
    }
    for (db_idx, canonical) in merge_pairs {
        if ctx.graph.is_alive(db_idx)
            && ctx.graph.is_alive(canonical)
            && ctx.graph.merge_and_tombstone(db_idx, canonical)
        {
            stats.nodes_pruned += 1;
        }
    }
}

fn normalize_and_merge_databases(ctx: &mut PassContext<'_>, stats: &mut PassStats) {
    let mut cfg_conn_by_key: FxHashMap<String, String> = FxHashMap::default();
    let mut cfg_files: Vec<NodeIdx> = ctx.scratch.config_kv.keys().copied().collect();
    cfg_files.sort_by_key(|n| n.0);
    for fidx in cfg_files {
        let Some(entries) = ctx.scratch.config_kv.get(&fidx) else {
            continue;
        };
        for e in entries {
            let tail = e
                .key
                .rsplit([':', '.'])
                .next()
                .unwrap_or(&e.key)
                .trim()
                .to_ascii_lowercase();
            if let Some(db) = extract_db_name_from_conn_str(&e.value) {
                cfg_conn_by_key.insert(tail, db);
            }
        }
    }

    let dbs = ctx.graph.collect_kind(NodeKind::Database);
    let mut existing_dbs_by_low: FxHashMap<String, NodeIdx> = FxHashMap::default();
    for &d in &dbs {
        let low = ctx.graph.node(d).name.to_ascii_lowercase();
        if !low.is_empty() {
            existing_dbs_by_low.entry(low).or_insert(d);
        }
    }
    for db_idx in dbs {
        let cur_name = ctx.graph.node(db_idx).name.clone();
        let is_generic = is_generic_db_key(&cur_name);
        let conn_hint = match ctx.graph.data(db_idx) {
            NodeData::Database(dp) => dp.connection_name.clone(),
            _ => None,
        };
        let conn_tail = cur_name
            .rsplit(['.', ':'])
            .next()
            .unwrap_or(&cur_name)
            .trim()
            .to_ascii_lowercase();
        let resolved = conn_hint
            .as_deref()
            .and_then(|c| {
                extract_db_name_from_conn_str(c).or_else(|| {
                    (!c.is_empty()
                        && !c.contains('=')
                        && !c.contains(' ')
                        && !is_generic_db_key(c)
                        && !c.eq_ignore_ascii_case(&cur_name))
                    .then(|| c.to_owned())
                })
            })
            .or_else(|| cfg_conn_by_key.get(&conn_tail).cloned())
            .or_else(|| cfg_conn_by_key.get(&cur_name.to_ascii_lowercase()).cloned());
        if let Some(real_name) = resolved
            && !real_name.eq_ignore_ascii_case(&cur_name)
        {
            let real_low = real_name.to_ascii_lowercase();
            let existing_by_name = existing_dbs_by_low.get(&real_low).copied();
            if let Some(canonical) = existing_by_name {
                if canonical != db_idx && ctx.graph.merge_and_tombstone(db_idx, canonical) {
                    stats.nodes_pruned += 1;
                    stats.refs_resolved += 1;
                }
                continue;
            }
            if !is_generic {
                continue;
            }
            let new_id = ids::database_id(&real_name);
            ctx.graph.node_mut(db_idx).name = real_name;
            if !ctx.graph.rename_node_id(db_idx, new_id.clone())
                && let Some(canonical) = ctx.graph.get_by_id(&new_id)
                && canonical != db_idx
                && ctx.graph.merge_and_tombstone(db_idx, canonical)
            {
                stats.nodes_pruned += 1;
            }
            stats.refs_resolved += 1;
        }
    }

    for db_idx in ctx.graph.collect_kind(NodeKind::Database) {
        let name = ctx.graph.node(db_idx).name.trim();
        if is_unresolved_template_db_name(name) && ctx.graph.tombstone_node(db_idx) {
            stats.nodes_pruned += 1;
        }
    }

    let mut canonical_by_low: FxHashMap<String, NodeIdx> = FxHashMap::default();
    for db_idx in ctx.graph.collect_kind(NodeKind::Database) {
        let low = canonical_db_merge_key(&ctx.graph.node(db_idx).name);
        if let Some(&canonical) = canonical_by_low.get(&low) {
            if canonical != db_idx && ctx.graph.merge_and_tombstone(db_idx, canonical) {
                stats.nodes_pruned += 1;
            }
        } else {
            canonical_by_low.insert(low, db_idx);
        }
    }
}

fn is_unresolved_template_db_name(name: &str) -> bool {
    let t = name.trim();
    if t.is_empty() {
        return true;
    }
    (t.starts_with('%') && t.ends_with('%') && t.len() >= 3)
        || (t.starts_with("${") && t.ends_with('}'))
        || (t.starts_with("{{") && t.ends_with("}}"))
        || (t.starts_with('<') && t.ends_with('>') && t.len() >= 3)
}

fn is_engine_or_driver_placeholder_db_name(
    name: &str,
    eng: ce_ontology::DatabaseEngineKind,
) -> bool {
    let low = name.trim().to_ascii_lowercase();
    if low.is_empty() {
        return true;
    }
    if low == eng.as_str().to_ascii_lowercase()
        || ce_ontology::DatabaseEngineKind::from_label(&low).is_some()
    {
        return true;
    }
    if ce_semantics::typed_bridge::is_generic_orm_database_name(&low) {
        return true;
    }
    // Driver/ORM-qualified engine placeholders such as `marten:postgres`, `ef:postgresql`, `prisma:mysql`
    if let Some((_, suffix)) = low.split_once(':')
        && (suffix == eng.as_str().to_ascii_lowercase()
            || ce_ontology::DatabaseEngineKind::from_label(suffix).is_some())
    {
        return true;
    }
    false
}

#[inline]
fn canonical_db_merge_key(name: &str) -> String {
    ce_semantics::lexicon::canonical_db_merge_key(name)
}

#[inline]
fn is_rollback_migration_path(path: &str) -> bool {
    ce_semantics::lexicon::is_rollback_migration_file(path)
}

fn is_system_catalog_table_name(tbl_low: &str, schema_low: Option<&str>) -> bool {
    if schema_low.is_some_and(ce_semantics::sql::is_system_catalog_schema) {
        return true;
    }
    ce_semantics::sql::is_system_catalog_table_prefix(tbl_low)
        || ce_semantics::sql::is_migration_history_table_name(tbl_low)
        || (schema_low.is_none()
            && ce_semantics::sql::is_unqualified_catalog_view_name(tbl_low))
}

fn prune_test_only_databases(ctx: &mut PassContext<'_>, stats: &mut PassStats) {
    let dbs = ctx.graph.collect_kind(NodeKind::Database);
    for db_idx in dbs {
        let has_non_test_table = ctx.graph.out_edges(db_idx).any(|e| {
            if e.kind == RelationshipKind::Contains && ctx.graph.is_alive(e.to) {
                match ctx.graph.node(e.to).kind() {
                    NodeKind::Table => !is_test_sql_node(ctx.graph, e.to),
                    NodeKind::DbSchema => ctx.graph.out_edges(e.to).any(|se| {
                        se.kind == RelationshipKind::Contains
                            && ctx.graph.is_alive(se.to)
                            && ctx.graph.node(se.to).kind() == NodeKind::Table
                            && !is_test_sql_node(ctx.graph, se.to)
                    }),
                    _ => false,
                }
            } else {
                false
            }
        });
        if has_non_test_table {
            continue;
        }
        if ce_semantics::lexicon::is_test_database_name(&ctx.graph.node(db_idx).name) {
            if ctx.graph.tombstone_node(db_idx) {
                stats.nodes_pruned += 1;
            }
            continue;
        }
        let callers: Vec<NodeIdx> = ctx
            .graph
            .in_edges(db_idx)
            .filter(|e| {
                matches!(
                    e.kind,
                    RelationshipKind::UsesDb
                        | RelationshipKind::QueriesDb
                        | RelationshipKind::Configures
                ) && ctx.graph.is_alive(e.from)
                    && !matches!(
                        ctx.graph.node(e.from).kind(),
                        NodeKind::Project
                            | NodeKind::Library
                            | NodeKind::Service
                            | NodeKind::App
                            | NodeKind::Worker
                            | NodeKind::CliTool
                            | NodeKind::TestSuite
                            | NodeKind::Cluster
                    )
            })
            .map(|e| e.from)
            .collect();
        let all_test = if !callers.is_empty() {
            callers.iter().all(|&c| is_test_sql_node(ctx.graph, c))
        } else {
            is_test_sql_node(ctx.graph, db_idx)
        };
        if all_test && ctx.graph.tombstone_node(db_idx) {
            stats.nodes_pruned += 1;
        }
    }
}

fn node_effective_path(graph: &crate::graph::WorkGraph, idx: NodeIdx) -> &str {
    let n = graph.node(idx);
    if let Some(p) = n.file_path.as_deref().or(n.path.as_deref()) {
        return p;
    }
    if let Some(fidx) = graph.owner_file(idx) {
        let fn_node = graph.node(fidx);
        if let Some(p) = fn_node.path.as_deref().or(fn_node.file_path.as_deref()) {
            return p;
        }
    }
    ""
}

fn is_unconfirmed_sql_table_in_non_app_scope(
    graph: &crate::graph::WorkGraph,
    tidx: NodeIdx,
) -> bool {
    let has_confirmed_db_or_orm = graph.in_edges(tidx).any(|e| {
        graph.is_alive(e.from)
            && ((e.kind == RelationshipKind::Contains
                && matches!(
                    graph.node(e.from).kind(),
                    NodeKind::Database | NodeKind::DbSchema
                ))
                || (e.kind == RelationshipKind::PersistedIn
                    && graph.node(e.from).kind() == NodeKind::Type))
    });
    if has_confirmed_db_or_orm {
        return false;
    }
    let path = node_effective_path(graph, tidx);
    if !path.is_empty()
        && (ce_semantics::lexicon::is_docs_or_example_dir(path)
            || ce_semantics::lexicon::is_generic_test_dir(path))
    {
        return true;
    }
    let Some(owner_proj) = graph.owner_project(tidx) else {
        return false;
    };
    if is_non_runtime_or_test_project(graph, owner_proj) {
        return true;
    }
    // Declarative schema/DDL files (e.g. `.prisma`, non-rollback `.sql`) in shared monorepo
    // data packages (e.g. `@formbricks/database`, `@calcom/prisma`) materialize confirmed schema
    // tables; self-implemented ORM/driver packages only suppress unconfirmed query-derived tables.
    let owner_lang = graph.owner_file(tidx).and_then(|f| match graph.data(f) {
        NodeData::File(fp) => fp.language.as_deref(),
        _ => None,
    });
    if !path.is_empty() && ce_semantics::lexicon::is_declarative_schema_file(path, owner_lang) {
        return false;
    }
    let pkg_ident = project_package_ident(graph, owner_proj);
    ce_semantics::lexicon::is_exact_known_framework_or_db_package(pkg_ident)
        && graph.in_edges(tidx).any(|e| {
            graph.is_alive(e.from)
                && matches!(e.kind, RelationshipKind::ReadsFrom | RelationshipKind::WritesTo)
                && graph.node(e.from).kind() == NodeKind::Query
        })
}

fn materialize_const_conn_str_databases(ctx: &mut PassContext<'_>, stats: &mut PassStats) {
    let mut file_ids: Vec<NodeIdx> = ctx.scratch.const_tables.keys().copied().collect();
    file_ids.sort_by_key(|n| n.0);
    for fidx in file_ids {
        if !ctx.graph.is_alive(fidx) || is_test_sql_node(ctx.graph, fidx) {
            continue;
        }
        let owner_proj = ctx.graph.owner_project(fidx);
        if owner_proj.is_some_and(|p| is_non_runtime_or_test_project(ctx.graph, p)) {
            continue;
        }
        let Some(entries) = ctx.scratch.const_tables.get(&fidx) else {
            continue;
        };
        for entry in entries {
            if entry.is_call_derived {
                continue;
            }
            let raw = entry.value.trim();
            if raw.len() < 8 {
                continue;
            }
            let low = raw.to_ascii_lowercase();
            let has_dsn_shape = low.contains("://") || (low.contains(';') && low.contains('='));
            if !has_dsn_shape {
                continue;
            }
            if ce_semantics::typed_bridge::is_non_database_connection_string(
                &entry.name.to_ascii_lowercase(),
                &low,
            ) {
                continue;
            }
            let Some(eng) = ce_semantics::typed_bridge::detect_db_engine_from_conn_str(&low) else {
                continue;
            };
            let db_name = extract_db_name_from_conn_str(raw)
                .filter(|n| !n.is_empty() && !is_unresolved_template_db_name(n))
                .unwrap_or_else(|| eng.as_str().to_owned());
            let (db_idx, inserted) = ctx.graph.add_node_or_get(GraphNode::new(
                ids::database_id(&db_name),
                db_name,
                NodeData::Database(ce_ontology::DatabaseProps {
                    engine: Some(eng),
                    category: Some(eng.category()),
                    connection_name: Some(entry.name.clone()),
                }),
            ));
            if inserted {
                stats.nodes_added += 1;
            }
            let edge_props = EdgeData::UsesDb(UsesDbEdgeProps {
                via: Some("conn-str".to_owned()),
                provider: Some(eng.as_str().to_owned()),
                ..Default::default()
            });
            if ctx
                .graph
                .add_edge(fidx, db_idx, RelationshipKind::UsesDb, edge_props.clone())
                .is_some()
            {
                stats.edges_added += 1;
            }
            if let Some(pidx) = owner_proj
                && ctx
                    .graph
                    .add_edge(pidx, db_idx, RelationshipKind::UsesDb, edge_props)
                    .is_some()
            {
                stats.edges_added += 1;
            }
        }
    }
}

fn prune_system_catalog_tables_and_schemas(ctx: &mut PassContext<'_>, stats: &mut PassStats) {
    for qidx in ctx.graph.collect_kind(NodeKind::Query) {
        let qpath = node_effective_path(ctx.graph, qidx);
        let rollback_query = !qpath.is_empty() && is_rollback_migration_path(qpath);
        let docs_or_script_query = ctx
            .graph
            .owner_project(qidx)
            .is_some_and(|p| is_docs_or_script_project(ctx.graph, p))
            || (!qpath.is_empty() && ce_semantics::lexicon::is_docs_or_example_dir(qpath));
        if (rollback_query || docs_or_script_query) && ctx.graph.tombstone_node(qidx) {
            stats.nodes_pruned += 1;
        }
    }

    let mut canonical_table_by_key: FxHashMap<(String, String), NodeIdx> = FxHashMap::default();
    for tidx in ctx.graph.collect_kind(NodeKind::Table) {
        let raw_name = ctx.graph.node(tidx).name.trim().to_owned();
        let name_low = raw_name.to_ascii_lowercase();
        let unqual_low = name_low.rsplit('.').next().unwrap_or(&name_low);
        let has_bad_chars = !raw_name.bytes().any(|b| b.is_ascii_alphanumeric())
            || raw_name.starts_with("__")
            || raw_name.bytes().any(|b| {
                matches!(
                    b,
                    b'{' | b'}'
                        | b'$'
                        | b'%'
                        | b':'
                        | b' '
                        | b'\t'
                        | b'\r'
                        | b'\n'
                        | b'\\'
                        | b'"'
                        | b'\''
                        | b'`'
                        | b'('
                        | b')'
                        | b','
                        | b';'
                        | b'*'
                        | b'?'
                        | b'='
                        | b'<'
                        | b'>'
                        | b'['
                        | b']'
                )
            })
            || raw_name.split_once('.').is_some_and(|(_, rhs)| {
                rhs.starts_with('_') || rhs.eq_ignore_ascii_case("query") || rhs.eq_ignore_ascii_case("queryid")
            });
        let schema_low = match ctx.graph.data(tidx) {
            NodeData::Table(tp) => tp
                .schema
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_ascii_lowercase),
            _ => None,
        };
        let owner_path = node_effective_path(ctx.graph, tidx);
        let rollback_only = !owner_path.is_empty()
            && is_rollback_migration_path(owner_path)
            && !ctx.graph.in_edges(tidx).any(|e| {
                matches!(e.kind, RelationshipKind::ReadsFrom | RelationshipKind::WritesTo)
                    && ctx
                        .graph
                        .node(e.from)
                        .file_path
                        .as_deref()
                        .is_some_and(|p| !is_rollback_migration_path(p))
            });
        let test_only = is_test_sql_node(ctx.graph, tidx);
        let lexicon_rejected = ce_semantics::lexicon::is_sql_non_table_identifier(&name_low)
            || ce_semantics::lexicon::is_sql_non_table_identifier(unqual_low)
            || (schema_low.is_none() && ce_semantics::lexicon::is_sql_reserved_word(&name_low));
        if name_low.len() <= 1
            || has_bad_chars
            || (schema_low.is_none() && ce_semantics::sql::is_sql_noise_table_name(&name_low))
            || lexicon_rejected
            || is_system_catalog_table_name(&name_low, schema_low.as_deref())
            || rollback_only
            || test_only
            || is_unconfirmed_sql_table_in_non_app_scope(ctx.graph, tidx)
        {
            if ctx.graph.tombstone_node(tidx) {
                stats.nodes_pruned += 1;
            }
            continue;
        }
        // Deduplicate identical tables created across multiple SQL migration files.
        let canon_key = (schema_low.unwrap_or_default(), name_low);
        if let Some(&existing) = canonical_table_by_key.get(&canon_key) {
            if existing != tidx && ctx.graph.merge_and_tombstone(tidx, existing) {
                stats.nodes_pruned += 1;
            }
        } else {
            canonical_table_by_key.insert(canon_key, tidx);
        }
    }
    for sidx in ctx.graph.collect_kind(NodeKind::DbSchema) {
        let schema_low = match ctx.graph.data(sidx) {
            NodeData::DbSchema(sp) => sp.schema_name.trim().to_ascii_lowercase(),
            _ => ctx.graph.node(sidx).name.trim().to_ascii_lowercase(),
        };
        if ce_semantics::sql::is_system_catalog_schema(&schema_low)
            && ctx.graph.tombstone_node(sidx)
        {
            stats.nodes_pruned += 1;
        }
    }
}

fn is_collection_type_expr(
    dt: &str,
    lang: &str,
    semantics: &crate::semantics::SemanticsRegistry,
) -> bool {
    let t = dt.trim();
    if t.ends_with("[]") {
        return true;
    }
    if semantics.ce_profile_for_language(lang).is_orm_collection_type(t) {
        return true;
    }
    lang.is_empty() && ce_semantics::typed_bridge::is_orm_collection_type_any(t)
}

fn link_entity_fk_references(ctx: &mut PassContext<'_>, stats: &mut PassStats) {
    let mut entity_tables: FxHashMap<(Option<NodeIdx>, String), NodeIdx> = FxHashMap::default();
    let mut global_entity_tables: FxHashMap<String, Option<NodeIdx>> = FxHashMap::default();
    for tidx in ctx.graph.nodes_of_kind(NodeKind::Type) {
        let proj = ctx.graph.owner_project(tidx);
        let tname = ctx.graph.node(tidx).name.to_ascii_lowercase();
        for e in ctx.graph.out_edges(tidx) {
            if e.kind == RelationshipKind::PersistedIn
                && ctx.graph.node(e.to).kind() == NodeKind::Table
            {
                entity_tables.entry((proj, tname.clone())).or_insert(e.to);
                match global_entity_tables.get_mut(&tname) {
                    None => {
                        global_entity_tables.insert(tname.clone(), Some(e.to));
                    }
                    Some(slot) if *slot != Some(e.to) => *slot = None,
                    _ => {}
                }
            }
        }
    }
    if entity_tables.is_empty() {
        return;
    }

    let mut to_add: Vec<(NodeIdx, NodeIdx)> = Vec::new();
    for src_ty in ctx.graph.nodes_of_kind(NodeKind::Type) {
        let proj = ctx.graph.owner_project(src_ty);
        let src_lang = match ctx.graph.data(src_ty) {
            NodeData::Type(tp) => tp.language.as_deref().unwrap_or("").to_owned(),
            _ => String::new(),
        };
        let src_tname = ctx.graph.node(src_ty).name.to_ascii_lowercase();
        let Some(&src_tbl) = entity_tables.get(&(proj, src_tname)) else {
            continue;
        };
        for e in ctx.graph.out_edges(src_ty) {
            if e.kind != RelationshipKind::HasMember {
                continue;
            }
            let NodeData::Member(mp) = ctx.graph.data(e.to) else {
                continue;
            };
            let Some(ref raw_dt) = mp.data_type else {
                continue;
            };
            if is_collection_type_expr(raw_dt, &src_lang, ctx.semantics) {
                continue;
            }
            let clean_dt = raw_dt
                .trim()
                .trim_end_matches(['?', '!'])
                .rsplit(['.', ':'])
                .next()
                .unwrap_or(raw_dt)
                .trim()
                .to_ascii_lowercase();
            let tgt_tbl = entity_tables
                .get(&(proj, clean_dt.clone()))
                .copied()
                .or_else(|| global_entity_tables.get(&clean_dt).and_then(|o| *o));
            if let Some(tt) = tgt_tbl
                && tt != src_tbl
            {
                to_add.push((src_tbl, tt));
            }
        }
    }
    for (src_tbl, tgt_tbl) in to_add {
        if ctx
            .graph
            .add_edge(src_tbl, tgt_tbl, RelationshipKind::References, EdgeData::None)
            .is_some()
        {
            stats.edges_added += 1;
        }
    }
}

/// Populates creation-time `RolledUpEvidenceProps` (`evidence_ids`, `evidence_count`,
/// `evidence_truncated`) on existing `Project -[:USES_DB]-> Database` and
/// `Project -[:OWNS]-> Table` edges from contributing symbol-level edges.
fn record_project_db_rolled_up_evidence(graph: &mut crate::graph::WorkGraph) {
    use ce_ontology::{RolledUpEvidenceProps, DEFAULT_EVIDENCE_CAP};

    let mut table_to_dbs: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
    let dbs = graph.collect_kind(NodeKind::Database);
    for &db_idx in &dbs {
        for e1 in graph.out_edges(db_idx) {
            if e1.kind != RelationshipKind::Contains {
                continue;
            }
            let k1 = graph.node(e1.to).kind();
            if k1 == NodeKind::Table {
                table_to_dbs.entry(e1.to).or_default().push(db_idx);
            } else if k1 == NodeKind::DbSchema {
                for e2 in graph.out_edges(e1.to) {
                    if e2.kind == RelationshipKind::Contains
                        && graph.node(e2.to).kind() == NodeKind::Table
                    {
                        table_to_dbs.entry(e2.to).or_default().push(db_idx);
                    }
                }
            }
        }
    }

    let mut pending: Vec<(NodeIdx, RelationshipKind, NodeIdx, String)> = Vec::new();

    for &db_idx in &dbs {
        let db_id = graph.node(db_idx).id.clone();
        for e in graph.in_edges(db_idx) {
            let fk = graph.node(e.from).kind();
            if matches!(
                fk,
                NodeKind::Function | NodeKind::Type | NodeKind::Query | NodeKind::File
            ) && matches!(
                e.kind,
                RelationshipKind::UsesDb
                    | RelationshipKind::Configures
                    | RelationshipKind::QueriesDb
                    | RelationshipKind::ReadsFrom
                    | RelationshipKind::WritesTo
            ) && let Some(proj) = graph.owner_project(e.from)
            {
                let identity =
                    RolledUpEvidenceProps::format_edge_identity(&graph.node(e.from).id, e.kind, &db_id);
                pending.push((proj, RelationshipKind::UsesDb, db_idx, identity));
            }
        }
    }

    for tbl_idx in graph.collect_kind(NodeKind::Table) {
        let tbl_id = graph.node(tbl_idx).id.clone();
        let owner_dbs = table_to_dbs.get(&tbl_idx);
        for e in graph.in_edges(tbl_idx) {
            let fk = graph.node(e.from).kind();
            if matches!(
                fk,
                NodeKind::Function | NodeKind::Type | NodeKind::Query | NodeKind::File
            ) && matches!(
                e.kind,
                RelationshipKind::ReadsFrom
                    | RelationshipKind::WritesTo
                    | RelationshipKind::PersistedIn
                    | RelationshipKind::Configures
            ) && let Some(proj) = graph.owner_project(e.from)
            {
                let identity = RolledUpEvidenceProps::format_edge_identity(
                    &graph.node(e.from).id,
                    e.kind,
                    &tbl_id,
                );
                pending.push((proj, RelationshipKind::Owns, tbl_idx, identity.clone()));
                if let Some(db_list) = owner_dbs {
                    for &db_idx in db_list {
                        pending.push((proj, RelationshipKind::UsesDb, db_idx, identity.clone()));
                    }
                }
            }
        }
    }

    for (from, kind, to, identity) in pending {
        if let Some(eidx) = graph.get_edge(from, kind, to) {
            graph
                .edge_mut(eidx)
                .data
                .record_rolled_up_identity(identity, DEFAULT_EVIDENCE_CAP);
        }
    }
}

/// Extracts the first generic type argument name from a type expression
/// (e.g. `"Repository<DomainSettleEntity>"` -> `Some("DomainSettleEntity")`,
/// `"JpaRepository<Order, Long>"` -> `Some("Order")`).
fn extract_first_generic_type_arg(dt: &str) -> Option<&str> {
    let start = dt.find('<')?;
    let rest = &dt[start + 1..];
    let end = rest.find([',', '>', '<'])?;
    let arg = rest[..end].trim();
    let short = arg.rsplit(['.', ':']).next().unwrap_or(arg).trim();
    (!short.is_empty()
        && !short.contains(['<', '>', ' ', '\t', '(', ')', '[', ']', '?']))
    .then_some(short)
}

/// Extracts the receiver member identifier from an ORM query label such as
/// `"TypeORM: this.domainSettleRepository.findAndCount:37"` -> `Some("domainSettleRepository")`.
fn extract_receiver_member_from_query_name(name: &str) -> Option<&str> {
    let after_colon = name.split_once(": ")?.1;
    let without_line = after_colon
        .rsplit_once(':')
        .map_or(after_colon, |(head, tail)| {
            if tail.chars().all(|c| c.is_ascii_digit()) {
                head
            } else {
                after_colon
            }
        });
    let (recv, _method) = without_line.rsplit_once('.')?;
    let leaf = recv.rsplit('.').next().unwrap_or(recv).trim();
    (!leaf.is_empty()).then_some(leaf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::WorkGraph;
    use crate::graph::scratch::{AnalysisScratch, ConfigEntry};
    use crate::passes::GraphPass;
    use crate::semantics::SemanticsRegistry;
    use ce_ontology::{
        CloudProps, DatabaseEngineKind, DatabaseProps, FileProps, ProjectProps, TableProps,
    };
    use ce_parser_sdk::ParserRegistry;

    #[test]
    fn single_dbschema_per_bound_table_and_cloud_does_not_hijack_first_db() {
        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();

        let (pidx, _) = g.add_node_or_get(GraphNode::new(
            "proj:api",
            "Api",
            NodeData::Project(ProjectProps {
                ecosystem: "dotnet".to_owned(),
                ..Default::default()
            }),
        ));
        let (cfg_file, _) = g.add_node_or_get(
            GraphNode::new(
                "file:Api/appsettings.json",
                "appsettings.json",
                NodeData::File(FileProps::default()),
            )
            .with_file_path("Api/appsettings.json"),
        );
        g.set_owner(cfg_file, None, Some(pidx), 0);

        let (db_idx, _) = g.add_node_or_get(GraphNode::new(
            ids::database_id("orders_db"),
            "orders_db",
            NodeData::Database(DatabaseProps {
                engine: Some(DatabaseEngineKind::PostgreSql),
                ..Default::default()
            }),
        ));
        g.set_owner(db_idx, Some(cfg_file), Some(pidx), 0);
        g.add_edge(
            pidx,
            db_idx,
            RelationshipKind::UsesDb,
            EdgeData::UsesDb(UsesDbEdgeProps::default()),
        );

        let (tbl_idx, _) = g.add_node_or_get(GraphNode::new(
            ids::table_id(Some("billing"), "orders"),
            "orders",
            NodeData::Table(TableProps {
                schema: Some("billing".to_owned()),
                ..Default::default()
            }),
        ));
        g.set_owner(tbl_idx, Some(cfg_file), Some(pidx), 0);

        let (cs_idx, _) = g.add_node_or_get(GraphNode::new(
            "cloudsvc:s3-bucket",
            "S3Bucket",
            NodeData::CloudService(CloudProps {
                provider: Some("AWS".to_owned()),
                ..Default::default()
            }),
        ));
        g.set_owner(cs_idx, Some(cfg_file), Some(pidx), 0);

        scratch.config_kv.entry(cfg_file).or_default().push(ConfigEntry {
            key: "Storage:BlobEndpoint".to_owned(),
            value: "https://acct.blob.core.windows.net/files".to_owned(),
            line: 4,
        });

        let parsers = ParserRegistry::new();
        let semantics = SemanticsRegistry::with_all_platforms();
        let opts = crate::IndexOptions::new(".", ".ce/graph.db");
        let mut ctx = PassContext {
            graph: &mut g,
            scratch: &mut scratch,
            parsers: &parsers,
            semantics: &semantics,
            options: &opts,
        };
        DatabasesPass.run(&mut ctx);

        // Exactly 1 DbSchema node (`orders_db:billing`), never a duplicate unattached `billing` schema.
        let schemas = g.collect_kind(NodeKind::DbSchema);
        assert_eq!(schemas.len(), 1, "expected 1 DbSchema node, got {schemas:?}");

        // `orders_db` (local Postgres) must NOT be misattributed to AWS or Azure.
        let db_hosted_in: Vec<String> = g
            .out_edges(db_idx)
            .filter(|e| e.kind == RelationshipKind::HostedIn)
            .map(|e| g.node(e.to).name.clone())
            .collect();
        assert!(
            db_hosted_in.is_empty(),
            "unrelated Postgres DB must not be hosted in AWS/Azure: {db_hosted_in:?}"
        );

        // `CloudService` links itself to AWS; config_kv links owning Project to Azure.
        assert!(
            g.out_edges(cs_idx)
                .any(|e| e.kind == RelationshipKind::HostedIn && g.node(e.to).name == "AWS"),
            "CloudService should link directly to AWS"
        );
        assert!(
            g.out_edges(pidx)
                .any(|e| e.kind == RelationshipKind::HostedIn && g.node(e.to).name == "Azure"),
            "config_kv cloud endpoint should link to owning project, not dbs[0]"
        );
    }

    #[test]
    fn dev_dependencies_test_sql_and_shared_storage_crate_do_not_multiply_databases() {
        use ce_ontology::{DependencyEdgeProps, FunctionProps, PackageProps, QueryProps};

        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();

        let (storage, _) = g.add_node_or_get(GraphNode::new(
            "proj:storage",
            "ce-storage",
            NodeData::Project(ProjectProps {
                ecosystem: "rust".to_owned(),
                ..Default::default()
            }),
        ));
        let (http, _) = g.add_node_or_get(GraphNode::new(
            "proj:http",
            "ce-http-server",
            NodeData::Project(ProjectProps {
                ecosystem: "rust".to_owned(),
                ..Default::default()
            }),
        ));
        let (compiler, _) = g.add_node_or_get(GraphNode::new(
            "proj:compiler",
            "cypher-sql",
            NodeData::Project(ProjectProps {
                ecosystem: "rust".to_owned(),
                ..Default::default()
            }),
        ));
        let (uast, _) = g.add_node_or_get(GraphNode::new(
            "proj:uast",
            "ce-uast",
            NodeData::Project(ProjectProps {
                ecosystem: "rust".to_owned(),
                ..Default::default()
            }),
        ));
        let (parser, _) = g.add_node_or_get(GraphNode::new(
            "proj:parser",
            "ce-parser-common",
            NodeData::Project(ProjectProps {
                ecosystem: "rust".to_owned(),
                ..Default::default()
            }),
        ));

        let (sqlite_pkg, _) = g.add_node_or_get(GraphNode::new(
            "pkg:rust:sqlite3",
            "sqlite3",
            NodeData::Package(PackageProps {
                ecosystem: "rust".to_owned(),
                ..Default::default()
            }),
        ));
        // storage uses sqlite3 driver at runtime and owns concrete `sqlite` DB.
        g.add_edge(
            storage,
            sqlite_pkg,
            RelationshipKind::DependsOn,
            EdgeData::Dependency(DependencyEdgeProps {
                scope: Some("runtime".to_owned()),
                ..Default::default()
            }),
        );
        let (sqlite_db, _) = g.add_node_or_get(GraphNode::new(
            ids::database_id("sqlite"),
            "sqlite",
            NodeData::Database(DatabaseProps {
                engine: Some(DatabaseEngineKind::Sqlite),
                ..Default::default()
            }),
        ));
        g.set_owner(sqlite_db, None, Some(storage), 0);
        g.add_edge(
            storage,
            sqlite_db,
            RelationshipKind::UsesDb,
            EdgeData::UsesDb(UsesDbEdgeProps::default()),
        );

        // http-server depends on storage and runs prod SQL against storage's DB.
        g.add_edge(http, storage, RelationshipKind::DependsOn, EdgeData::None);
        let (http_file, _) = g.add_node_or_get(
            GraphNode::new(
                "file:http/src/routes.rs",
                "routes.rs",
                NodeData::File(FileProps::default()),
            )
            .with_file_path("http/src/routes.rs"),
        );
        g.set_owner(http_file, None, Some(http), 0);
        let (http_q, _) = g.add_node_or_get(
            GraphNode::new(
                "query:http:nodes",
                "SELECT Query",
                NodeData::Query(QueryProps {
                    operation: "SELECT".to_owned(),
                    sql_hash: "http_nodes".to_owned(),
                    ..Default::default()
                }),
            )
            .with_file_path("http/src/routes.rs"),
        );
        g.set_owner(http_q, Some(http_file), Some(http), 0);

        // compiler only has sqlite3 driver in [dev-dependencies] — must not get SQLite.cypher-sql.
        g.add_edge(
            compiler,
            sqlite_pkg,
            RelationshipKind::DependsOn,
            EdgeData::Dependency(DependencyEdgeProps {
                scope: Some("dev".to_owned()),
                ..Default::default()
            }),
        );

        // uast only has SQL in a test file (`is_test = true`).
        let (uast_test_file, _) = g.add_node_or_get(
            GraphNode::new(
                "file:uast/src/tests.rs",
                "tests.rs",
                NodeData::File(FileProps {
                    is_test: true,
                    ..Default::default()
                }),
            )
            .with_file_path("uast/src/tests.rs"),
        );
        g.set_owner(uast_test_file, None, Some(uast), 0);
        let (uast_q, _) = g.add_node_or_get(
            GraphNode::new(
                "query:uast:test",
                "SELECT Query",
                NodeData::Query(QueryProps {
                    operation: "SELECT".to_owned(),
                    sql_hash: "uast_test".to_owned(),
                    ..Default::default()
                }),
            )
            .with_file_path("uast/src/tests.rs"),
        );
        g.set_owner(uast_q, Some(uast_test_file), Some(uast), 0);

        // parser has a non-test file with an inline #[test] function executing SQL.
        let (parser_file, _) = g.add_node_or_get(
            GraphNode::new(
                "file:parser/src/sql.rs",
                "sql.rs",
                NodeData::File(FileProps::default()),
            )
            .with_file_path("parser/src/sql.rs"),
        );
        g.set_owner(parser_file, None, Some(parser), 0);
        let (parser_test_fn, _) = g.add_node_or_get(
            GraphNode::new(
                "fn:parser:test_sql",
                "test_sql",
                NodeData::Function(FunctionProps {
                    is_test: true,
                    ..Default::default()
                }),
            )
            .with_file_path("parser/src/sql.rs"),
        );
        g.set_owner(parser_test_fn, Some(parser_file), Some(parser), 0);
        let (parser_q, _) = g.add_node_or_get(
            GraphNode::new(
                "query:parser:test",
                "CREATE Query",
                NodeData::Query(QueryProps {
                    operation: "CREATE".to_owned(),
                    sql_hash: "parser_test".to_owned(),
                    ..Default::default()
                }),
            )
            .with_file_path("parser/src/sql.rs"),
        );
        g.set_owner(parser_q, Some(parser_file), Some(parser), 0);
        g.add_edge(parser_test_fn, parser_q, RelationshipKind::QueriesDb, EdgeData::None);

        let parsers = ParserRegistry::new();
        let semantics = SemanticsRegistry::with_all_platforms();
        let opts = crate::IndexOptions::new(".", ".ce/graph.db");
        let mut ctx = PassContext {
            graph: &mut g,
            scratch: &mut scratch,
            parsers: &parsers,
            semantics: &semantics,
            options: &opts,
        };
        DatabasesPass.run(&mut ctx);

        let db_names: Vec<String> = g
            .collect_kind(NodeKind::Database)
            .into_iter()
            .map(|id| g.node(id).name.clone())
            .collect();
        assert_eq!(
            db_names,
            vec!["sqlite".to_owned()],
            "dev deps, test SQL, and crates sharing storage DB must not spawn duplicate databases"
        );
        assert!(
            g.out_edges(http)
                .any(|e| e.kind == RelationshipKind::UsesDb && e.to == sqlite_db),
            "http-server must bind to storage's concrete sqlite DB"
        );
        for non_db_proj in [compiler, uast, parser] {
            assert!(
                !g.out_edges(non_db_proj)
                    .any(|e| e.kind == RelationshipKind::UsesDb),
                "{} must not have USES_DB edges",
                g.node(non_db_proj).name
            );
        }
    }

    #[test]
    fn explicit_orm_config_postgres_suppresses_unused_mysql_manifest_package() {
        use ce_ontology::{DependencyEdgeProps, PackageProps, QueryProps};

        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();
        let (svc, _) = g.add_node_or_get(GraphNode::new(
            "proj:splits",
            "internal-service-splits",
            NodeData::Project(ProjectProps {
                role: "Service".to_owned(),
                ..Default::default()
            }),
        ));
        // Manifest lists `mysql` BEFORE `pg` alphabetically (template bloat), neither imported directly.
        let (mysql_pkg, _) = g.add_node_or_get(GraphNode::new(
            "pkg:mysql",
            "mysql",
            NodeData::Package(PackageProps::default()),
        ));
        let (pg_pkg, _) = g.add_node_or_get(GraphNode::new(
            "pkg:pg",
            "pg",
            NodeData::Package(PackageProps::default()),
        ));
        for pkg in [mysql_pkg, pg_pkg] {
            g.add_edge(
                svc,
                pkg,
                RelationshipKind::DependsOn,
                EdgeData::Dependency(DependencyEdgeProps {
                    scope: Some("runtime".to_owned()),
                    ..Default::default()
                }),
            );
        }

        // `db.config.ts` declares explicit PostgreSQL via ORM config (`dialect: 'postgres'`).
        let (cfg_file, _) = g.add_node_or_get(
            GraphNode::new(
                "file:splits/src/configs/db.config.ts",
                "db.config.ts",
                NodeData::File(FileProps::default()),
            )
            .with_file_path("splits/src/configs/db.config.ts"),
        );
        g.set_owner(cfg_file, None, Some(svc), 0);
        let (pg_db, _) = g.add_node_or_get(GraphNode::new(
            ids::database_id("PostgreSQL"),
            "PostgreSQL",
            NodeData::Database(DatabaseProps {
                engine: Some(DatabaseEngineKind::PostgreSql),
                ..Default::default()
            }),
        ));
        g.add_edge(
            cfg_file,
            pg_db,
            RelationshipKind::UsesDb,
            EdgeData::UsesDb(UsesDbEdgeProps {
                via: Some("orm-config".to_owned()),
                provider: Some("PostgreSQL".to_owned()),
                ..Default::default()
            }),
        );

        // Generic Sequelize ORM database placeholder linked from a repository query.
        let (repo_file, _) = g.add_node_or_get(
            GraphNode::new(
                "file:splits/src/split.repository.ts",
                "split.repository.ts",
                NodeData::File(FileProps::default()),
            )
            .with_file_path("splits/src/split.repository.ts"),
        );
        g.set_owner(repo_file, None, Some(svc), 0);
        let (q_idx, _) = g.add_node_or_get(GraphNode::new(
            "query:splits:unnest",
            "SELECT Query",
            NodeData::Query(QueryProps {
                operation: "SELECT".to_owned(),
                sql_hash: "splits_unnest".to_owned(),
                ..Default::default()
            }),
        ));
        g.set_owner(q_idx, Some(repo_file), Some(svc), 0);
        let (seq_db, _) = g.add_node_or_get(GraphNode::new(
            ids::database_id("Sequelize"),
            "Sequelize",
            NodeData::Database(DatabaseProps::default()),
        ));
        g.add_edge(q_idx, seq_db, RelationshipKind::UsesDb, EdgeData::None);

        let parsers = ParserRegistry::new();
        let semantics = SemanticsRegistry::with_all_platforms();
        let opts = crate::IndexOptions::new(".", ".ce/graph.db");
        let mut ctx = PassContext {
            graph: &mut g,
            scratch: &mut scratch,
            parsers: &parsers,
            semantics: &semantics,
            options: &opts,
        };
        DatabasesPass.run(&mut ctx);

        let dbs: Vec<String> = g
            .collect_kind(NodeKind::Database)
            .into_iter()
            .map(|id| g.node(id).name.clone())
            .collect();
        assert!(
            !dbs.iter().any(|n| n.to_ascii_lowercase().contains("mysql")),
            "unused mysql package must NOT produce any MySQL database when ORM config declares PostgreSQL; got {dbs:?}"
        );
        assert!(
            dbs.iter().any(|n| n.to_ascii_lowercase().contains("postgres")),
            "expected PostgreSQL database to remain; got {dbs:?}"
        );
    }
}
