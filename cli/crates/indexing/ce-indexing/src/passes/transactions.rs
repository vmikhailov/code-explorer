//! Stage 5.6b: Transaction boundary detection (`Transaction` + `ExecutesInTx`).

use ce_ontology::{EdgeData, GraphNode, NodeData, NodeKind, RelationshipKind, TransactionProps};

use crate::ids;
use crate::passes::{GraphPass, PassContext, PassStats};

pub struct TransactionsPass;

impl GraphPass for TransactionsPass {
    fn name(&self) -> &'static str {
        "5.6b_transactions"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let mut stats = PassStats::default();

        let sem_struct = ctx.graph.get_by_id(ids::SEMANTIC_STRUCT_ID);
        // 1. Annotation-declared transactional functions (`[Transactional]`, `@Transactional`).
        let fns = ctx.graph.collect_kind(NodeKind::Function);
        for fn_idx in fns {
            let match_info = match ctx.graph.data(fn_idx) {
                NodeData::Function(fp) => {
                    let profile = ctx
                        .semantics
                        .profile_for_language(fp.language.as_deref().unwrap_or(""));
                    let has_tx = fp.attributes.iter().any(|a| {
                        let short = a.rsplit(['.', ':']).next().unwrap_or(a).trim();
                        profile
                            .transaction_annotations
                            .iter()
                            .any(|t| t.eq_ignore_ascii_case(short))
                    });
                    has_tx.then(|| {
                        (
                            ctx.graph.node(fn_idx).id.clone(),
                            ctx.graph.node(fn_idx).file_path.clone(),
                            fp.start_line,
                        )
                    })
                }
                _ => None,
            };
            if let Some((fn_id, file_path, line)) = match_info {
                let src_file = ctx.graph.owner_file(fn_idx);
                let src_proj = ctx.graph.owner_project(fn_idx);
                let mut tx_node = GraphNode::new(
                    ids::transaction_id(&fn_id, line),
                    format!("tx@{line}"),
                    NodeData::Transaction(TransactionProps {
                        scope: Some("annotation".to_owned()),
                        isolation: None,
                        line,
                    }),
                );
                tx_node.file_path = file_path;
                let (tx_idx, inserted) = ctx.graph.add_node_or_get(tx_node);
                if inserted {
                    ctx.graph.set_owner(tx_idx, src_file, src_proj, 0);
                    stats.nodes_added += 1;
                }
                if let Some(ss) = sem_struct
                    && ctx
                        .graph
                        .add_edge(ss, tx_idx, RelationshipKind::Contains, EdgeData::None)
                        .is_some()
                {
                    stats.edges_added += 1;
                }
                if let Some(fidx) = src_file
                    && ctx
                        .graph
                        .add_edge(tx_idx, fidx, RelationshipKind::DeclaredIn, EdgeData::None)
                        .is_some()
                {
                    stats.edges_added += 1;
                }
                if ctx
                    .graph
                    .add_edge(fn_idx, tx_idx, RelationshipKind::ExecutesInTx, EdgeData::None)
                    .is_some()
                {
                    stats.edges_added += 1;
                }
                if ctx
                    .graph
                    .add_edge(tx_idx, fn_idx, RelationshipKind::Wraps, EdgeData::None)
                    .is_some()
                {
                    stats.edges_added += 1;
                }
            }
        }

        // 2. Programmatic transaction calls (`BeginTransaction`, `BeginTransactionAsync`, ...).
        let tx_calls: Vec<(crate::graph::NodeIdx, u32)> = ctx
            .scratch
            .unresolved_refs
            .iter()
            .filter(|r| {
                if r.kind != RelationshipKind::Calls {
                    return false;
                }
                let lang = match ctx.graph.data(r.source) {
                    NodeData::Function(fp) => fp.language.as_deref().unwrap_or(""),
                    NodeData::Type(tp) => tp.language.as_deref().unwrap_or(""),
                    _ => "",
                };
                let profile = ctx.semantics.profile_for_language(lang);
                profile
                    .transaction_methods
                    .iter()
                    .any(|m| m.eq_ignore_ascii_case(&r.target_name))
            })
            .map(|r| (r.source, r.line.unwrap_or(1)))
            .collect();

        for (src, line) in tx_calls {
            if !ctx.graph.is_alive(src) || ctx.graph.node(src).kind() != NodeKind::Function {
                continue;
            }
            let src_file = ctx.graph.owner_file(src);
            let src_proj = ctx.graph.owner_project(src);
            let src_id = ctx.graph.node(src).id.clone();
            let file_path = ctx.graph.node(src).file_path.clone();
            let mut tx_node = GraphNode::new(
                ids::transaction_id(&src_id, line),
                format!("tx@{line}"),
                NodeData::Transaction(TransactionProps {
                    scope: Some("explicit".to_owned()),
                    isolation: None,
                    line,
                }),
            );
            tx_node.file_path = file_path;
            let (tx_idx, inserted) = ctx.graph.add_node_or_get(tx_node);
            if inserted {
                ctx.graph.set_owner(tx_idx, src_file, src_proj, 0);
                stats.nodes_added += 1;
            }
            if let Some(ss) = sem_struct
                && ctx
                    .graph
                    .add_edge(ss, tx_idx, RelationshipKind::Contains, EdgeData::None)
                    .is_some()
            {
                stats.edges_added += 1;
            }
            if let Some(fidx) = src_file
                && ctx
                    .graph
                    .add_edge(tx_idx, fidx, RelationshipKind::DeclaredIn, EdgeData::None)
                    .is_some()
            {
                stats.edges_added += 1;
            }
            if ctx
                .graph
                .add_edge(src, tx_idx, RelationshipKind::ExecutesInTx, EdgeData::None)
                .is_some()
            {
                stats.edges_added += 1;
            }
            if ctx
                .graph
                .add_edge(tx_idx, src, RelationshipKind::Wraps, EdgeData::None)
                .is_some()
            {
                stats.edges_added += 1;
            }
        }

        stats
    }
}
