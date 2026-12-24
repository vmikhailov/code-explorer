//! Stage 5.6c: Cache read / write / invalidation lineage (`Cache` + `ReadsCache`/`WritesCache`/`InvalidatesCache`).

use ce_ontology::{CacheEngineKind, CacheProps, EdgeData, GraphNode, NodeData, NodeKind, RelationshipKind};
use rustc_hash::FxHashSet;

use crate::graph::NodeIdx;
use crate::ids;
use crate::passes::{GraphPass, PassContext, PassStats};

pub struct CachesPass;

#[inline]
fn is_cache_dependency_package(pkg_name: &str) -> bool {
    ce_semantics::lexicon::is_cache_dependency_package(pkg_name)
}

#[inline]
fn is_explicit_memory_cache_receiver(receiver: &str) -> bool {
    ce_semantics::lexicon::is_explicit_memory_cache_receiver(receiver)
}

fn extract_first_quoted_cache_name(arg_part: &str) -> Option<String> {
    for quote in ['"', '\''] {
        if let Some(start) = arg_part.find(quote) {
            let rest = &arg_part[start + 1..];
            if let Some(end) = rest.find(quote) {
                let name = rest[..end].trim();
                if !name.is_empty() && name.len() <= 80 {
                    return Some(name.to_owned());
                }
            }
        }
    }
    None
}

fn is_test_or_example_path(path: &str) -> bool {
    ce_semantics::is_generic_test_dir(path) || ce_semantics::is_docs_or_example_dir(path)
}

fn is_non_runtime_project(graph: &crate::graph::WorkGraph, pidx: NodeIdx) -> bool {
    let pnode = graph.node(pidx);
    let ppath = pnode.path.as_deref().unwrap_or("");
    let pname_low = pnode.name.to_ascii_lowercase();
    if ce_semantics::lexicon::is_docs_script_or_config_project(ppath, &pname_low) {
        return true;
    }
    matches!(
        graph.data(pidx),
        NodeData::Project(pp)
            if pp.is_test
                || matches!(
                    ce_ontology::domain_enums::ProjectRole::from_label(&pp.role),
                    Some(
                        ce_ontology::domain_enums::ProjectRole::Docs
                            | ce_ontology::domain_enums::ProjectRole::Infra
                            | ce_ontology::domain_enums::ProjectRole::Script
                            | ce_ontology::domain_enums::ProjectRole::TestSuite
                    )
                )
    )
}

fn is_test_cache_source(ctx: &PassContext<'_>, src: NodeIdx) -> bool {
    if matches!(ctx.graph.data(src), NodeData::Function(fp) if fp.is_test) {
        return true;
    }
    if let Some(fp) = ctx.graph.node(src).file_path.as_deref()
        && is_test_or_example_path(fp)
    {
        return true;
    }
    if let Some(fidx) = ctx.graph.owner_file(src) {
        if matches!(ctx.graph.data(fidx), NodeData::File(fp) if fp.is_test) {
            return true;
        }
        if let Some(fp) = ctx.graph.node(fidx).path.as_deref()
            && is_test_or_example_path(fp)
        {
            return true;
        }
    }
    if let Some(pidx) = ctx.graph.owner_project(src)
        && is_non_runtime_project(ctx.graph, pidx)
    {
        return true;
    }
    false
}

fn prune_non_prod_caches(ctx: &mut PassContext<'_>, stats: &mut PassStats) {
    let caches = ctx.graph.collect_kind(NodeKind::Cache);
    for cidx in caches {
        let mut has_prod_ref = false;
        let mut has_any_ref = false;
        for e in ctx.graph.in_edges(cidx) {
            if matches!(
                e.kind,
                RelationshipKind::ReadsCache
                    | RelationshipKind::WritesCache
                    | RelationshipKind::InvalidatesCache
                    | RelationshipKind::Contains
            ) {
                let fk = ctx.graph.node(e.from).kind();
                if matches!(fk, NodeKind::SemanticStructure | NodeKind::Workspace) {
                    continue;
                }
                has_any_ref = true;
                if !is_test_cache_source(ctx, e.from) {
                    has_prod_ref = true;
                    break;
                }
            }
        }
        if has_any_ref && !has_prod_ref {
            if ctx.graph.tombstone_node(cidx) {
                stats.nodes_pruned += 1;
            }
            continue;
        }
        if !has_any_ref && is_test_cache_source(ctx, cidx) && ctx.graph.tombstone_node(cidx) {
            stats.nodes_pruned += 1;
        }
    }
}

fn build_file_symbol_type_index(
    ctx: &PassContext<'_>,
) -> rustc_hash::FxHashMap<(NodeIdx, String), String> {
    let mut map: rustc_hash::FxHashMap<(NodeIdx, String), String> =
        rustc_hash::FxHashMap::default();
    for midx in ctx.graph.nodes_of_kind(NodeKind::Member) {
        if let NodeData::Member(mp) = ctx.graph.data(midx)
            && let Some(dt) = mp
                .data_type
                .as_deref()
                .filter(|s| !s.is_empty())
                .or_else(|| mp.initializer_preview.as_deref().filter(|s| !s.is_empty()))
            && let Some(fidx) = ctx.graph.owner_file(midx)
        {
            let key = ctx.graph.node(midx).name.to_ascii_lowercase();
            if !key.is_empty() {
                map.entry((fidx, key)).or_insert_with(|| dt.to_owned());
            }
        }
    }
    for pidx in ctx.graph.nodes_of_kind(NodeKind::Parameter) {
        if let NodeData::Parameter(pp) = ctx.graph.data(pidx)
            && let Some(dt) = pp.data_type.as_deref()
            && !dt.is_empty()
            && let Some(fidx) = ctx.graph.owner_file(pidx)
        {
            let key = ctx.graph.node(pidx).name.to_ascii_lowercase();
            if !key.is_empty() {
                map.entry((fidx, key)).or_insert_with(|| dt.to_owned());
            }
        }
    }
    map
}

impl GraphPass for CachesPass {
    fn name(&self) -> &'static str {
        "5.6c_caches"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let mut stats = PassStats::default();
        prune_non_prod_caches(ctx, &mut stats);

        let mut projs_with_cache_pkg: FxHashSet<NodeIdx> = FxHashSet::default();
        let mut projs_producing_cache_pkg: FxHashSet<NodeIdx> = FxHashSet::default();
        let mut projs_with_runtime_dep: FxHashSet<NodeIdx> = FxHashSet::default();
        for pidx in ctx.graph.nodes_of_kind(NodeKind::Project) {
            if is_non_runtime_project(ctx.graph, pidx) {
                continue;
            }
            let is_runtime_caller = matches!(
                ctx.graph.data(pidx),
                NodeData::Project(pp)
                    if ce_ontology::domain_enums::ProjectRole::from_label(&pp.role)
                        .is_some_and(|r| r.is_runtime_workload())
            );
            let mut has_ext_cache_dep = false;
            let mut produces_cache_pkg = false;
            for e in ctx.graph.out_edges(pidx) {
                if is_runtime_caller
                    && e.kind == RelationshipKind::DependsOn
                    && ctx.graph.node(e.to).kind() == NodeKind::Project
                {
                    projs_with_runtime_dep.insert(e.to);
                }
                if ctx.graph.node(e.to).kind() == NodeKind::Package
                    && is_cache_dependency_package(&ctx.graph.node(e.to).name)
                {
                    if e.kind == RelationshipKind::DependsOn {
                        has_ext_cache_dep = true;
                    } else if e.kind == RelationshipKind::Produces {
                        produces_cache_pkg = true;
                    }
                }
            }
            let is_lib_proj = matches!(
                ctx.graph.data(pidx),
                NodeData::Project(pp)
                    if matches!(
                        ce_ontology::domain_enums::ProjectRole::from_label(&pp.role),
                        Some(
                            ce_ontology::domain_enums::ProjectRole::Library
                                | ce_ontology::domain_enums::ProjectRole::SharedLibrary
                        )
                    )
            );
            if produces_cache_pkg && is_lib_proj {
                projs_producing_cache_pkg.insert(pidx);
            } else if has_ext_cache_dep {
                projs_with_cache_pkg.insert(pidx);
            } else if produces_cache_pkg {
                projs_producing_cache_pkg.insert(pidx);
            }
        }
        let mut isolated_lib_projs: FxHashSet<NodeIdx> = FxHashSet::default();
        for pidx in ctx.graph.nodes_of_kind(NodeKind::Project) {
            if matches!(
                ctx.graph.data(pidx),
                NodeData::Project(pp)
                    if matches!(
                        ce_ontology::domain_enums::ProjectRole::from_label(&pp.role),
                        Some(
                            ce_ontology::domain_enums::ProjectRole::Library
                                | ce_ontology::domain_enums::ProjectRole::SharedLibrary
                        )
                    )
            ) && !projs_with_runtime_dep.contains(&pidx)
            {
                isolated_lib_projs.insert(pidx);
            }
        }

        let symbol_types = build_file_symbol_type_index(ctx);

        let mut hits: Vec<(NodeIdx, String, CacheEngineKind, RelationshipKind)> = ctx
            .scratch
            .unresolved_refs
            .iter()
            .filter(|r| r.kind == RelationshipKind::Calls)
            .filter_map(|r| {
                if is_test_cache_source(ctx, r.source) {
                    return None;
                }
                if ctx
                    .graph
                    .owner_project(r.source)
                    .is_some_and(|p| {
                        projs_producing_cache_pkg.contains(&p) || isolated_lib_projs.contains(&p)
                    })
                {
                    return None;
                }
                let lang = match ctx.graph.data(r.source) {
                    NodeData::Function(fp) => fp.language.as_deref().unwrap_or(""),
                    NodeData::Type(tp) => tp.language.as_deref().unwrap_or(""),
                    _ => "",
                };
                let profile = ctx.semantics.profile_for_language(lang);
                let ce_profile = ctx.semantics.ce_profile_for_language(lang);
                let rel = profile.classify_cache_method(&r.target_name)?;
                let recv = r.receiver.as_deref().unwrap_or("");
                let recv_leaf = recv.rsplit(['.', ':']).next().unwrap_or(recv).trim();
                let type_engine = ctx
                    .graph
                    .owner_file(r.source)
                    .and_then(|fidx| symbol_types.get(&(fidx, recv_leaf.to_ascii_lowercase())))
                    .and_then(|dt| ce_profile.classify_cache_engine_from_type(dt));
                let (engine, matched_by_declared_type) = match type_engine {
                    Some(eng) => (eng, true),
                    None => (profile.classify_cache_engine_from_receiver(recv)?, false),
                };
                // Generic in-memory variables (`cache`, `_cache`, `stmtCache`, `tokenCache`) are
                // plain HashMaps/fields unless backed by a declared cache type or an explicit
                // cache framework receiver AND a declared cache dependency on the owning project.
                if engine == CacheEngineKind::Memory {
                    let has_pkg = ctx
                        .graph
                        .owner_project(r.source)
                        .is_some_and(|p| projs_with_cache_pkg.contains(&p));
                    if !has_pkg
                        || (!matched_by_declared_type && !is_explicit_memory_cache_receiver(recv))
                    {
                        return None;
                    }
                }
                let cache_name = match engine {
                    CacheEngineKind::Redis => "Redis",
                    CacheEngineKind::Memcached => "Memcached",
                    CacheEngineKind::Hybrid => "HybridCache",
                    CacheEngineKind::Distributed => "DistributedCache",
                    CacheEngineKind::Memory => "MemoryCache",
                    CacheEngineKind::HttpOutput => "HttpOutputCache",
                }
                .to_owned();
                Some((r.source, cache_name, engine, rel))
            })
            .collect();

        // Declarative cache annotations (`@Cacheable("vets")`, `@CachePut`, `@CacheEvict`,
        // `@lru_cache`, `[ResponseCache]`, `[OutputCache]`) from per-language `cache_attr_rules`.
        for fidx in ctx.graph.nodes_of_kind(NodeKind::Function) {
            if is_test_cache_source(ctx, fidx)
                || ctx
                    .graph
                    .owner_project(fidx)
                    .is_some_and(|p| {
                        projs_producing_cache_pkg.contains(&p) || isolated_lib_projs.contains(&p)
                    })
            {
                continue;
            }
            let (attrs, lang) = match ctx.graph.data(fidx) {
                NodeData::Function(fp) if !fp.attributes.is_empty() => {
                    (&fp.attributes, fp.language.as_deref().unwrap_or(""))
                }
                _ => continue,
            };
            let ce_profile = ctx.semantics.ce_profile_for_language(lang);
            if ce_profile.cache_attr_rules.is_empty() {
                continue;
            }
            for raw_attr in attrs {
                let clean = raw_attr
                    .trim()
                    .trim_start_matches(['@', '#', '['])
                    .trim_end_matches(']');
                let (head, arg_part) = match clean.split_once('(') {
                    Some((h, rest)) => (h.trim(), Some(rest.trim_end_matches(')'))),
                    None => (clean.trim(), None),
                };
                let short = head.rsplit(['.', ':']).next().unwrap_or(head);
                let short = short.strip_suffix("Attribute").unwrap_or(short);
                let Some(&(_, rel)) = ce_profile
                    .cache_attr_rules
                    .iter()
                    .find(|&&(ann, _)| ann.eq_ignore_ascii_case(short))
                else {
                    continue;
                };
                let extracted = arg_part.and_then(extract_first_quoted_cache_name);
                let cache_name = extracted
                    .unwrap_or_else(|| format!("{}:{}", short.to_ascii_lowercase(), ctx.graph.node(fidx).name));
                hits.push((fidx, cache_name, CacheEngineKind::Memory, rel));
            }
        }

        let sem_struct = ctx.graph.get_by_id(ids::SEMANTIC_STRUCT_ID);
        for (src, cache_name, engine, rel) in hits {
            if !ctx.graph.is_alive(src) || ctx.graph.node(src).kind() != ce_ontology::NodeKind::Function {
                continue;
            }
            let src_file = ctx.graph.owner_file(src);
            let src_proj = ctx.graph.owner_project(src);
            let mut cnode = GraphNode::new(
                ids::cache_id(&cache_name),
                cache_name,
                NodeData::Cache(CacheProps {
                    engine: Some(engine),
                    ..Default::default()
                }),
            );
            cnode.file_path = ctx.graph.node(src).file_path.clone();
            let (cidx, inserted) = ctx.graph.add_node_or_get(cnode);
            if inserted {
                ctx.graph.set_owner(cidx, src_file, src_proj, 0);
                stats.nodes_added += 1;
            }
            if let Some(ss) = sem_struct
                && ctx
                    .graph
                    .add_edge(ss, cidx, RelationshipKind::Contains, EdgeData::None)
                    .is_some()
            {
                stats.edges_added += 1;
            }
            if let Some(fidx) = src_file
                && ctx
                    .graph
                    .add_edge(cidx, fidx, RelationshipKind::DeclaredIn, EdgeData::None)
                    .is_some()
            {
                stats.edges_added += 1;
            }
            if ctx.graph.add_edge(src, cidx, rel, EdgeData::None).is_some() {
                stats.edges_added += 1;
            }
            if ctx
                .graph
                .add_edge(cidx, src, RelationshipKind::AccessedBy, EdgeData::None)
                .is_some()
            {
                stats.edges_added += 1;
            }
        }

        stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::scratch::AnalysisScratch;
    use crate::graph::WorkGraph;
    use crate::options::IndexOptions;
    use crate::semantics::SemanticsRegistry;
    use ce_ontology::{FunctionKind, FunctionProps, ProjectProps};
    use ce_parser_sdk::ParserRegistry;

    #[test]
    fn suppresses_caches_in_isolated_library_and_docs_projects() {
        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();

        for (tag, role) in [("lib", "Library"), ("docs", "Docs")] {
            let (proj, _) = g.add_node_or_get(GraphNode::new(
                format!("proj:{tag}"),
                format!("proj_{tag}"),
                NodeData::Project(ProjectProps {
                    role: role.to_owned(),
                    ..Default::default()
                }),
            ));
            let (fidx, _) = g.add_node_or_get(GraphNode::new(
                format!("fn:{tag}"),
                "lookup",
                NodeData::Function(FunctionProps {
                    kind: FunctionKind::Function,
                    attributes: vec!["Cacheable(\"items\")".to_owned()],
                    ..Default::default()
                }),
            ));
            g.set_owner(fidx, None, Some(proj), 0);
        }

        let parsers = ParserRegistry::new();
        let semantics = SemanticsRegistry::with_all_platforms();
        let opts = IndexOptions::new(".", ".ce/graph.db");
        let mut ctx = PassContext {
            graph: &mut g,
            scratch: &mut scratch,
            parsers: &parsers,
            semantics: &semantics,
            options: &opts,
        };
        CachesPass.run(&mut ctx);

        assert!(
            g.collect_kind(NodeKind::Cache).is_empty(),
            "isolated Library and Docs projects must NOT emit Cache nodes"
        );
    }
}
