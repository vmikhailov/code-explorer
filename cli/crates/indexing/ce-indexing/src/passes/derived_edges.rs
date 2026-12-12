//! Stage 5.9: Materializes canonical inverse & cross-project derived edges.

use ce_ontology::{EdgeData, NodeKind, RelationshipKind};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::graph::NodeIdx;
use crate::passes::{GraphPass, PassContext, PassStats};

pub struct DerivedEdgesPass;

impl GraphPass for DerivedEdgesPass {
    fn name(&self) -> &'static str {
        "5.9_derived_edges"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let mut stats = PassStats::default();
        let mut to_add: Vec<(NodeIdx, NodeIdx, RelationshipKind)> = Vec::new();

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

        let push_proj_edge = |list: &mut Vec<(NodeIdx, NodeIdx, RelationshipKind)>,
                                  src_proj: NodeIdx,
                                  dst_proj: NodeIdx,
                                  kind: RelationshipKind| {
            if src_proj == dst_proj {
                return;
            }
            list.push((src_proj, dst_proj, kind));
            if let (Some(&src_role), Some(&dst_role)) =
                (proj_to_role.get(&src_proj), proj_to_role.get(&dst_proj))
                && src_role != dst_role
            {
                list.push((src_role, dst_role, kind));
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
        for nidx in ctx.graph.alive_nodes() {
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
                            to_add.push((owner_ty, e.to, e.kind));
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
                            to_add.push((role_idx, e.to, RelationshipKind::PublishesTo));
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
                            to_add.push((role_idx, e.to, RelationshipKind::SubscribesTo));
                        }
                    }
                    RelationshipKind::Owns
                        if src_kind == NodeKind::Project && dst_kind == NodeKind::Table =>
                    {
                        if let Some(role_idx) = src_role_opt {
                            to_add.push((role_idx, e.to, RelationshipKind::Owns));
                        }
                    }
                    RelationshipKind::UsesDb
                        if src_kind == NodeKind::Project && dst_kind == NodeKind::Database =>
                    {
                        if let Some(role_idx) = src_role_opt {
                            to_add.push((role_idx, e.to, RelationshipKind::UsesDb));
                        }
                    }
                    RelationshipKind::ServiceCall if dst_kind == NodeKind::ExternalService => {
                        if src_kind == NodeKind::Function {
                            to_add.push((e.to, e.from, RelationshipKind::CalledBy));
                        }
                        if let Some(role_idx) = src_role_opt {
                            to_add.push((role_idx, e.to, RelationshipKind::ServiceCall));
                        }
                    }
                    RelationshipKind::ServiceCall
                        if src_kind == NodeKind::Project && dst_kind == NodeKind::Project =>
                    {
                        if let (Some(&sr), Some(&dr)) =
                            (proj_to_role.get(&e.from), proj_to_role.get(&e.to))
                            && sr != dr
                        {
                            to_add.push((sr, dr, RelationshipKind::ServiceCall));
                        }
                    }
                    RelationshipKind::CallsEndpoint => {
                        if let (Some(sp), Some(dp)) =
                            (ctx.graph.owner_project(e.from), ctx.graph.owner_project(e.to))
                        {
                            push_proj_edge(&mut to_add, sp, dp, RelationshipKind::ServiceCall);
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
                            if ctx.graph.node(sr).kind() == NodeKind::TestSuite {
                                to_add.push((sr, dr, RelationshipKind::Tests));
                            } else {
                                to_add.push((sr, dr, RelationshipKind::DependsOn));
                            }
                        }
                    }
                    RelationshipKind::DependsOn
                        if src_kind == NodeKind::Project && dst_kind == NodeKind::Package =>
                    {
                        if let Some(role_idx) = src_role_opt {
                            to_add.push((role_idx, e.to, RelationshipKind::DependsOn));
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

        // 2. Roll up cross-project pub/sub messaging (`Publisher -> Topic <- Subscriber`) into `ServiceCall`.
        for tidx in ctx.graph.collect_kind(NodeKind::Topic) {
            let mut publishers: FxHashSet<NodeIdx> = FxHashSet::default();
            let mut consumers: FxHashSet<NodeIdx> = FxHashSet::default();
            for e in ctx.graph.in_edges(tidx) {
                let owner = if ctx.graph.node(e.from).kind() == NodeKind::Project {
                    Some(e.from)
                } else {
                    ctx.graph.owner_project(e.from)
                };
                let Some(pidx) = owner else {
                    continue;
                };
                match e.kind {
                    RelationshipKind::Publishes | RelationshipKind::PublishesTo => {
                        publishers.insert(pidx);
                    }
                    RelationshipKind::Consumes
                    | RelationshipKind::Subscribes
                    | RelationshipKind::SubscribesTo => {
                        consumers.insert(pidx);
                    }
                    _ => {}
                }
            }
            for &pub_p in &publishers {
                for &sub_p in &consumers {
                    push_proj_edge(&mut to_add, pub_p, sub_p, RelationshipKind::ServiceCall);
                }
            }
        }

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
            let mut role_dbs: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
            for &(from, to, kind) in &to_add {
                if kind == RelationshipKind::DependsOn
                    && matches!(
                        ctx.graph.node(from).kind(),
                        NodeKind::Service
                            | NodeKind::App
                            | NodeKind::Worker
                            | NodeKind::CliTool
                            | NodeKind::Library
                    )
                    && matches!(
                        ctx.graph.node(to).kind(),
                        NodeKind::Service
                            | NodeKind::App
                            | NodeKind::Worker
                            | NodeKind::CliTool
                            | NodeKind::Library
                    )
                {
                    role_deps.entry(from).or_default().push(to);
                } else if kind == RelationshipKind::UsesDb
                    && ctx.graph.node(to).kind() == NodeKind::Database
                {
                    role_dbs.entry(from).or_default().push(to);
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
                        for &db_idx in dbs {
                            to_add.push((role_idx, db_idx, RelationshipKind::UsesDb));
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

            for sink_idx in sinks {
                let sink_kind = ctx.graph.node(sink_idx).kind();
                let mut visited: FxHashSet<NodeIdx> = FxHashSet::default();
                let mut frontier: Vec<(NodeIdx, u8)> = Vec::new();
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
                    if is_direct_link
                        && ctx.graph.node(e.from).kind() == NodeKind::Function
                        && visited.insert(e.from)
                    {
                        to_add.push((sink_idx, e.from, RelationshipKind::TransitivelyCalls));
                        frontier.push((e.from, 1));
                        if let Some(eps) = fn_to_endpoints.get(&e.from) {
                            for &ep in eps {
                                to_add.push((ep, sink_idx, RelationshipKind::AttributedTo));
                            }
                        }
                    }
                }
                if sink_kind == NodeKind::Database
                    && let Some(qs) = db_direct_queries.get(&sink_idx)
                {
                    for &qidx in qs {
                        for qe in ctx.graph.in_edges(qidx) {
                            if qe.kind == RelationshipKind::QueriesDb
                                && ctx.graph.node(qe.from).kind() == NodeKind::Function
                                && visited.insert(qe.from)
                            {
                                to_add.push((sink_idx, qe.from, RelationshipKind::TransitivelyCalls));
                                frontier.push((qe.from, 1));
                                if let Some(eps) = fn_to_endpoints.get(&qe.from) {
                                    for &ep in eps {
                                        to_add.push((ep, sink_idx, RelationshipKind::AttributedTo));
                                    }
                                }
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
                    for e in ctx.graph.in_edges(fn_idx) {
                        if e.kind == RelationshipKind::Calls
                            && ctx.graph.node(e.from).kind() == NodeKind::Function
                            && visited.insert(e.from)
                        {
                            to_add.push((sink_idx, e.from, RelationshipKind::TransitivelyCalls));
                            if let Some(eps) = fn_to_endpoints.get(&e.from) {
                                for &ep in eps {
                                    to_add.push((ep, sink_idx, RelationshipKind::AttributedTo));
                                }
                            }
                            if visited.len() >= MAX_CALLERS_PER_SINK {
                                break;
                            }
                            frontier.push((e.from, depth + 1));
                        }
                    }
                }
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
