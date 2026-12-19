//! Stage 5.9: Materializes canonical inverse & cross-project derived edges.

use ce_ontology::{
    DataAccessEdgeProps, DependencyEdgeProps, EdgeData, NodeKind, RelationshipKind,
    RolledUpEvidenceProps, ServiceCallEdgeProps, UsesDbEdgeProps,
};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::graph::NodeIdx;
use crate::passes::{GraphPass, PassContext, PassProgress, PassStats};

enum RolledUpEvidencePayload {
    Single(String),
    Merged(RolledUpEvidenceProps),
}

struct RolledUpPending {
    from: NodeIdx,
    to: NodeIdx,
    kind: RelationshipKind,
    default_data: EdgeData,
    payload: RolledUpEvidencePayload,
}

fn default_rolled_up_data(kind: RelationshipKind) -> EdgeData {
    match kind {
        RelationshipKind::ServiceCall => EdgeData::ServiceCall(ServiceCallEdgeProps::default()),
        RelationshipKind::UsesDb => EdgeData::UsesDb(UsesDbEdgeProps::default()),
        RelationshipKind::ReadsFrom | RelationshipKind::WritesTo => {
            EdgeData::DataAccess(DataAccessEdgeProps::default())
        }
        RelationshipKind::DependsOn | RelationshipKind::Tests => {
            EdgeData::Dependency(DependencyEdgeProps::default())
        }
        _ => EdgeData::RolledUp(RolledUpEvidenceProps::default()),
    }
}

pub struct DerivedEdgesPass;

impl GraphPass for DerivedEdgesPass {
    fn name(&self) -> &'static str {
        "5.9_derived_edges"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        self.run_with_progress(ctx, &PassProgress::noop())
    }

    fn run_with_progress(
        &self,
        ctx: &mut PassContext<'_>,
        progress: &PassProgress<'_>,
    ) -> PassStats {
        let mut stats = PassStats::default();
        let mut to_add: Vec<(NodeIdx, NodeIdx, RelationshipKind)> = Vec::new();
        let mut called_by_with_data: Vec<(NodeIdx, NodeIdx, EdgeData)> = Vec::new();
        let mut rolled_up: Vec<RolledUpPending> = Vec::new();

        // Map `Project` -> its semantic role node (`Service`, `Worker`, `App`, `Library`, `CliTool`, `TestSuite`).
        let mut proj_to_role: FxHashMap<NodeIdx, NodeIdx> = FxHashMap::default();
        for nidx in ctx.graph.alive_nodes() {
            let k = ctx.graph.node(nidx).kind();
            if matches!(
                k,
                NodeKind::Service
                    | NodeKind::Worker
                    | NodeKind::App
                    | NodeKind::Library
                    | NodeKind::CliTool
                    | NodeKind::TestSuite
            ) {
                for e in ctx.graph.out_edges(nidx) {
                    if e.kind == RelationshipKind::BelongsTo
                        && ctx.graph.node(e.to).kind() == NodeKind::Project
                    {
                        proj_to_role.insert(e.to, nidx);
                    }
                }
            }
        }

        let push_proj_edge = |list: &mut Vec<RolledUpPending>,
                                  src_proj: NodeIdx,
                                  dst_proj: NodeIdx,
                                  kind: RelationshipKind,
                                  identity: String| {
            if src_proj == dst_proj {
                return;
            }
            list.push(RolledUpPending {
                from: src_proj,
                to: dst_proj,
                kind,
                default_data: default_rolled_up_data(kind),
                payload: RolledUpEvidencePayload::Single(identity.clone()),
            });
            if let (Some(&src_role), Some(&dst_role)) =
                (proj_to_role.get(&src_proj), proj_to_role.get(&dst_proj))
                && src_role != dst_role
            {
                list.push(RolledUpPending {
                    from: src_role,
                    to: dst_role,
                    kind,
                    default_data: default_rolled_up_data(kind),
                    payload: RolledUpEvidencePayload::Single(identity),
                });
            }
        };

        // 0. Canonical `Role -[:IMPLEMENTED_BY]-> Project` alongside `BELONGS_TO`,
        //    plus `fn_to_owner_type` (`Function -> Type`) for `Endpoint -[:EXPOSED_BY]-> Type`,
        //    `Table -[:ACCESSED_BY]-> Type`, and `Topic -[:SUBSCRIBED_BY]-> Type`.
        for (&proj_idx, &role_idx) in &proj_to_role {
            to_add.push((role_idx, proj_idx, RelationshipKind::ImplementedBy));
        }
        let mut fn_to_owner_type: FxHashMap<NodeIdx, NodeIdx> = FxHashMap::default();
        for tidx in ctx.graph.nodes_of_kind(NodeKind::Type) {
            for e in ctx.graph.out_edges(tidx) {
                if e.kind == RelationshipKind::HasMethod
                    && ctx.graph.node(e.to).kind() == NodeKind::Function
                {
                    fn_to_owner_type.insert(e.to, tidx);
                }
            }
        }
        // Prefer `<module_init>` or `Main`/`main` function per file so file-scoped `EntryPoint`
        // nodes (`Program.cs`, `main.py`, `main.go`) trigger their entry `Function` directly.
        let mut file_to_entry_fn: FxHashMap<NodeIdx, (u8, NodeIdx)> = FxHashMap::default();
        for fidx in ctx.graph.nodes_of_kind(NodeKind::Function) {
            let Some(owner_file) = ctx.graph.owner_file(fidx) else {
                continue;
            };
            let nm = ctx.graph.node(fidx).name.as_str();
            let prio = if nm == "<module_init>" {
                3u8
            } else if nm.eq_ignore_ascii_case("main") {
                2u8
            } else {
                0u8
            };
            if prio > 0 {
                let replace = file_to_entry_fn
                    .get(&owner_file)
                    .is_none_or(|&(p, _)| prio > p);
                if replace {
                    file_to_entry_fn.insert(owner_file, (prio, fidx));
                }
            }
        }

        // 1. Canonical inverse edges + L4->L5 Workload (`Service`/`Worker`/`App`/`CliTool`) roll-ups.
        let alive_list: Vec<NodeIdx> = ctx.graph.alive_nodes().collect();
        let total_alive = alive_list.len();
        progress.report(0.15, || "Materializing derived edges (0%)...".to_owned());
        for (i, nidx) in alive_list.into_iter().enumerate() {
            if total_alive > 0 && i > 0 && (i & 0x1FF) == 0 {
                let frac = 0.15 + (i as f32 / total_alive as f32) * 0.70;
                let pct = crate::passes::local_pct(i, total_alive);
                progress.report(frac, || format!("Materializing derived edges ({pct}%)..."));
            }
            let src_kind = ctx.graph.node(nidx).kind();
            let src_role_opt = if src_kind == NodeKind::Project {
                proj_to_role.get(&nidx).copied()
            } else {
                ctx.graph
                    .owner_project(nidx)
                    .and_then(|p| proj_to_role.get(&p).copied())
            };

            if src_kind == NodeKind::Endpoint
                && let Some(role_idx) = src_role_opt
            {
                to_add.push((role_idx, nidx, RelationshipKind::Exposes));
            }
            if matches!(
                src_kind,
                NodeKind::Transaction
                    | NodeKind::Cache
                    | NodeKind::Message
                    | NodeKind::Policy
                    | NodeKind::Job
            ) && let Some(role_idx) = src_role_opt
            {
                to_add.push((role_idx, nidx, RelationshipKind::Contains));
                if src_kind == NodeKind::Job
                    && matches!(
                        ctx.graph.node(role_idx).kind(),
                        NodeKind::Service | NodeKind::Worker | NodeKind::App | NodeKind::CliTool
                    )
                {
                    to_add.push((role_idx, nidx, RelationshipKind::Exposes));
                }
            }
            if src_kind == NodeKind::EntryPoint {
                let mut has_fn_trigger = false;
                let mut target_file: Option<NodeIdx> = None;
                let mut decl_file: Option<NodeIdx> = None;
                for e in ctx.graph.out_edges(nidx) {
                    let tk = ctx.graph.node(e.to).kind();
                    if matches!(
                        e.kind,
                        RelationshipKind::ImplementedBy
                            | RelationshipKind::Calls
                            | RelationshipKind::Triggers
                    ) && tk == NodeKind::Function
                    {
                        to_add.push((nidx, e.to, RelationshipKind::Triggers));
                        if e.kind == RelationshipKind::ImplementedBy {
                            to_add.push((e.to, nidx, RelationshipKind::Implements));
                        }
                        has_fn_trigger = true;
                    } else if e.kind == RelationshipKind::DependsOn && tk == NodeKind::File {
                        target_file = Some(e.to);
                    } else if e.kind == RelationshipKind::DeclaredIn && tk == NodeKind::File {
                        decl_file = Some(e.to);
                    }
                }
                if !has_fn_trigger && let Some(fidx) = target_file.or(decl_file) {
                    if let Some(&(_, entry_fn)) = file_to_entry_fn.get(&fidx) {
                        to_add.push((nidx, entry_fn, RelationshipKind::Triggers));
                    } else {
                        to_add.push((nidx, fidx, RelationshipKind::Triggers));
                    }
                }
            }
            if src_kind == NodeKind::Endpoint {
                for e in ctx.graph.out_edges(nidx) {
                    if matches!(
                        e.kind,
                        RelationshipKind::ExposedBy
                            | RelationshipKind::Triggers
                            | RelationshipKind::ImplementedBy
                    ) && ctx.graph.node(e.to).kind() == NodeKind::Function
                    {
                        if e.kind != RelationshipKind::Triggers {
                            to_add.push((nidx, e.to, RelationshipKind::Triggers));
                        }
                        if e.kind == RelationshipKind::ImplementedBy {
                            to_add.push((nidx, e.to, RelationshipKind::ExposedBy));
                        }
                        if let Some(&owner_ty) = fn_to_owner_type.get(&e.to) {
                            to_add.push((nidx, owner_ty, RelationshipKind::ExposedBy));
                        }
                        // Project handler calls, literals, and scopes onto `Endpoint` (canonical v1
                        // `Endpoint -[:CALLS]-> Function`, `PASSES_LITERAL -> CallLiteral`, `DECLARES -> Scope`).
                        for he in ctx.graph.out_edges(e.to) {
                            let htk = ctx.graph.node(he.to).kind();
                            if (he.kind == RelationshipKind::Calls && htk == NodeKind::Function)
                                || (he.kind == RelationshipKind::PassesLiteral
                                    && htk == NodeKind::CallLiteral)
                                || (he.kind == RelationshipKind::Declares && htk == NodeKind::Scope)
                            {
                                to_add.push((nidx, he.to, he.kind));
                            }
                        }
                    }
                }
            }

            for e in ctx.graph.out_edges(nidx) {
                let dst_kind = ctx.graph.node(e.to).kind();
                match e.kind {
                    RelationshipKind::Implements => {
                        // Strict v1 ontology: `Type -[:IMPLEMENTS]-> Type` does NOT emit reverse
                        // `(Type)-[:IMPLEMENTED_BY]->(Type)`. Only emit `ImplementedBy` for non-Type pairs.
                        if !(src_kind == NodeKind::Type && dst_kind == NodeKind::Type) {
                            to_add.push((e.to, e.from, RelationshipKind::ImplementedBy));
                        }
                    }
                    RelationshipKind::PersistedIn
                        if src_kind == NodeKind::Type && dst_kind == NodeKind::Table =>
                    {
                        to_add.push((e.to, e.from, RelationshipKind::ImplementedBy));
                    }
                    RelationshipKind::ReadsFrom | RelationshipKind::WritesTo
                        if dst_kind == NodeKind::Table
                            && matches!(
                                src_kind,
                                NodeKind::Query | NodeKind::Function | NodeKind::Type
                            ) =>
                    {
                        to_add.push((e.to, e.from, RelationshipKind::AccessedBy));
                        if src_kind == NodeKind::Query {
                            to_add.push((e.from, e.to, RelationshipKind::DependsOn));
                        }
                        if src_kind == NodeKind::Function
                            && let Some(&owner_ty) = fn_to_owner_type.get(&e.from)
                        {
                            let identity = RolledUpEvidenceProps::format_edge_identity(
                                &ctx.graph.node(e.from).id,
                                e.kind,
                                &ctx.graph.node(e.to).id,
                            );
                            let default_data = match &e.data {
                                EdgeData::DataAccess(da) => EdgeData::DataAccess(DataAccessEdgeProps {
                                    operation: da.operation.clone(),
                                    ..Default::default()
                                }),
                                _ => default_rolled_up_data(e.kind),
                            };
                            rolled_up.push(RolledUpPending {
                                from: owner_ty,
                                to: e.to,
                                kind: e.kind,
                                default_data,
                                payload: RolledUpEvidencePayload::Single(identity),
                            });
                            to_add.push((e.to, owner_ty, RelationshipKind::AccessedBy));
                        }
                    }
                    RelationshipKind::Calls
                        if src_kind == NodeKind::Function && dst_kind == NodeKind::Function =>
                    {
                        if let (Some(&src_ty), Some(&dst_ty)) = (
                            fn_to_owner_type.get(&e.from),
                            fn_to_owner_type.get(&e.to),
                        ) && src_ty != dst_ty
                        {
                            to_add.push((src_ty, dst_ty, RelationshipKind::Calls));
                        }
                    }
                    RelationshipKind::Contains
                        if src_kind == NodeKind::File && dst_kind == NodeKind::ScanIssue =>
                    {
                        to_add.push((e.to, e.from, RelationshipKind::DeclaredIn));
                    }
                    RelationshipKind::Calls
                        if src_kind == NodeKind::Function && dst_kind == NodeKind::Procedure =>
                    {
                        to_add.push((e.to, e.from, RelationshipKind::AccessedBy));
                    }
                    RelationshipKind::PublishesTo | RelationshipKind::Publishes => {
                        if e.kind == RelationshipKind::PublishesTo
                            && src_kind == NodeKind::Function
                        {
                            to_add.push((e.to, e.from, RelationshipKind::PublishedBy));
                        }
                        if dst_kind == NodeKind::Topic
                            && let Some(role_idx) = src_role_opt
                        {
                            let identity = RolledUpEvidenceProps::format_edge_identity(
                                &ctx.graph.node(e.from).id,
                                e.kind,
                                &ctx.graph.node(e.to).id,
                            );
                            rolled_up.push(RolledUpPending {
                                from: role_idx,
                                to: e.to,
                                kind: RelationshipKind::PublishesTo,
                                default_data: default_rolled_up_data(RelationshipKind::PublishesTo),
                                payload: RolledUpEvidencePayload::Single(identity),
                            });
                        }
                    }
                    RelationshipKind::SubscribesTo | RelationshipKind::Consumes => {
                        if e.kind == RelationshipKind::SubscribesTo
                            && matches!(src_kind, NodeKind::Function | NodeKind::Type)
                        {
                            to_add.push((e.to, e.from, RelationshipKind::SubscribedBy));
                            if src_kind == NodeKind::Function
                                && let Some(&owner_ty) = fn_to_owner_type.get(&e.from)
                            {
                                to_add.push((e.to, owner_ty, RelationshipKind::SubscribedBy));
                            }
                        }
                        if dst_kind == NodeKind::Topic
                            && let Some(role_idx) = src_role_opt
                        {
                            let identity = RolledUpEvidenceProps::format_edge_identity(
                                &ctx.graph.node(e.from).id,
                                e.kind,
                                &ctx.graph.node(e.to).id,
                            );
                            rolled_up.push(RolledUpPending {
                                from: role_idx,
                                to: e.to,
                                kind: RelationshipKind::SubscribesTo,
                                default_data: default_rolled_up_data(RelationshipKind::SubscribesTo),
                                payload: RolledUpEvidencePayload::Single(identity),
                            });
                        }
                    }
                    RelationshipKind::Owns
                        if src_kind == NodeKind::Project && dst_kind == NodeKind::Table =>
                    {
                        if let Some(role_idx) = src_role_opt {
                            if let Some(existing_rolled) = e.data.rolled_up() {
                                rolled_up.push(RolledUpPending {
                                    from: role_idx,
                                    to: e.to,
                                    kind: RelationshipKind::Owns,
                                    default_data: default_rolled_up_data(RelationshipKind::Owns),
                                    payload: RolledUpEvidencePayload::Merged(existing_rolled.clone()),
                                });
                            } else {
                                to_add.push((role_idx, e.to, RelationshipKind::Owns));
                            }
                        }
                    }
                    RelationshipKind::UsesDb
                        if src_kind == NodeKind::Project && dst_kind == NodeKind::Database =>
                    {
                        if let Some(role_idx) = src_role_opt {
                            let base_data = match &e.data {
                                EdgeData::UsesDb(u) => EdgeData::UsesDb(UsesDbEdgeProps {
                                    via: u.via.clone(),
                                    provider: u.provider.clone(),
                                    ..Default::default()
                                }),
                                _ => default_rolled_up_data(RelationshipKind::UsesDb),
                            };
                            if let Some(existing_rolled) = e.data.rolled_up() {
                                rolled_up.push(RolledUpPending {
                                    from: role_idx,
                                    to: e.to,
                                    kind: RelationshipKind::UsesDb,
                                    default_data: base_data,
                                    payload: RolledUpEvidencePayload::Merged(existing_rolled.clone()),
                                });
                            } else {
                                rolled_up.push(RolledUpPending {
                                    from: role_idx,
                                    to: e.to,
                                    kind: RelationshipKind::UsesDb,
                                    default_data: base_data,
                                    payload: RolledUpEvidencePayload::Merged(
                                        RolledUpEvidenceProps::default(),
                                    ),
                                });
                            }
                        }
                    }
                    RelationshipKind::ServiceCall if dst_kind == NodeKind::ExternalService => {
                        if src_kind == NodeKind::File
                            && crate::passes::late_binding::is_passive_config_file_caller(
                                ctx.graph, e.from,
                            )
                        {
                            continue;
                        }
                        if src_kind == NodeKind::Function {
                            called_by_with_data.push((e.to, e.from, e.data.clone()));
                        }
                        if let Some(role_idx) = src_role_opt {
                            let identity = RolledUpEvidenceProps::format_edge_identity(
                                &ctx.graph.node(e.from).id,
                                e.kind,
                                &ctx.graph.node(e.to).id,
                            );
                            rolled_up.push(RolledUpPending {
                                from: role_idx,
                                to: e.to,
                                kind: RelationshipKind::ServiceCall,
                                default_data: default_rolled_up_data(RelationshipKind::ServiceCall),
                                payload: RolledUpEvidencePayload::Single(identity),
                            });
                        }
                    }
                    RelationshipKind::ServiceCall
                        if src_kind == NodeKind::Project && dst_kind == NodeKind::Project =>
                    {
                        if let (Some(&sr), Some(&dr)) =
                            (proj_to_role.get(&e.from), proj_to_role.get(&e.to))
                            && sr != dr
                        {
                            if let Some(existing_rolled) = e.data.rolled_up() {
                                rolled_up.push(RolledUpPending {
                                    from: sr,
                                    to: dr,
                                    kind: RelationshipKind::ServiceCall,
                                    default_data: default_rolled_up_data(
                                        RelationshipKind::ServiceCall,
                                    ),
                                    payload: RolledUpEvidencePayload::Merged(
                                        existing_rolled.clone(),
                                    ),
                                });
                            } else {
                                to_add.push((sr, dr, RelationshipKind::ServiceCall));
                            }
                        }
                    }
                    RelationshipKind::CallsEndpoint => {
                        if let (Some(sp), Some(dp)) =
                            (ctx.graph.owner_project(e.from), ctx.graph.owner_project(e.to))
                        {
                            let identity = RolledUpEvidenceProps::format_edge_identity(
                                &ctx.graph.node(e.from).id,
                                e.kind,
                                &ctx.graph.node(e.to).id,
                            );
                            push_proj_edge(
                                &mut rolled_up,
                                sp,
                                dp,
                                RelationshipKind::ServiceCall,
                                identity,
                            );
                            if src_kind == NodeKind::Function
                                && let Some(&dst_role) = proj_to_role.get(&dp)
                                && ctx.graph.node(dst_role).kind() == NodeKind::Service
                            {
                                to_add.push((dst_role, e.from, RelationshipKind::CalledBy));
                            }
                        }
                    }
                    RelationshipKind::DependsOn
                        if src_kind == NodeKind::Project && dst_kind == NodeKind::Project =>
                    {
                        if let (Some(&sr), Some(&dr)) =
                            (proj_to_role.get(&e.from), proj_to_role.get(&e.to))
                            && sr != dr
                        {
                            let target_rel =
                                if ctx.graph.node(sr).kind() == NodeKind::TestSuite {
                                    RelationshipKind::Tests
                                } else {
                                    RelationshipKind::DependsOn
                                };
                            let identity = RolledUpEvidenceProps::format_edge_identity(
                                &ctx.graph.node(e.from).id,
                                e.kind,
                                &ctx.graph.node(e.to).id,
                            );
                            rolled_up.push(RolledUpPending {
                                from: sr,
                                to: dr,
                                kind: target_rel,
                                default_data: default_rolled_up_data(target_rel),
                                payload: RolledUpEvidencePayload::Single(identity),
                            });
                        }
                    }
                    RelationshipKind::DependsOn
                        if src_kind == NodeKind::Project && dst_kind == NodeKind::Package =>
                    {
                        if let Some(role_idx) = src_role_opt {
                            let identity = RolledUpEvidenceProps::format_edge_identity(
                                &ctx.graph.node(e.from).id,
                                e.kind,
                                &ctx.graph.node(e.to).id,
                            );
                            let default_data = match &e.data {
                                EdgeData::Dependency(d) => EdgeData::Dependency(DependencyEdgeProps {
                                    version: d.version.clone(),
                                    scope: d.scope.clone(),
                                    is_workspace_inherited: d.is_workspace_inherited,
                                    ..Default::default()
                                }),
                                _ => default_rolled_up_data(RelationshipKind::DependsOn),
                            };
                            rolled_up.push(RolledUpPending {
                                from: role_idx,
                                to: e.to,
                                kind: RelationshipKind::DependsOn,
                                default_data,
                                payload: RolledUpEvidencePayload::Single(identity),
                            });
                        }
                    }
                    RelationshipKind::QueriesDb
                        if src_kind == NodeKind::Function && dst_kind == NodeKind::Query =>
                    {
                        to_add.push((e.to, e.from, RelationshipKind::AccessedBy));
                        if let Some(&owner_ty) = fn_to_owner_type.get(&e.from) {
                            to_add.push((e.to, owner_ty, RelationshipKind::AccessedBy));
                        }
                    }
                    _ => {}
                }
            }
        }

        // 2. Pub/Sub messaging stays modeled via `Service -[:PUBLISHES_TO]-> Topic <-[:SUBSCRIBES_TO]- Service`
        //    so Architecture Map preserves Orbit 1 (First Echelon) -> Orbit 2 (Messaging) -> Orbit 3 (Second Echelon)
        //    instead of flattening async topics into direct synchronous `SERVICE_CALL` spiderwebs.

        // 3. Project `Type -[:USES_TYPE]-> Type` from owned `Member -[:OF_TYPE]-> Type` and
        //    `Function -[:USES_TYPE|INSTANTIATES]-> Type` (used by `ProjectMap` / `views.rs`).
        for tidx in ctx.graph.collect_kind(NodeKind::Type) {
            for e in ctx.graph.out_edges(tidx) {
                match e.kind {
                    RelationshipKind::HasMember => {
                        for me in ctx.graph.out_edges(e.to) {
                            if matches!(me.kind, RelationshipKind::OfType | RelationshipKind::UsesType)
                                && ctx.graph.node(me.to).kind() == NodeKind::Type
                                && me.to != tidx
                            {
                                to_add.push((tidx, me.to, RelationshipKind::UsesType));
                            }
                        }
                    }
                    RelationshipKind::HasMethod => {
                        for fe in ctx.graph.out_edges(e.to) {
                            if matches!(
                                fe.kind,
                                RelationshipKind::UsesType | RelationshipKind::Instantiates
                            ) && ctx.graph.node(fe.to).kind() == NodeKind::Type
                                && fe.to != tidx
                            {
                                to_add.push((tidx, fe.to, RelationshipKind::UsesType));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        // 4. Transitive `Type -[:IMPLEMENTS]-> Type` propagation across `INHERITS_FROM` up to depth 8,
        //    matching v1 `Layer5GlobalAnalyzer.PropagateTransitiveImplements` (e.g. subclasses of `Model`
        //    inherit `IMPLEMENTS` edges for all interfaces implemented by base classes).
        {
            const MAX_INHERIT_DEPTH: u8 = 8;
            let mut direct_inherits: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
            let mut direct_implements: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
            for tidx in ctx.graph.collect_kind(NodeKind::Type) {
                for e in ctx.graph.out_edges(tidx) {
                    if ctx.graph.node(e.to).kind() != NodeKind::Type || e.to == tidx {
                        continue;
                    }
                    match e.kind {
                        RelationshipKind::InheritsFrom => {
                            direct_inherits.entry(tidx).or_default().push(e.to);
                        }
                        RelationshipKind::Implements => {
                            direct_implements.entry(tidx).or_default().push(e.to);
                        }
                        _ => {}
                    }
                }
            }
            if !direct_inherits.is_empty() && !direct_implements.is_empty() {
                let mut visited: FxHashSet<NodeIdx> = FxHashSet::default();
                let mut queue: Vec<(NodeIdx, u8)> = Vec::new();
                for (&derived_idx, immediate_bases) in &direct_inherits {
                    visited.clear();
                    queue.clear();
                    visited.insert(derived_idx);
                    for &base in immediate_bases {
                        if visited.insert(base) {
                            queue.push((base, 1));
                        }
                    }
                    let mut cursor = 0usize;
                    while cursor < queue.len() {
                        let (curr_base, depth) = queue[cursor];
                        cursor += 1;
                        if let Some(ifaces) = direct_implements.get(&curr_base) {
                            for &iface in ifaces {
                                if iface != derived_idx {
                                    to_add.push((derived_idx, iface, RelationshipKind::Implements));
                                }
                            }
                        }
                        if depth < MAX_INHERIT_DEPTH
                            && let Some(parents) = direct_inherits.get(&curr_base)
                        {
                            for &parent in parents {
                                if visited.insert(parent) {
                                    queue.push((parent, depth + 1));
                                }
                            }
                        }
                    }
                }
            }
        }

        // 4b. Canonical `(Database)-[:ACCESSED_BY]->(Query)` (via `Database -> DbSchema -> Table <- Query`)
        //     and transitive `(Workload)-[:USES_DB]->(Database)` roll-up across `Role -[:DEPENDS_ON]-> Library`.
        let mut db_direct_queries: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
        {
            let mut table_to_dbs: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
            for db_idx in ctx.graph.collect_kind(NodeKind::Database) {
                for e1 in ctx.graph.out_edges(db_idx) {
                    if e1.kind != RelationshipKind::Contains {
                        continue;
                    }
                    let k1 = ctx.graph.node(e1.to).kind();
                    if k1 == NodeKind::Table {
                        table_to_dbs.entry(e1.to).or_default().push(db_idx);
                    } else if k1 == NodeKind::DbSchema {
                        for e2 in ctx.graph.out_edges(e1.to) {
                            if e2.kind == RelationshipKind::Contains
                                && ctx.graph.node(e2.to).kind() == NodeKind::Table
                            {
                                table_to_dbs.entry(e2.to).or_default().push(db_idx);
                            }
                        }
                    }
                }
            }
            for qidx in ctx.graph.collect_kind(NodeKind::Query) {
                for e in ctx.graph.out_edges(qidx) {
                    if matches!(e.kind, RelationshipKind::ReadsFrom | RelationshipKind::WritesTo)
                        && let Some(dbs) = table_to_dbs.get(&e.to)
                    {
                        for &db_idx in dbs {
                            to_add.push((db_idx, qidx, RelationshipKind::AccessedBy));
                            db_direct_queries.entry(db_idx).or_default().push(qidx);
                        }
                    }
                }
            }

            // Roll up `USES_DB` from libraries to dependent workloads (`CliTool`, `Service`, `App`, `Worker`) up to depth 3.
            let mut role_deps: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
            let mut role_dbs: FxHashMap<NodeIdx, Vec<(NodeIdx, RolledUpEvidenceProps)>> =
                FxHashMap::default();
            for item in &rolled_up {
                if item.kind == RelationshipKind::DependsOn
                    && matches!(
                        ctx.graph.node(item.from).kind(),
                        NodeKind::Service
                            | NodeKind::App
                            | NodeKind::Worker
                            | NodeKind::CliTool
                            | NodeKind::Library
                    )
                    && matches!(
                        ctx.graph.node(item.to).kind(),
                        NodeKind::Service
                            | NodeKind::App
                            | NodeKind::Worker
                            | NodeKind::CliTool
                            | NodeKind::Library
                    )
                {
                    role_deps.entry(item.from).or_default().push(item.to);
                } else if item.kind == RelationshipKind::UsesDb
                    && ctx.graph.node(item.to).kind() == NodeKind::Database
                {
                    let mut ev = RolledUpEvidenceProps::default();
                    match &item.payload {
                        RolledUpEvidencePayload::Single(id) => {
                            ev.record(id.clone(), ce_ontology::DEFAULT_EVIDENCE_CAP);
                        }
                        RolledUpEvidencePayload::Merged(m) => {
                            ev.merge_from(m, ce_ontology::DEFAULT_EVIDENCE_CAP);
                        }
                    }
                    role_dbs.entry(item.from).or_default().push((item.to, ev));
                }
            }
            for &role_idx in proj_to_role.values() {
                if !matches!(
                    ctx.graph.node(role_idx).kind(),
                    NodeKind::Service
                        | NodeKind::App
                        | NodeKind::Worker
                        | NodeKind::CliTool
                        | NodeKind::Library
                ) {
                    continue;
                }
                let mut seen: FxHashSet<NodeIdx> = FxHashSet::default();
                let mut frontier: Vec<(NodeIdx, u8)> = vec![(role_idx, 0)];
                seen.insert(role_idx);
                let mut cur = 0usize;
                while cur < frontier.len() {
                    let (r, d) = frontier[cur];
                    cur += 1;
                    if d > 0
                        && let Some(dbs) = role_dbs.get(&r)
                    {
                        for (db_idx, db_ev) in dbs {
                            rolled_up.push(RolledUpPending {
                                from: role_idx,
                                to: *db_idx,
                                kind: RelationshipKind::UsesDb,
                                default_data: default_rolled_up_data(RelationshipKind::UsesDb),
                                payload: RolledUpEvidencePayload::Merged(db_ev.clone()),
                            });
                        }
                    }
                    if d < 3
                        && let Some(deps) = role_deps.get(&r)
                    {
                        for &dep in deps {
                            if seen.insert(dep) {
                                frontier.push((dep, d + 1));
                            }
                        }
                    }
                }
            }
        }

        // 5. Reverse-BFS transitive sink attribution (`Sink -[:TRANSITIVELY_CALLS]-> CallerFn`
        //    and `Endpoint -[:ATTRIBUTED_TO]-> Sink`) across `Function -[:CALLS]-> Function` up to depth 15,
        //    matching v1 `PostIndexAnalyzer.CallGraph` (including direct depth-1 callers for `Query`,
        //    `Database`, `ExternalService`, and `CloudService` sinks).
        const MAX_SINK_CALLER_DEPTH: u8 = 15;
        const MAX_CALLERS_PER_SINK: usize = 512;
        let mut sinks: Vec<NodeIdx> = ctx.graph.collect_kind(NodeKind::Query);
        sinks.extend(ctx.graph.collect_kind(NodeKind::Database));
        sinks.extend(ctx.graph.collect_kind(NodeKind::ExternalService));
        sinks.extend(ctx.graph.collect_kind(NodeKind::CloudService));
        if !sinks.is_empty() {
            let mut fn_to_endpoints: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
            for ep_idx in ctx.graph.nodes_of_kind(NodeKind::Endpoint) {
                for e in ctx.graph.out_edges(ep_idx) {
                    if matches!(
                        e.kind,
                        RelationshipKind::ExposedBy
                            | RelationshipKind::Triggers
                            | RelationshipKind::ImplementedBy
                    ) && ctx.graph.node(e.to).kind() == NodeKind::Function
                    {
                        fn_to_endpoints.entry(e.to).or_default().push(ep_idx);
                    }
                }
            }
            for ep_idx in ctx.graph.nodes_of_kind(NodeKind::EntryPoint) {
                for e in ctx.graph.out_edges(ep_idx) {
                    if matches!(
                        e.kind,
                        RelationshipKind::Triggers | RelationshipKind::ImplementedBy
                    ) && ctx.graph.node(e.to).kind() == NodeKind::Function
                    {
                        fn_to_endpoints.entry(e.to).or_default().push(ep_idx);
                    }
                }
            }
            // Also include pending `Endpoint|EntryPoint -[:TRIGGERS|EXPOSED_BY|IMPLEMENTED_BY]-> Function`
            // edges queued earlier in `to_add` (e.g. file-scoped `EntryPoint -[:TRIGGERS]-> <module_init>`)
            // so `ATTRIBUTED_TO` matches incremental SQLite reconciliation identically.
            for &(from_idx, to_idx, rel) in &to_add {
                let fk = ctx.graph.node(from_idx).kind();
                let is_ep_link = (fk == NodeKind::Endpoint
                    && matches!(
                        rel,
                        RelationshipKind::ExposedBy
                            | RelationshipKind::Triggers
                            | RelationshipKind::ImplementedBy
                    ))
                    || (fk == NodeKind::EntryPoint
                        && matches!(
                            rel,
                            RelationshipKind::Triggers | RelationshipKind::ImplementedBy
                        ));
                if is_ep_link && ctx.graph.node(to_idx).kind() == NodeKind::Function {
                    let eps = fn_to_endpoints.entry(to_idx).or_default();
                    if !eps.contains(&from_idx) {
                        eps.push(from_idx);
                    }
                }
            }

            // Cache incoming `Function -[:CALLS]-> Function` lists sorted by canonical `fn.id` so
            // sinks exceeding `MAX_CALLERS_PER_SINK` select a 100% deterministic caller subset
            // matching incremental SQLite reconciliation.
            let mut rev_calls_cache: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
            for sink_idx in sinks {
                let sink_kind = ctx.graph.node(sink_idx).kind();
                let mut direct_callers: Vec<NodeIdx> = Vec::new();
                for e in ctx.graph.in_edges(sink_idx) {
                    let is_direct_link = match sink_kind {
                        NodeKind::Query => e.kind == RelationshipKind::QueriesDb,
                        NodeKind::Database => e.kind == RelationshipKind::UsesDb,
                        NodeKind::ExternalService => matches!(
                            e.kind,
                            RelationshipKind::UsesApi
                                | RelationshipKind::ServiceCall
                                | RelationshipKind::Calls
                        ),
                        NodeKind::CloudService => matches!(
                            e.kind,
                            RelationshipKind::UsesCloud
                                | RelationshipKind::UsesApi
                                | RelationshipKind::Calls
                        ),
                        _ => false,
                    };
                    if is_direct_link && ctx.graph.node(e.from).kind() == NodeKind::Function {
                        direct_callers.push(e.from);
                    }
                }
                if sink_kind == NodeKind::Database
                    && let Some(qs) = db_direct_queries.get(&sink_idx)
                {
                    for &qidx in qs {
                        for qe in ctx.graph.in_edges(qidx) {
                            if qe.kind == RelationshipKind::QueriesDb
                                && ctx.graph.node(qe.from).kind() == NodeKind::Function
                            {
                                direct_callers.push(qe.from);
                            }
                        }
                    }
                }
                direct_callers.sort_unstable_by(|a, b| {
                    ctx.graph.node(*a).id.cmp(&ctx.graph.node(*b).id)
                });
                direct_callers.dedup();

                let mut visited: FxHashSet<NodeIdx> = FxHashSet::default();
                let mut frontier: Vec<(NodeIdx, u8)> = Vec::new();
                for fn_idx in direct_callers {
                    if visited.insert(fn_idx) {
                        to_add.push((sink_idx, fn_idx, RelationshipKind::TransitivelyCalls));
                        frontier.push((fn_idx, 1));
                        if let Some(eps) = fn_to_endpoints.get(&fn_idx) {
                            for &ep in eps {
                                to_add.push((ep, sink_idx, RelationshipKind::AttributedTo));
                            }
                        }
                    }
                }
                let mut cursor = 0usize;
                while cursor < frontier.len() && visited.len() < MAX_CALLERS_PER_SINK {
                    let (fn_idx, depth) = frontier[cursor];
                    cursor += 1;
                    if depth >= MAX_SINK_CALLER_DEPTH {
                        continue;
                    }
                    let callers = rev_calls_cache.entry(fn_idx).or_insert_with(|| {
                        let mut cs: Vec<NodeIdx> = ctx
                            .graph
                            .in_edges(fn_idx)
                            .filter(|e| {
                                e.kind == RelationshipKind::Calls
                                    && ctx.graph.node(e.from).kind() == NodeKind::Function
                            })
                            .map(|e| e.from)
                            .collect();
                        cs.sort_unstable_by(|a, b| {
                            ctx.graph.node(*a).id.cmp(&ctx.graph.node(*b).id)
                        });
                        cs.dedup();
                        cs
                    });
                    for &caller in callers.iter() {
                        if visited.insert(caller) {
                            to_add.push((sink_idx, caller, RelationshipKind::TransitivelyCalls));
                            if let Some(eps) = fn_to_endpoints.get(&caller) {
                                for &ep in eps {
                                    to_add.push((ep, sink_idx, RelationshipKind::AttributedTo));
                                }
                            }
                            if visited.len() >= MAX_CALLERS_PER_SINK {
                                break;
                            }
                            frontier.push((caller, depth + 1));
                        }
                    }
                }
            }
        }

        for item in rolled_up {
            let created = match item.payload {
                RolledUpEvidencePayload::Single(id) => ctx
                    .graph
                    .add_or_merge_rolled_up_edge(
                        item.from,
                        item.to,
                        item.kind,
                        item.default_data,
                        id,
                    )
                    .is_some_and(|(_, added)| added),
                RolledUpEvidencePayload::Merged(ev) => ctx
                    .graph
                    .add_or_merge_rolled_up_from(
                        item.from,
                        item.to,
                        item.kind,
                        item.default_data,
                        &ev,
                    )
                    .is_some_and(|(_, added)| added),
            };
            if created {
                stats.edges_added += 1;
            }
        }

        for (from, to, data) in called_by_with_data {
            if ctx
                .graph
                .add_edge(from, to, RelationshipKind::CalledBy, data)
                .is_some()
            {
                stats.edges_added += 1;
            }
        }

        for (from, to, kind) in to_add {
            if ctx.graph.add_edge(from, to, kind, EdgeData::None).is_some() {
                stats.edges_added += 1;
            }
        }

        stats
    }
}
