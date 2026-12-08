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
        let tables: FxHashMap<String, NodeIdx> = ctx
            .graph
            .nodes_of_kind(NodeKind::Table)
            .map(|i| (ctx.graph.node(i).name.to_ascii_lowercase(), i))
            .collect();
        if tables.is_empty() {
            return stats;
        }

        let types = ctx.graph.collect_kind(NodeKind::Type);
        for tidx in types {
            let tname_low = ctx.graph.node(tidx).name.to_ascii_lowercase();
            let plural = format!("{tname_low}s");
            let matched_tbl = tables
                .get(&tname_low)
                .or_else(|| tables.get(&plural))
                .copied();
            let Some(tbl_idx) = matched_tbl else {
                continue;
            };
            if ctx
                .graph
                .add_edge(tidx, tbl_idx, RelationshipKind::PersistedIn, EdgeData::None)
                .is_some()
            {
                stats.edges_added += 1;
            }

            let mut highest = DataSensitivity::Unspecified;
            for e in ctx.graph.out_edges(tidx) {
                if e.kind == RelationshipKind::HasMember {
                    let mname = &ctx.graph.node(e.to).name;
                    let s = classify_field_sensitivity(mname);
                    if s > highest {
                        highest = s;
                    }
                }
            }
            if highest != DataSensitivity::Unspecified
                && let NodeData::Table(tp) = ctx.graph.data_mut(tbl_idx)
                && highest > tp.sensitivity
            {
                tp.sensitivity = highest;
            }
        }

        stats
    }
}

fn classify_field_sensitivity(field_name: &str) -> DataSensitivity {
    let low = field_name.to_ascii_lowercase();
    if low.contains("password")
        || low.contains("secret")
        || low.contains("apikey")
        || low.contains("api_key")
        || low.contains("privatekey")
        || low.contains("private_key")
        || low.contains("accesstoken")
        || low.contains("refreshtoken")
    {
        DataSensitivity::Secret
    } else if low.contains("cardnumber")
        || low.contains("card_number")
        || low.contains("creditcard")
        || low == "cvv"
        || low == "cvc"
        || low == "iban"
        || low.contains("bankaccount")
    {
        DataSensitivity::Pci
    } else if low.contains("email")
        || low == "ssn"
        || low.contains("socialsecurity")
        || low.contains("phonenumber")
        || low.contains("phone_number")
        || low.contains("dateofbirth")
        || low.contains("birthdate")
    {
        DataSensitivity::Pii
    } else {
        DataSensitivity::Unspecified
    }
}
