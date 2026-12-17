//! Stage 5.6e: ORM entity-to-table linking (`PersistedIn`) and data sensitivity classification.

use ce_ontology::{
    ArtifactRole, DataSensitivity, EdgeData, EvidenceKind, NodeData, NodeKind, RelationshipKind,
    SymbolEvidenceProps, TypeKind,
};
use rustc_hash::{FxHashMap, FxHashSet};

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
        let mut tables_with_explicit_entity: FxHashSet<NodeIdx> = FxHashSet::default();
        for idx in ctx.graph.nodes_of_kind(NodeKind::Table) {
            let key = ctx.graph.node(idx).name.to_ascii_lowercase();
            tables.entry(key).or_default().push(idx);
            if ctx.graph.in_edges(idx).any(|e| {
                e.kind == RelationshipKind::PersistedIn
                    && ctx.graph.node(e.from).kind() == NodeKind::Type
            }) {
                tables_with_explicit_entity.insert(idx);
            }
        }
        if tables.is_empty() {
            return stats;
        }

        // Precompute transitive Layer 2 `Project -[:DEPENDS_ON|CONTAINS]-> Project` reachability
        // so convention-based fallback matching stays strictly within the owning project or its
        // compile-time dependency graph (e.g. Infrastructure -> Domain), never across unrelated
        // microservices.
        let mut direct_deps: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
        for pidx in ctx.graph.nodes_of_kind(NodeKind::Project) {
            for e in ctx.graph.out_edges(pidx) {
                if matches!(
                    e.kind,
                    RelationshipKind::DependsOn | RelationshipKind::Contains
                ) && e.to != pidx
                    && ctx.graph.node(e.to).kind() == NodeKind::Project
                {
                    direct_deps.entry(pidx).or_default().push(e.to);
                }
            }
        }
        let mut reachable: FxHashMap<NodeIdx, FxHashSet<NodeIdx>> = FxHashMap::default();
        for &root in direct_deps.keys() {
            let mut visited: FxHashSet<NodeIdx> = FxHashSet::default();
            let mut stack = vec![root];
            while let Some(cur) = stack.pop() {
                if let Some(nexts) = direct_deps.get(&cur) {
                    for &n in nexts {
                        if n != root && visited.insert(n) {
                            stack.push(n);
                        }
                    }
                }
            }
            reachable.insert(root, visited);
        }
        let projects_related = |a: Option<NodeIdx>, b: Option<NodeIdx>| -> bool {
            match (a, b) {
                (Some(pa), Some(pb)) => {
                    pa == pb
                        || reachable.get(&pa).is_some_and(|s| s.contains(&pb))
                        || reachable.get(&pb).is_some_and(|s| s.contains(&pa))
                }
                _ => true,
            }
        };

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

            // Convention-based entity->table matching is strictly a fallback for tables that do not
            // already have an explicit ORM/entity `PersistedIn` binding, and applies only to
            // concrete non-test source types within the owning project's compile-time boundary.
            let eligible_for_fallback = linked_tables.is_empty()
                && matches!(
                    ctx.graph.data(tidx),
                    NodeData::Type(tp)
                        if !tp.is_test
                            && !matches!(
                                tp.kind,
                                TypeKind::Interface
                                    | TypeKind::Enum
                                    | TypeKind::Trait
                                    | TypeKind::Annotation
                            )
                )
                && ctx.graph.owner_file(tidx).is_none_or(|fidx| {
                    matches!(
                        ctx.graph.data(fidx),
                        NodeData::File(fp)
                            if fp.artifact_role == ArtifactRole::Source
                                && !fp.is_test
                                && !fp.is_generated
                    )
                });

            if eligible_for_fallback {
                let type_proj = ctx.graph.owner_project(tidx);
                let tname_raw = ctx.graph.node(tidx).name.clone();
                let tname_low = tname_raw.to_ascii_lowercase();
                let plural = format!("{tname_low}s");
                let snake = to_snake_case(&tname_raw);
                let snake_plural = format!("{snake}s");
                for key in [&tname_low, &plural, &snake, &snake_plural] {
                    if let Some(tidxs) = tables.get(key) {
                        for &tbl_idx in tidxs {
                            if tables_with_explicit_entity.contains(&tbl_idx) {
                                continue;
                            }
                            let tbl_proj = ctx.graph.owner_project(tbl_idx);
                            if !projects_related(type_proj, tbl_proj) {
                                continue;
                            }
                            let mut orm_ev =
                                SymbolEvidenceProps::new(EvidenceKind::Orm).with_operation("ORM");
                            if let Some(fp) = ctx.graph.node(tidx).file_path.as_deref() {
                                orm_ev = orm_ev.with_file(fp);
                            }
                            if let NodeData::Type(tp) = ctx.graph.data(tidx)
                                && tp.start_line > 0
                            {
                                orm_ev = orm_ev.with_line(tp.start_line);
                            }
                            if ctx
                                .graph
                                .add_edge(
                                    tidx,
                                    tbl_idx,
                                    RelationshipKind::PersistedIn,
                                    EdgeData::Semantic(orm_ev),
                                )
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
