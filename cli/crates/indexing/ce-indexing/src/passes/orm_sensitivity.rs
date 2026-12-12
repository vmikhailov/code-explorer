//! Stage 5.6e: ORM entity-to-table linking (`PersistedIn`) and data sensitivity classification.

use ce_ontology::{DataSensitivity, EdgeData, NodeData, NodeKind, RelationshipKind};
use rustc_hash::FxHashMap;

use crate::graph::NodeIdx;
use crate::passes::{GraphPass, PassContext, PassStats};

pub struct OrmSensitivityPass;

impl GraphPass for OrmSensitivityPass {
    fn name(&self) -> &'static str {
        "5.6e_orm_sensitivity"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let mut stats = PassStats::default();
        let mut tables: FxHashMap<String, Vec<NodeIdx>> = FxHashMap::default();
        for idx in ctx.graph.nodes_of_kind(NodeKind::Table) {
            let key = ctx.graph.node(idx).name.to_ascii_lowercase();
            tables.entry(key).or_default().push(idx);
        }
        if tables.is_empty() {
            return stats;
        }

        let types = ctx.graph.collect_kind(NodeKind::Type);
        for tidx in types {
            let mut linked_tables: Vec<NodeIdx> = ctx
                .graph
                .out_edges(tidx)
                .filter(|e| {
                    e.kind == RelationshipKind::PersistedIn
                        && ctx.graph.node(e.to).kind() == NodeKind::Table
                })
                .map(|e| e.to)
                .collect();

            let tname_raw = ctx.graph.node(tidx).name.clone();
            let tname_low = tname_raw.to_ascii_lowercase();
            let plural = format!("{tname_low}s");
            let snake = to_snake_case(&tname_raw);
            let snake_plural = format!("{snake}s");
            for key in [&tname_low, &plural, &snake, &snake_plural] {
                if let Some(tidxs) = tables.get(key) {
                    for &tbl_idx in tidxs {
                        if ctx
                            .graph
                            .add_edge(tidx, tbl_idx, RelationshipKind::PersistedIn, EdgeData::None)
                            .is_some()
                        {
                            stats.edges_added += 1;
                        }
                        if !linked_tables.contains(&tbl_idx) {
                            linked_tables.push(tbl_idx);
                        }
                    }
                }
            }
            if linked_tables.is_empty() {
                continue;
            }

            let mut highest = DataSensitivity::Unspecified;
            for e in ctx.graph.out_edges(tidx) {
                if matches!(e.kind, RelationshipKind::HasMember | RelationshipKind::Declares)
                    && ctx.graph.node(e.to).kind() == NodeKind::Member
                {
                    let mname = &ctx.graph.node(e.to).name;
                    let s = ce_semantics::typed_bridge::classify_field_sensitivity(mname);
                    if s > highest {
                        highest = s;
                    }
                }
            }
            if highest != DataSensitivity::Unspecified {
                for tbl_idx in linked_tables {
                    if let NodeData::Table(tp) = ctx.graph.data_mut(tbl_idx)
                        && highest > tp.sensitivity
                    {
                        tp.sensitivity = highest;
                    }
                }
            }
        }

        stats
    }
}

fn to_snake_case(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 4);
    for (i, ch) in input.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if i > 0 && !out.ends_with('_') {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch.to_ascii_lowercase());
        }
    }
    out
}
