//! Stage 5.6c: Cache read / write / invalidation lineage (`Cache` + `ReadsCache`/`WritesCache`/`InvalidatesCache`).

use ce_ontology::{CacheEngineKind, CacheProps, EdgeData, GraphNode, NodeData, NodeKind, RelationshipKind};
use rustc_hash::FxHashSet;

use crate::graph::NodeIdx;
use crate::ids;
use crate::passes::{GraphPass, PassContext, PassStats};

pub struct CachesPass;

fn is_cache_dependency_package(pkg_name: &str) -> bool {
    let low = pkg_name.trim().to_ascii_lowercase();
    let leaf = low.rsplit('/').next().unwrap_or(&low);
    const EXACT_OR_SUBSTR: &[&str] = &[
        "redis",
        "ioredis",
        "memcached",
        "pymemcache",
        "caffeine",
        "ehcache",
        "hazelcast",
        "moka",
        "bigcache",
        "ristretto",
        "valkey",
        "dragonfly",
        "cachetools",
        "flask-caching",
        "django-redis",
        "cache-manager",
        "keyv",
        "lazycache",
        "microsoft.extensions.caching",
        "spring-boot-starter-cache",
        "stackexchange.redis",
    ];
    EXACT_OR_SUBSTR
        .iter()
        .any(|pat| low == *pat || leaf == *pat || low.contains(pat))
}

#[inline]
fn is_explicit_memory_cache_receiver(receiver: &str) -> bool {
    ce_semantics::lexicon::is_explicit_memory_cache_receiver(receiver)
}

fn is_test_cache_source(ctx: &PassContext<'_>, src: NodeIdx) -> bool {
    if matches!(ctx.graph.data(src), NodeData::Function(fp) if fp.is_test) {
        return true;
    }
    if let Some(fidx) = ctx.graph.owner_file(src)
        && matches!(ctx.graph.data(fidx), NodeData::File(fp) if fp.is_test)
    {
        return true;
    }
    if let Some(pidx) = ctx.graph.owner_project(src)
        && matches!(ctx.graph.data(pidx), NodeData::Project(pp) if pp.is_test)
    {
        return true;
    }
    false
}

impl GraphPass for CachesPass {
    fn name(&self) -> &'static str {
        "5.6c_caches"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let mut stats = PassStats::default();

        let mut projs_with_cache_pkg: FxHashSet<NodeIdx> = FxHashSet::default();
        for pidx in ctx.graph.nodes_of_kind(NodeKind::Project) {
            if matches!(ctx.graph.data(pidx), NodeData::Project(pp) if pp.is_test) {
                continue;
            }
            for e in ctx.graph.out_edges(pidx) {
                if e.kind == RelationshipKind::DependsOn
                    && ctx.graph.node(e.to).kind() == NodeKind::Package
                    && is_cache_dependency_package(&ctx.graph.node(e.to).name)
                {
                    projs_with_cache_pkg.insert(pidx);
                    break;
                }
            }
        }

        let hits: Vec<(NodeIdx, String, CacheEngineKind, RelationshipKind)> = ctx
            .scratch
            .unresolved_refs
            .iter()
            .filter(|r| r.kind == RelationshipKind::Calls)
            .filter_map(|r| {
                if is_test_cache_source(ctx, r.source) {
                    return None;
                }
                let lang = match ctx.graph.data(r.source) {
                    NodeData::Function(fp) => fp.language.as_deref().unwrap_or(""),
                    NodeData::Type(tp) => tp.language.as_deref().unwrap_or(""),
                    _ => "",
                };
                let profile = ctx.semantics.profile_for_language(lang);
                let rel = profile.classify_cache_method(&r.target_name)?;
                let recv = r.receiver.as_deref().unwrap_or("");
                let engine = profile.classify_cache_engine_from_receiver(recv)?;
                // Generic in-memory variables (`cache`, `_cache`, `stmtCache`, `tokenCache`) are
                // plain HashMaps/fields unless backed by an explicit cache framework receiver AND
                // a declared cache dependency on the owning project.
                if engine == CacheEngineKind::Memory {
                    let has_pkg = ctx
                        .graph
                        .owner_project(r.source)
                        .is_some_and(|p| projs_with_cache_pkg.contains(&p));
                    if !has_pkg || !is_explicit_memory_cache_receiver(recv) {
                        return None;
                    }
                }
                let cache_name = recv.rsplit(['.', ':']).next().unwrap_or(recv).trim().to_owned();
                if cache_name.is_empty() {
                    return None;
                }
                Some((r.source, cache_name, engine, rel))
            })
            .collect();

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
