//! Stage 5.6a: CQRS `Message` materialization and handler/publisher edge wiring.

use ce_ontology::{CqrsMessageRole, EdgeData, GraphNode, MessageProps, NodeData, NodeKind, RelationshipKind};

use crate::ids;
use crate::passes::{GraphPass, PassContext, PassStats};

pub struct CqrsPass;

impl GraphPass for CqrsPass {
    fn name(&self) -> &'static str {
        "5.6a_cqrs"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let mut stats = PassStats::default();

        // 1. Handlers declared via generic base types (`IRequestHandler<CreateOrderCommand, ...>`).
        let hints: Vec<(crate::graph::NodeIdx, Vec<String>)> = ctx
            .scratch
            .type_hints
            .iter()
            .map(|(&idx, h)| (idx, h.base_types.clone()))
            .collect();

        for (type_idx, bases) in hints {
            if !ctx.graph.is_alive(type_idx) {
                continue;
            }
            let lang = match ctx.graph.data(type_idx) {
                NodeData::Type(tp) => tp.language.as_deref().unwrap_or(""),
                _ => "",
            };
            let profile = ctx.semantics.profile_for_language(lang);
            for base_raw in bases {
                let Some((head, rest)) = base_raw.split_once('<') else {
                    continue;
                };
                let short_head = head.rsplit(['.', ':']).next().unwrap_or(head).trim();
                if !profile
                    .cqrs_handler_bases
                    .iter()
                    .any(|b| b.eq_ignore_ascii_case(short_head))
                {
                    continue;
                }
                let Some(inner) = rest.strip_suffix('>') else {
                    continue;
                };
                let msg_type = inner.split(',').next().unwrap_or("").trim();
                let short_msg = msg_type.rsplit(['.', ':']).next().unwrap_or(msg_type).trim();
                if short_msg.is_empty() {
                    continue;
                }
                let (role, rel) = classify_message_role(short_msg);
                let (msg_idx, inserted) = ctx.graph.add_node_or_get(GraphNode::new(
                    ids::message_id(short_msg),
                    short_msg,
                    NodeData::Message(MessageProps {
                        role: Some(role),
                        type_name: Some(short_msg.to_owned()),
                    }),
                ));
                if inserted {
                    stats.nodes_added += 1;
                }
                if ctx.graph.add_edge(type_idx, msg_idx, rel, EdgeData::None).is_some() {
                    stats.edges_added += 1;
                }
            }
        }

        // 2. Publishers dispatching known `Message` types via `cqrs_publish_methods`.
        let known_msgs: Vec<(String, crate::graph::NodeIdx)> = ctx
            .graph
            .nodes_of_kind(NodeKind::Message)
            .map(|i| (ctx.graph.node(i).name.clone(), i))
            .collect();
        if known_msgs.is_empty() {
            return stats;
        }

        for cs in &ctx.scratch.call_slices {
            if cs.arg_index != 0 || !ctx.graph.is_alive(cs.caller) {
                continue;
            }
            let lang = match ctx.graph.data(cs.caller) {
                NodeData::Function(fp) => fp.language.as_deref().unwrap_or(""),
                _ => "",
            };
            let profile = ctx.semantics.profile_for_language(lang);
            if !profile
                .cqrs_publish_methods
                .iter()
                .any(|m| m.eq_ignore_ascii_case(&cs.callee_name))
            {
                continue;
            }
            if let Some((_, msg_idx)) = known_msgs
                .iter()
                .find(|(mname, _)| cs.raw_expr.contains(mname.as_str()))
                && ctx
                    .graph
                    .add_edge(cs.caller, *msg_idx, RelationshipKind::PublishesTo, EdgeData::None)
                    .is_some()
            {
                stats.edges_added += 1;
            }
        }

        stats
    }
}

fn classify_message_role(name: &str) -> (CqrsMessageRole, RelationshipKind) {
    let low = name.to_ascii_lowercase();
    if low.ends_with("command") || low.ends_with("cmd") {
        (CqrsMessageRole::Command, RelationshipKind::HandlesCommand)
    } else if low.ends_with("query") {
        (CqrsMessageRole::Query, RelationshipKind::HandlesQuery)
    } else if low.ends_with("event") || low.ends_with("notification") {
        (CqrsMessageRole::Event, RelationshipKind::HandlesEvent)
    } else {
        (CqrsMessageRole::Command, RelationshipKind::Handles)
    }
}
