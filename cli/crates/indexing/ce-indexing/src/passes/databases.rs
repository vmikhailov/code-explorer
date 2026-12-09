//! Stage 5.6f: `Query` deduplication, `DbSchema` materialization, and `Project -> Database` links.

use ce_ontology::{DbSchemaProps, EdgeData, GraphNode, NodeData, NodeKind, RelationshipKind};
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

        // 2. Materialize `DbSchema` nodes for schema-qualified `Table`s.
        let tables = ctx.graph.collect_kind(NodeKind::Table);
        for tidx in tables {
            let schema_opt = match ctx.graph.data(tidx) {
                NodeData::Table(tp) => tp.schema.clone().filter(|s| !s.is_empty()),
                _ => None,
            };
            if let Some(schema_name) = schema_opt {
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
        }

        // 2b. Materialize `Database` nodes for non-test `DbContext` subclasses when their project
        // has no config/explicit `Database` linked yet.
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
                if !ctx.graph.is_alive(tidx) || h.base_types.is_empty() {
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
                let is_db_ctx = h.base_types.iter().any(|b| {
                    let short = b
                        .split('<')
                        .next()
                        .unwrap_or(b)
                        .rsplit(['.', ':'])
                        .next()
                        .unwrap_or(b)
                        .trim();
                    prof.db_context_bases.iter().any(|k| k.eq_ignore_ascii_case(short))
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
            if ctx
                .graph
                .add_edge(tidx, db_idx, RelationshipKind::UsesDb, EdgeData::None)
                .is_some()
            {
                stats.edges_added += 1;
            }
        }

        // 3. Consolidate generic ORM database placeholders (e.g. `TypeORM`, `Sequelize`) into
        //    per-project concrete `{Engine}.{project}` `Database` nodes (matching ce1 DatabaseConsolidation).
        let mut proj_inferred_engines: FxHashMap<NodeIdx, Vec<ce_ontology::DatabaseEngineKind>> =
            FxHashMap::default();
        for pidx in ctx.graph.collect_kind(NodeKind::Project) {
            let mut engines: Vec<ce_ontology::DatabaseEngineKind> = Vec::new();
            for e in ctx.graph.out_edges(pidx) {
                if e.kind == RelationshipKind::DependsOn
                    && ctx.graph.node(e.to).kind() == NodeKind::Package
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

        let initial_dbs = ctx.graph.collect_kind(NodeKind::Database);
        for db_idx in initial_dbs {
            let db_name_now = ctx.graph.node(db_idx).name.clone();
            if !ce_semantics::typed_bridge::is_generic_orm_database_name(&db_name_now) {
                continue;
            }
            let in_edges: Vec<(NodeIdx, RelationshipKind, Option<NodeIdx>)> = ctx
                .graph
                .in_edges(db_idx)
                .map(|e| (e.from, e.kind, ctx.graph.owner_project(e.from)))
                .collect();
            let mut consolidated_any = false;
            for (from_idx, rkind, owner_proj) in in_edges {
                let Some(pidx) = owner_proj else {
                    continue;
                };
                let Some(engines) = proj_inferred_engines.get(&pidx) else {
                    continue;
                };
                // Pick the primary relational/document engine for ORM calls.
                let eng = engines
                    .iter()
                    .copied()
                    .find(|e| {
                        matches!(
                            e,
                            ce_ontology::DatabaseEngineKind::PostgreSql
                                | ce_ontology::DatabaseEngineKind::MySql
                                | ce_ontology::DatabaseEngineKind::SqlServer
                                | ce_ontology::DatabaseEngineKind::Sqlite
                                | ce_ontology::DatabaseEngineKind::MongoDb
                        )
                    })
                    .unwrap_or(engines[0]);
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
                if ctx
                    .graph
                    .add_edge(pidx, scoped_idx, RelationshipKind::UsesDb, EdgeData::None)
                    .is_some()
                {
                    stats.edges_added += 1;
                }
                consolidated_any = true;
            }
            if consolidated_any && ctx.graph.tombstone_node(db_idx) {
                stats.nodes_pruned += 1;
            }
        }

        // Also materialize per-project `{Engine}.{project}` databases for projects that depend on
        // concrete DB drivers and own tables/queries but had no explicit `Database` node yet.
        let mut projects_with_concrete_db: FxHashSet<NodeIdx> = FxHashSet::default();
        for db_idx in ctx.graph.collect_kind(NodeKind::Database) {
            if let Some(p) = ctx.graph.owner_project(db_idx) {
                projects_with_concrete_db.insert(p);
            }
            for e in ctx.graph.in_edges(db_idx) {
                if let Some(p) = ctx.graph.owner_project(e.from) {
                    projects_with_concrete_db.insert(p);
                }
                if ctx.graph.node(e.from).kind() == NodeKind::Project {
                    projects_with_concrete_db.insert(e.from);
                }
            }
        }
        for (pidx, engines) in &proj_inferred_engines {
            let proj_name = ctx.graph.node(*pidx).name.clone();
            for &eng in engines {
                if projects_with_concrete_db.contains(pidx)
                    && !matches!(
                        eng,
                        ce_ontology::DatabaseEngineKind::BigQuery
                            | ce_ontology::DatabaseEngineKind::ClickHouse
                    )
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
                    .add_edge(*pidx, scoped_idx, RelationshipKind::UsesDb, EdgeData::None)
                    .is_some()
                {
                    stats.edges_added += 1;
                }
            }
        }

        // 3b. Link owning projects to any `Database` configured or queried by their files.
        let dbs = ctx.graph.collect_kind(NodeKind::Database);
        let mut db_by_name: FxHashMap<String, NodeIdx> = FxHashMap::default();
        let mut proj_dbs: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
        for &db_idx in &dbs {
            db_by_name.insert(ctx.graph.node(db_idx).name.to_ascii_lowercase(), db_idx);
            let mut projects: Vec<NodeIdx> = Vec::new();
            if let Some(p) = ctx.graph.owner_project(db_idx) {
                projects.push(p);
            }
            for e in ctx.graph.in_edges(db_idx) {
                if let Some(p) = ctx.graph.owner_project(e.from) {
                    projects.push(p);
                }
            }
            for p in projects {
                proj_dbs.entry(p).or_default().push(db_idx);
                if ctx
                    .graph
                    .add_edge(p, db_idx, RelationshipKind::UsesDb, EdgeData::None)
                    .is_some()
                {
                    stats.edges_added += 1;
                }
            }
        }

        // 4. Table ownership (`Project -[:OWNS]-> Table`) & database consolidation (`Database -[:CONTAINS]-> Table`).
        let tables_for_own = ctx.graph.collect_kind(NodeKind::Table);
        for tidx in tables_for_own {
            let db_name_hint = match ctx.graph.data(tidx) {
                NodeData::Table(tp) => tp.database_name.clone(),
                _ => None,
            };
            let mut owner_projects: FxHashSet<NodeIdx> = FxHashSet::default();
            if let Some(p) = ctx.graph.owner_project(tidx) {
                owner_projects.insert(p);
            }
            for e in ctx.graph.in_edges(tidx) {
                if matches!(
                    e.kind,
                    RelationshipKind::PersistedIn | RelationshipKind::WritesTo
                ) && let Some(p) = ctx.graph.owner_project(e.from)
                {
                    owner_projects.insert(p);
                }
            }
            for &pidx in &owner_projects {
                if ctx
                    .graph
                    .add_edge(pidx, tidx, RelationshipKind::Owns, EdgeData::None)
                    .is_some()
                {
                    stats.edges_added += 1;
                }
            }

            // Link Table into its matching Database (`Database -[:CONTAINS]-> Table`).
            let matched_db = db_name_hint
                .as_deref()
                .and_then(|n| db_by_name.get(&n.to_ascii_lowercase()).copied())
                .or_else(|| {
                    owner_projects.iter().find_map(|p| {
                        let list = proj_dbs.get(p)?;
                        (list.len() == 1).then(|| list[0])
                    })
                })
                .or_else(|| (dbs.len() == 1).then(|| dbs[0]));
            if let Some(db_idx) = matched_db
                && ctx
                    .graph
                    .add_edge(db_idx, tidx, RelationshipKind::Contains, EdgeData::None)
                    .is_some()
            {
                stats.edges_added += 1;
            }
        }

        stats
    }
}
