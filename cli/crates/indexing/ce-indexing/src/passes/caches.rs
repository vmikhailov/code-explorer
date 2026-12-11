//! Stage 5.6c: Cache read / write / invalidation lineage (`Cache` + `ReadsCache`/`WritesCache`/`InvalidatesCache`).

use ce_ontology::{CacheProps, EdgeData, GraphNode, NodeData, RelationshipKind};

use crate::ids;
use crate::passes::{GraphPass, PassContext, PassStats};

pub struct CachesPass;

impl GraphPass for CachesPass {
    fn name(&self) -> &'static str {
        "5.6c_caches"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let mut stats = PassStats::default();

        let hits: Vec<(crate::graph::NodeIdx, String, RelationshipKind)> = ctx
            .scratch
            .unresolved_refs
            .iter()
            .filter(|r| r.kind == RelationshipKind::Calls)
            .filter_map(|r| {
                let lang = match ctx.graph.data(r.source) {
                    NodeData::Function(fp) => fp.language.as_deref().unwrap_or(""),
                    NodeData::Type(tp) => tp.language.as_deref().unwrap_or(""),
                    _ => "",
                };
                let profile = ctx.semantics.profile_for_language(lang);
                let rel = if profile
                    .cache_read_methods
                    .iter()
                    .any(|m| m.eq_ignore_ascii_case(&r.target_name))
                {
                    RelationshipKind::ReadsCache
                } else if profile
                    .cache_write_methods
                    .iter()
                    .any(|m| m.eq_ignore_ascii_case(&r.target_name))
                {
                    RelationshipKind::WritesCache
                } else if profile
                    .cache_invalidate_methods
                    .iter()
                    .any(|m| m.eq_ignore_ascii_case(&r.target_name))
                {
                    RelationshipKind::InvalidatesCache
                } else {
                    return None;
                };
                let recv = r.receiver.as_deref().unwrap_or("");
                let recv_low = recv.to_ascii_lowercase();
                if !recv_low.contains("cache") && !recv_low.contains("redis") && !recv_low.contains("memcache") {
                    return None;
                }
                let cache_name = recv.rsplit(['.', ':']).next().unwrap_or("cache").trim().to_owned();
                Some((r.source, cache_name, rel))
            })
            .collect();

        let sem_struct = ctx.graph.get_by_id(ids::SEMANTIC_STRUCT_ID);
        for (src, cache_name, rel) in hits {
            if !ctx.graph.is_alive(src) || ctx.graph.node(src).kind() != ce_ontology::NodeKind::Function {
                continue;
            }
            let src_file = ctx.graph.owner_file(src);
            let src_proj = ctx.graph.owner_project(src);
            let mut cnode = GraphNode::new(
                ids::cache_id(&cache_name),
                cache_name,
                NodeData::Cache(CacheProps::default()),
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
