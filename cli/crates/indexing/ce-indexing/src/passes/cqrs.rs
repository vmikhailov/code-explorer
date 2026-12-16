//! Stage 5.6a: CQRS `Message` materialization, handler/publisher wiring, and canonical `Topic` edge bridging.

use ce_ontology::{
    CqrsMessageRole, EdgeData, FunctionKind, GraphNode, MessageProps, NodeData, NodeKind,
    RelationshipKind, TypeKind,
};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::graph::{NodeIdx, WorkGraph};
use crate::ids;
use crate::passes::{GraphPass, PassContext, PassStats};

pub struct CqrsPass;

impl GraphPass for CqrsPass {
    fn name(&self) -> &'static str {
        "5.6a_cqrs"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let mut stats = PassStats::default();

        // Pre-index declared non-test types, their methods, function params, and variable bindings.
        let mut declared_types: FxHashMap<String, NodeIdx> = FxHashMap::default();
        let mut type_methods: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
        let mut fn_owner_type: FxHashMap<NodeIdx, NodeIdx> = FxHashMap::default();
        for tidx in ctx.graph.nodes_of_kind(NodeKind::Type) {
            if let NodeData::Type(tp) = ctx.graph.data(tidx)
                && !tp.is_test
            {
                declared_types
                    .entry(ctx.graph.node(tidx).name.clone())
                    .or_insert(tidx);
                let mut methods = Vec::new();
                for e in ctx.graph.out_edges(tidx) {
                    if e.kind == RelationshipKind::HasMethod
                        && matches!(ctx.graph.data(e.to), NodeData::Function(fp) if !fp.is_test)
                    {
                        methods.push(e.to);
                        fn_owner_type.insert(e.to, tidx);
                    }
                }
                if !methods.is_empty() {
                    type_methods.insert(tidx, methods);
                }
            }
        }

        let mut fn_params_by_fn: FxHashMap<NodeIdx, Vec<(u16, String, Option<String>)>> =
            FxHashMap::default();
        for fp in &ctx.scratch.fn_params {
            fn_params_by_fn.entry(fp.function).or_default().push((
                fp.position,
                fp.name.clone(),
                fp.data_type.clone(),
            ));
        }
        for list in fn_params_by_fn.values_mut() {
            list.sort_by_key(|(pos, _, _)| *pos);
        }

        let mut var_bindings: FxHashMap<(NodeIdx, String), String> = FxHashMap::default();
        for vb in &ctx.scratch.var_bindings {
            var_bindings
                .entry((vb.scope, vb.var_name.clone()))
                .or_insert_with(|| vb.type_name.clone());
        }

        // 1. Class-level handlers declared via generic base types (`IRequestHandler<Cmd, Res>`,
        //    `ICommandHandler<Cmd, Res>`, `IIntegrationEventHandler<Evt>`, `IConsumer<Msg>`).
        let mut hints: Vec<(NodeIdx, Vec<String>)> = ctx
            .scratch
            .type_hints
            .iter()
            .map(|(&idx, h)| (idx, h.base_types.clone()))
            .collect();
        hints.sort_by_key(|(idx, _)| idx.0);
        let mut handled_types: FxHashSet<NodeIdx> = FxHashSet::default();

        for (type_idx, bases) in &hints {
            let type_idx = *type_idx;
            if !ctx.graph.is_alive(type_idx) {
                continue;
            }
            let (lang, skip) = match ctx.graph.data(type_idx) {
                NodeData::Type(tp) => (
                    tp.language.as_deref().unwrap_or(""),
                    tp.is_test || matches!(tp.kind, TypeKind::Interface | TypeKind::Annotation),
                ),
                _ => ("", true),
            };
            if skip {
                continue;
            }
            let profile = ctx.semantics.profile_for_language(lang);
            for base_raw in bases {
                if let Some((head, generic_args)) = extract_generic_args(base_raw) {
                    let short_head = clean_type_name(head);
                    if !matches_handler_base(short_head, profile.cqrs_handler_bases) {
                        continue;
                    }
                    let Some(first_arg) = generic_args.first() else {
                        continue;
                    };
                    let short_msg = clean_type_name(first_arg);
                    if short_msg.is_empty() || is_likely_type_param(short_msg, &declared_types) {
                        continue;
                    }

                    let (role, rel) = resolve_message_role(
                        short_head,
                        short_msg,
                        &declared_types,
                        &ctx.scratch.type_hints,
                    );
                    let handler_target =
                        find_primary_handler_method(ctx.graph, type_idx, &type_methods)
                            .unwrap_or(type_idx);
                    emit_message_and_handler(
                        ctx.graph,
                        handler_target,
                        short_msg,
                        role,
                        rel,
                        declared_types.get(short_msg).copied(),
                        &mut stats,
                    );
                    handled_types.insert(type_idx);
                } else {
                    let short_head = clean_type_name(base_raw);
                    if !matches_handler_base(short_head, profile.cqrs_handler_bases) {
                        continue;
                    }
                    let primary_fn =
                        find_primary_handler_method(ctx.graph, type_idx, &type_methods);
                    let type_name = ctx.graph.node(type_idx).name.as_str();
                    let msg_from_param = primary_fn
                        .and_then(|f| fn_params_by_fn.get(&f))
                        .and_then(|ps| extract_param_message_type(ps, &declared_types));
                    let short_msg = msg_from_param.or_else(|| {
                        let stripped = strip_handler_suffix(type_name)?;
                        declared_types
                            .contains_key(stripped)
                            .then(|| stripped.to_owned())
                    });
                    if let Some(msg) = short_msg
                        && !is_likely_type_param(&msg, &declared_types)
                    {
                        let (role, rel) = resolve_message_role(
                            short_head,
                            &msg,
                            &declared_types,
                            &ctx.scratch.type_hints,
                        );
                        emit_message_and_handler(
                            ctx.graph,
                            primary_fn.unwrap_or(type_idx),
                            &msg,
                            role,
                            rel,
                            declared_types.get(&msg).copied(),
                            &mut stats,
                        );
                        handled_types.insert(type_idx);
                    }
                }
            }
        }

        // 2. Class-level CQRS handler annotations (e.g. `@CommandHandler`, `@QueryHandler`, `@EventsHandler`).
        let all_types = ctx.graph.collect_kind(NodeKind::Type);
        for type_idx in all_types {
            if handled_types.contains(&type_idx) {
                continue;
            }
            let (lang, attrs, type_name) = match ctx.graph.data(type_idx) {
                NodeData::Type(tp)
                    if !tp.is_test
                        && !tp.attributes.is_empty()
                        && !matches!(tp.kind, TypeKind::Interface | TypeKind::Annotation) =>
                {
                    (
                        tp.language.as_deref().unwrap_or("").to_owned(),
                        tp.attributes.clone(),
                        ctx.graph.node(type_idx).name.clone(),
                    )
                }
                _ => continue,
            };
            let profile = ctx.semantics.profile_for_language(&lang);
            let matched_attr = attrs.iter().find_map(|a| {
                let short = clean_type_name(a);
                matches_handler_base(short, profile.cqrs_handler_bases).then_some(short)
            });
            let Some(attr_short) = matched_attr else {
                continue;
            };
            let primary_fn = find_primary_handler_method(ctx.graph, type_idx, &type_methods);
            let msg_from_param = primary_fn
                .and_then(|f| fn_params_by_fn.get(&f))
                .and_then(|ps| extract_param_message_type(ps, &declared_types));
            let msg_name = msg_from_param.or_else(|| {
                let stripped = strip_handler_suffix(&type_name)?;
                declared_types
                    .contains_key(stripped)
                    .then(|| stripped.to_owned())
            });
            if let Some(short_msg) = msg_name
                && !is_likely_type_param(&short_msg, &declared_types)
            {
                let (role, rel) = resolve_message_role(
                    attr_short,
                    &short_msg,
                    &declared_types,
                    &ctx.scratch.type_hints,
                );
                let target = primary_fn.unwrap_or(type_idx);
                emit_message_and_handler(
                    ctx.graph,
                    target,
                    &short_msg,
                    role,
                    rel,
                    declared_types.get(&short_msg).copied(),
                    &mut stats,
                );
                handled_types.insert(type_idx);
            }
        }

        // 2b. Convention `*Handler` classes/structs (e.g. Go `AvailableHoursHandler.Handle(ctx, AvailableHoursQuery)`)
        //     with a standard handler method taking a CQRS message parameter.
        let convention_types = ctx.graph.collect_kind(NodeKind::Type);
        for type_idx in convention_types {
            if handled_types.contains(&type_idx) {
                continue;
            }
            let (skip, type_name) = match ctx.graph.data(type_idx) {
                NodeData::Type(tp) => (
                    tp.is_test || matches!(tp.kind, TypeKind::Interface | TypeKind::Annotation),
                    ctx.graph.node(type_idx).name.clone(),
                ),
                _ => (true, String::new()),
            };
            if skip || strip_handler_suffix(&type_name).is_none() {
                continue;
            }
            let Some(primary_fn) = find_standard_handler_method(ctx.graph, type_idx, &type_methods)
            else {
                continue;
            };
            let Some(params) = fn_params_by_fn.get(&primary_fn) else {
                continue;
            };
            let Some(short_msg) = extract_param_message_type(params, &declared_types) else {
                continue;
            };
            if is_likely_type_param(&short_msg, &declared_types)
                || classify_role_from_tokens(&short_msg).is_none()
            {
                continue;
            }
            let (role, rel) = resolve_message_role(
                &type_name,
                &short_msg,
                &declared_types,
                &ctx.scratch.type_hints,
            );
            emit_message_and_handler(
                ctx.graph,
                primary_fn,
                &short_msg,
                role,
                rel,
                declared_types.get(&short_msg).copied(),
                &mut stats,
            );
            handled_types.insert(type_idx);
        }

        // 3. Method-level CQRS handler annotations (e.g. `@CommandHandler`, `@QueryHandler`, `@EventHandler`, `@EventSourcingHandler`).
        let all_fns = ctx.graph.collect_kind(NodeKind::Function);
        for fn_idx in all_fns {
            let (lang, attrs) = match ctx.graph.data(fn_idx) {
                NodeData::Function(fp) if !fp.is_test && !fp.attributes.is_empty() => (
                    fp.language.as_deref().unwrap_or("").to_owned(),
                    fp.attributes.clone(),
                ),
                _ => continue,
            };
            let Some(params) = fn_params_by_fn.get(&fn_idx) else {
                continue;
            };
            let Some(short_msg) = extract_param_message_type(params, &declared_types) else {
                continue;
            };
            if is_likely_type_param(&short_msg, &declared_types) {
                continue;
            }
            let profile = ctx.semantics.profile_for_language(&lang);
            let matched_attr = attrs.iter().find_map(|a| {
                let short = clean_type_name(a);
                let by_profile = matches_handler_base(short, profile.cqrs_handler_bases);
                let by_suffix = is_handler_suffix_with_known_msg(short, &short_msg);
                (by_profile || by_suffix).then_some(short)
            });
            let Some(attr_short) = matched_attr else {
                continue;
            };
            let (role, rel) = resolve_message_role(
                attr_short,
                &short_msg,
                &declared_types,
                &ctx.scratch.type_hints,
            );
            emit_message_and_handler(
                ctx.graph,
                fn_idx,
                &short_msg,
                role,
                rel,
                declared_types.get(&short_msg).copied(),
                &mut stats,
            );
        }

        // 4. Publishers dispatching known `Message` types via `cqrs_publish_methods`
        //    (supporting generic calls `Publish<T>`, direct instantiations, and typed vars/params).
        let mut known_msgs: Vec<(String, NodeIdx)> = ctx
            .graph
            .nodes_of_kind(NodeKind::Message)
            .map(|i| (ctx.graph.node(i).name.clone(), i))
            .collect();
        known_msgs.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));

        if !known_msgs.is_empty() {
            let msg_by_name: FxHashMap<&str, NodeIdx> = known_msgs
                .iter()
                .map(|(n, idx)| (n.as_str(), *idx))
                .collect();

            let mut pub_edges: Vec<(NodeIdx, NodeIdx)> = Vec::new();
            for cs in &ctx.scratch.call_slices {
                if cs.arg_index > 1 || !ctx.graph.is_alive(cs.caller) {
                    continue;
                }
                let (lang, is_test) = match ctx.graph.data(cs.caller) {
                    NodeData::Function(fp) => (fp.language.as_deref().unwrap_or(""), fp.is_test),
                    _ => ("", false),
                };
                if is_test {
                    continue;
                }
                let profile = ctx.semantics.profile_for_language(lang);
                let (callee_base, callee_generics) = match extract_generic_args(&cs.callee_name) {
                    Some((h, g)) => (h.trim(), Some(g)),
                    None => (cs.callee_name.trim(), None),
                };
                let callee_leaf = callee_base.rsplit(['.', ':']).next().unwrap_or(callee_base).trim();
                let is_bus_execute = is_bus_execute_call(callee_leaf, cs.receiver.as_deref());
                if !is_bus_execute
                    && !profile
                        .cqrs_publish_methods
                        .iter()
                        .any(|m| m.eq_ignore_ascii_case(callee_leaf))
                {
                    continue;
                }

                let mut matched_any = false;
                if let Some(ref gargs) = callee_generics {
                    for g in gargs {
                        let clean_g = clean_type_name(g);
                        if let Some(&msg_idx) = msg_by_name.get(clean_g) {
                            pub_edges.push((cs.caller, msg_idx));
                            matched_any = true;
                        }
                    }
                }

                if !matched_any {
                    for (mname, msg_idx) in &known_msgs {
                        if contains_word(&cs.raw_expr, mname) {
                            pub_edges.push((cs.caller, *msg_idx));
                            matched_any = true;
                        }
                    }
                }

                if !matched_any && cs.arg_index == 0 {
                    let arg_ident = cs.raw_expr.trim().trim_start_matches('&').trim();
                    let arg_tail = arg_ident.rsplit(['.', ':']).next().unwrap_or(arg_ident);
                    let resolved_ty = resolve_arg_type(
                        ctx.graph,
                        cs.caller,
                        arg_ident,
                        arg_tail,
                        &fn_params_by_fn,
                        &var_bindings,
                        &fn_owner_type,
                    );
                    if let Some(raw_ty) = resolved_ty {
                        for cand in collect_type_candidates(raw_ty) {
                            if let Some(&msg_idx) = msg_by_name.get(cand) {
                                pub_edges.push((cs.caller, msg_idx));
                                matched_any = true;
                            }
                        }
                    }
                    // Fallback: match message types instantiated directly within the publishing function
                    // (e.g. `var req = new IdentifiedCommand<CancelOrderCommand, bool>(...); mediator.Send(req);`).
                    if !matched_any {
                        for e in ctx.graph.out_edges(cs.caller) {
                            if e.kind == RelationshipKind::Instantiates {
                                let tname = ctx.graph.node(e.to).name.as_str();
                                if let Some(&msg_idx) = msg_by_name.get(tname) {
                                    pub_edges.push((cs.caller, msg_idx));
                                }
                            }
                        }
                    }
                }
            }

            let mut dispatched_calls: Vec<(NodeIdx, NodeIdx)> = Vec::new();
            for (caller, msg_idx) in pub_edges {
                if ctx
                    .graph
                    .add_edge(caller, msg_idx, RelationshipKind::PublishesTo, EdgeData::None)
                    .is_some()
                {
                    stats.edges_added += 1;
                }
                let is_sync_dispatch = matches!(
                    ctx.graph.data(msg_idx),
                    NodeData::Message(mp)
                        if matches!(
                            mp.role,
                            Some(CqrsMessageRole::Command | CqrsMessageRole::Query)
                        )
                );
                if is_sync_dispatch {
                    for me in ctx.graph.out_edges(msg_idx) {
                        if me.kind == RelationshipKind::Triggers
                            && ctx.graph.node(me.to).kind() == NodeKind::Function
                            && me.to != caller
                        {
                            dispatched_calls.push((caller, me.to));
                        }
                    }
                }
            }
            for (caller, handler_fn) in dispatched_calls {
                if ctx
                    .graph
                    .add_edge(caller, handler_fn, RelationshipKind::Calls, EdgeData::None)
                    .is_some()
                {
                    stats.edges_added += 1;
                }
            }
        }

        // 5. Normalize `Topic` broker edges (`Publishes`/`Produces` -> `PublishesTo`,
        // 5. Bridge messaging topic edges (`Publishes`/`Produces` -> `PublishesTo`,
        //    `Consumes`/`Subscribes` -> `SubscribesTo`) and propagate `PublishesTo` across
        //    1-2 hop thin publisher / transactional outbox wrappers so domain/API handlers that
        //    instantiate an event and pass it to an outbox/event-service wrapper are linked to
        //    the canonical `Topic` & `Message`.
        bridge_topic_edges(ctx.graph, &mut stats);
        propagate_wrapper_publishes(ctx.graph, &ctx.scratch.type_hints, &mut stats);

        stats
    }
}

fn emit_message_and_handler(
    graph: &mut WorkGraph,
    handler_target: NodeIdx,
    short_msg: &str,
    role: CqrsMessageRole,
    rel: RelationshipKind,
    msg_type_idx: Option<NodeIdx>,
    stats: &mut PassStats,
) {
    let owner_src = msg_type_idx.unwrap_or(handler_target);
    let src_file = graph.owner_file(owner_src).or_else(|| graph.owner_file(handler_target));
    let src_proj = graph
        .owner_project(owner_src)
        .or_else(|| graph.owner_project(handler_target));
    let src_fp = graph
        .node(owner_src)
        .file_path
        .clone()
        .or_else(|| graph.node(handler_target).file_path.clone());
    let mut mnode = GraphNode::new(
        ids::message_id(short_msg),
        short_msg,
        NodeData::Message(MessageProps {
            role: Some(role),
            type_name: Some(short_msg.to_owned()),
        }),
    );
    mnode.file_path = src_fp;
    let (msg_idx, inserted) = graph.add_node_or_get(mnode);
    if inserted {
        graph.set_owner(msg_idx, src_file, src_proj, 0);
        stats.nodes_added += 1;
    }
    if let Some(ss) = graph.get_by_id(ids::SEMANTIC_STRUCT_ID)
        && graph
            .add_edge(ss, msg_idx, RelationshipKind::Contains, EdgeData::None)
            .is_some()
    {
        stats.edges_added += 1;
    }
    if let Some(fidx) = src_file
        && graph
            .add_edge(msg_idx, fidx, RelationshipKind::DeclaredIn, EdgeData::None)
            .is_some()
    {
        stats.edges_added += 1;
    }
    if graph.add_edge(handler_target, msg_idx, rel, EdgeData::None).is_some() {
        stats.edges_added += 1;
    }
    if graph
        .add_edge(msg_idx, handler_target, RelationshipKind::Triggers, EdgeData::None)
        .is_some()
    {
        stats.edges_added += 1;
    }
    if let Some(mtype) = msg_type_idx
        && graph
            .add_edge(msg_idx, mtype, RelationshipKind::ImplementedBy, EdgeData::None)
            .is_some()
    {
        stats.edges_added += 1;
    }
}

fn bridge_topic_edges(graph: &mut WorkGraph, stats: &mut PassStats) {
    let topics = graph.collect_kind(NodeKind::Topic);
    let mut to_add: Vec<(NodeIdx, NodeIdx, RelationshipKind)> = Vec::new();
    for tidx in topics {
        for e in graph.in_edges(tidx) {
            if is_test_node(graph, e.from) {
                continue;
            }
            match e.kind {
                RelationshipKind::Publishes | RelationshipKind::Produces => {
                    to_add.push((e.from, tidx, RelationshipKind::PublishesTo));
                }
                RelationshipKind::Consumes | RelationshipKind::Subscribes => {
                    to_add.push((e.from, tidx, RelationshipKind::SubscribesTo));
                }
                _ => {}
            }
        }
    }
    for (from, to, kind) in to_add {
        if graph.add_edge(from, to, kind, EdgeData::None).is_some() {
            stats.edges_added += 1;
        }
    }
}

/// Propagates `PUBLISHES_TO` across 1-2 hop thin publisher / transactional outbox wrappers.
///
/// When a non-test `Function` `F`:
/// 1. Instantiates a known integration/domain event `Type` `E` (either already registered as a
///    `Message` or implementing an event base type / matching an existing `Topic`), AND
/// 2. Calls (within 1-2 `CALLS` hops, including through interface implementations) a wrapper
///    method whose owning type or call chain publishes to a `Topic` / event bus,
///
/// we link `F -[:PUBLISHES_TO]-> Topic(E)` (reusing any existing `Topic` node for `E` so
/// publishers and subscribers converge on the exact same `Topic`).
fn propagate_wrapper_publishes(
    graph: &mut WorkGraph,
    type_hints: &FxHashMap<NodeIdx, crate::graph::scratch::TypeScratchHints>,
    stats: &mut PassStats,
) {
    // 1. Index existing Topic nodes by lowercase name so we reuse subscriber topics verbatim.
    let mut topic_by_name: FxHashMap<String, NodeIdx> = FxHashMap::default();
    for tidx in graph.nodes_of_kind(NodeKind::Topic) {
        topic_by_name
            .entry(graph.node(tidx).name.to_ascii_lowercase())
            .or_insert(tidx);
    }

    // 2. Index existing Message nodes by lowercase name and collect known event Type indices.
    let mut message_by_name: FxHashMap<String, NodeIdx> = FxHashMap::default();
    let mut event_types: FxHashMap<NodeIdx, String> = FxHashMap::default();
    for midx in graph.nodes_of_kind(NodeKind::Message) {
        let mname = graph.node(midx).name.clone();
        let low = mname.to_ascii_lowercase();
        message_by_name.entry(low).or_insert(midx);
        let is_event = matches!(
            graph.data(midx),
            NodeData::Message(mp) if mp.role == Some(CqrsMessageRole::Event)
        ) || ce_semantics::typed_bridge::is_event_type_name(&mname);
        if is_event {
            for e in graph.out_edges(midx) {
                if e.kind == RelationshipKind::ImplementedBy
                    && graph.node(e.to).kind() == NodeKind::Type
                {
                    event_types.insert(e.to, mname.clone());
                }
            }
        }
    }
    for tidx in graph.nodes_of_kind(NodeKind::Type) {
        if event_types.contains_key(&tidx) || is_test_node(graph, tidx) {
            continue;
        }
        let tname = &graph.node(tidx).name;
        let has_event_base = type_hints.get(&tidx).is_some_and(|h| {
            h.base_types
                .iter()
                .any(|b| ce_semantics::typed_bridge::is_event_base_type_name(clean_type_name(b)))
        });
        let matches_topic = topic_by_name.contains_key(&tname.to_ascii_lowercase());
        if has_event_base || matches_topic {
            event_types.insert(tidx, tname.clone());
        }
    }
    if event_types.is_empty() {
        return;
    }

    // 3. Identify publisher / outbox wrapper functions:
    //    - Any function that directly has `PublishesTo` / `Publishes` / `Produces`
    //    - Any method on a Type that contains a direct publisher method (covers outbox classes
    //      like `AddAndSaveEventAsync` + `PublishEventsThroughEventBusAsync` on the same service)
    //    - Any interface method implemented by a publisher Type (via `Implements`)
    //    - Plus 1-hop callers of those wrapper functions whose name signals event publishing/saving
    let mut publisher_types: FxHashSet<NodeIdx> = FxHashSet::default();
    let mut publisher_fns: FxHashSet<NodeIdx> = FxHashSet::default();
    for fidx in graph.nodes_of_kind(NodeKind::Function) {
        if is_test_node(graph, fidx) {
            continue;
        }
        let direct_pub = graph.out_edges(fidx).any(|e| {
            matches!(
                e.kind,
                RelationshipKind::PublishesTo
                    | RelationshipKind::Publishes
                    | RelationshipKind::Produces
            ) && matches!(
                graph.node(e.to).kind(),
                NodeKind::Topic | NodeKind::Message
            )
        });
        if direct_pub {
            publisher_fns.insert(fidx);
            for e in graph.in_edges(fidx) {
                if e.kind == RelationshipKind::HasMethod
                    && graph.node(e.from).kind() == NodeKind::Type
                {
                    publisher_types.insert(e.from);
                }
            }
        }
    }
    if publisher_fns.is_empty() {
        return;
    }

    // Expand publisher_fns 1 step through interface methods (`impl_type -[:IMPLEMENTS]-> iface`
    // where `iface` declares a same-named method) and 1 step to direct callers (e.g. an outbox
    // service `PublishEventsThroughEventBusAsync` calling `IEventBus.PublishAsync`).
    let mut iface_pub_fns: Vec<NodeIdx> = Vec::new();
    for &pfn in &publisher_fns {
        let pfn_name = graph.node(pfn).name.as_str();
        for e_owner in graph.in_edges(pfn) {
            if e_owner.kind == RelationshipKind::HasMethod
                && graph.node(e_owner.from).kind() == NodeKind::Type
            {
                for e_impl in graph.out_edges(e_owner.from) {
                    if e_impl.kind == RelationshipKind::Implements
                        && graph.node(e_impl.to).kind() == NodeKind::Type
                    {
                        for e_im in graph.out_edges(e_impl.to) {
                            if e_im.kind == RelationshipKind::HasMethod
                                && graph.node(e_im.to).kind() == NodeKind::Function
                                && graph.node(e_im.to).name.eq_ignore_ascii_case(pfn_name)
                            {
                                iface_pub_fns.push(e_im.to);
                            }
                        }
                    }
                }
            }
        }
    }
    for f in iface_pub_fns {
        publisher_fns.insert(f);
    }

    let mut wrapper_callers: Vec<NodeIdx> = Vec::new();
    for &pfn in &publisher_fns {
        for e_in in graph.in_edges(pfn) {
            if e_in.kind == RelationshipKind::Calls
                && graph.node(e_in.from).kind() == NodeKind::Function
                && !is_test_node(graph, e_in.from)
                && ce_semantics::typed_bridge::is_event_publisher_wrapper_method(
                    &graph.node(e_in.from).name,
                )
            {
                wrapper_callers.push(e_in.from);
            }
        }
    }
    for wfn in wrapper_callers {
        publisher_fns.insert(wfn);
        for e in graph.in_edges(wfn) {
            if e.kind == RelationshipKind::HasMethod
                && graph.node(e.from).kind() == NodeKind::Type
            {
                publisher_types.insert(e.from);
            }
        }
    }

    // Include interfaces implemented by publisher types (`impl_type -[:IMPLEMENTS]-> iface`).
    let impl_types: Vec<NodeIdx> = publisher_types.iter().copied().collect();
    for tidx in impl_types {
        for e in graph.out_edges(tidx) {
            if e.kind == RelationshipKind::Implements
                && graph.node(e.to).kind() == NodeKind::Type
            {
                publisher_types.insert(e.to);
            }
        }
    }
    for &tidx in &publisher_types {
        for e in graph.out_edges(tidx) {
            if e.kind == RelationshipKind::HasMethod
                && graph.node(e.to).kind() == NodeKind::Function
                && ce_semantics::typed_bridge::is_event_publisher_wrapper_method(
                    &graph.node(e.to).name,
                )
            {
                publisher_fns.insert(e.to);
            }
        }
    }

    // 4. For each non-test function `F` that instantiates an event type `E` and calls a
    //    `publisher_fn` within 1-2 `CALLS` hops, emit `F -[:PUBLISHES_TO]-> Topic(E)`.
    let mut additions: Vec<(NodeIdx, String, Option<NodeIdx>)> = Vec::new();
    for fidx in graph.nodes_of_kind(NodeKind::Function) {
        if is_test_node(graph, fidx) || publisher_fns.contains(&fidx) {
            continue;
        }
        let mut inst_events: Vec<(NodeIdx, String)> = Vec::new();
        for e in graph.out_edges(fidx) {
            if e.kind == RelationshipKind::Instantiates
                && let Some(ev_name) = event_types.get(&e.to)
            {
                inst_events.push((e.to, ev_name.clone()));
            }
        }
        if inst_events.is_empty() {
            continue;
        }

        // Check 1-hop or 2-hop `CALLS` reachability into `publisher_fns`.
        let mut reaches_pub = false;
        'hop: for e1 in graph.out_edges(fidx) {
            if e1.kind != RelationshipKind::Calls {
                continue;
            }
            if publisher_fns.contains(&e1.to) {
                reaches_pub = true;
                break;
            }
            if graph.node(e1.to).kind() == NodeKind::Function {
                for e2 in graph.out_edges(e1.to) {
                    if e2.kind == RelationshipKind::Calls && publisher_fns.contains(&e2.to) {
                        reaches_pub = true;
                        break 'hop;
                    }
                }
            }
        }
        if !reaches_pub {
            continue;
        }
        for (_, ev_name) in inst_events {
            let msg_idx = message_by_name.get(&ev_name.to_ascii_lowercase()).copied();
            additions.push((fidx, ev_name, msg_idx));
        }
    }

    let sem_struct = graph.get_by_id(ids::SEMANTIC_STRUCT_ID);
    for (fidx, ev_name, msg_idx) in additions {
        let low = ev_name.to_ascii_lowercase();
        let topic_idx = if let Some(&existing) = topic_by_name.get(&low) {
            existing
        } else {
            let mut tnode = GraphNode::new(
                ids::topic_id(&ev_name),
                ev_name.clone(),
                NodeData::Topic(ce_ontology::TopicProps::default()),
            );
            tnode.file_path = graph.node(fidx).file_path.clone();
            let (tidx, inserted) = graph.add_node_or_get(tnode);
            if inserted {
                graph.set_owner(tidx, graph.owner_file(fidx), graph.owner_project(fidx), 0);
                stats.nodes_added += 1;
                if let Some(ss) = sem_struct
                    && graph
                        .add_edge(ss, tidx, RelationshipKind::Contains, EdgeData::None)
                        .is_some()
                {
                    stats.edges_added += 1;
                }
            }
            topic_by_name.insert(low, tidx);
            tidx
        };
        if graph
            .add_edge(fidx, topic_idx, RelationshipKind::PublishesTo, EdgeData::None)
            .is_some()
        {
            stats.edges_added += 1;
        }
        if let Some(midx) = msg_idx
            && graph
                .add_edge(fidx, midx, RelationshipKind::Publishes, EdgeData::None)
                .is_some()
        {
            stats.edges_added += 1;
        }
    }
}

fn is_test_node(graph: &WorkGraph, idx: NodeIdx) -> bool {
    match graph.data(idx) {
        NodeData::Function(fp) | NodeData::Test(fp) => fp.is_test,
        NodeData::Type(tp) => tp.is_test,
        NodeData::File(f) => f.is_test,
        NodeData::Project(p) => p.is_test,
        _ => false,
    }
}

fn matches_handler_base(short_head: &str, handler_bases: &[&str]) -> bool {
    if short_head.is_empty() {
        return false;
    }
    let head_len = short_head.len();
    for &base in handler_bases {
        if short_head.eq_ignore_ascii_case(base) {
            return true;
        }
        // Only strip leading `I` for `*Handler` interfaces (keeps `IConsumer` distinct from
        // generic callback interfaces like `java.util.function.Consumer<T>`).
        let stem = base
            .strip_prefix('I')
            .filter(|s| {
                s.starts_with(|c: char| c.is_ascii_uppercase())
                    && s.ends_with("Handler")
            })
            .unwrap_or(base);
        if head_len >= stem.len()
            && short_head.is_char_boundary(head_len - stem.len())
            && short_head[head_len - stem.len()..].eq_ignore_ascii_case(stem)
        {
            return true;
        }
    }
    false
}

fn extract_generic_args(raw: &str) -> Option<(&str, Vec<&str>)> {
    let lt = raw.find('<')?;
    let head = raw[..lt].trim();
    let bytes = raw.as_bytes();
    let mut depth: u32 = 0;
    let mut close_idx = None;
    let mut arg_start = lt + 1;
    let mut args = Vec::new();

    for (i, &b) in bytes.iter().enumerate().skip(lt) {
        match b {
            b'<' => depth += 1,
            b'>' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let seg = raw[arg_start..i].trim();
                    if !seg.is_empty() {
                        args.push(seg);
                    }
                    close_idx = Some(i);
                    break;
                }
            }
            b',' if depth == 1 => {
                let seg = raw[arg_start..i].trim();
                if !seg.is_empty() {
                    args.push(seg);
                }
                arg_start = i + 1;
            }
            _ => {}
        }
    }

    close_idx?;
    (!args.is_empty()).then_some((head, args))
}

fn clean_type_name(raw: &str) -> &str {
    let trimmed = raw
        .trim()
        .trim_start_matches(['*', '&', '@'])
        .trim_end_matches('?')
        .trim();
    let without_gen = match trimmed.find(['<', '(']) {
        Some(lt) => trimmed[..lt].trim(),
        None => trimmed,
    };
    without_gen
        .rsplit(['.', ':', '\\'])
        .next()
        .unwrap_or(without_gen)
        .trim()
}

fn is_likely_type_param(name: &str, declared_types: &FxHashMap<String, NodeIdx>) -> bool {
    if declared_types.contains_key(name) {
        return false;
    }
    if name.eq_ignore_ascii_case("object")
        || name.eq_ignore_ascii_case("any")
        || name.eq_ignore_ascii_case("string")
    {
        return true;
    }
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(c0), None) => c0.is_ascii_uppercase(),
        (Some('T'), Some(c1)) => c1.is_ascii_uppercase(),
        _ => false,
    }
}

fn strip_handler_suffix(name: &str) -> Option<&str> {
    let stem = name.strip_suffix("Handler")?;
    (!stem.is_empty()).then_some(stem)
}

fn find_standard_handler_method(
    graph: &WorkGraph,
    type_idx: NodeIdx,
    type_methods: &FxHashMap<NodeIdx, Vec<NodeIdx>>,
) -> Option<NodeIdx> {
    let methods = type_methods.get(&type_idx)?;
    for &m in methods {
        let name = graph.node(m).name.as_str();
        let short = name.rsplit('.').next().unwrap_or(name);
        let low = short.to_ascii_lowercase();
        let stem = low.strip_suffix("async").unwrap_or(&low);
        if matches!(stem, "handle" | "execute" | "consume" | "__invoke") {
            return Some(m);
        }
    }
    None
}

fn find_primary_handler_method(
    graph: &WorkGraph,
    type_idx: NodeIdx,
    type_methods: &FxHashMap<NodeIdx, Vec<NodeIdx>>,
) -> Option<NodeIdx> {
    let methods = type_methods.get(&type_idx)?;
    for &m in methods {
        let name = graph.node(m).name.as_str();
        let short = name.rsplit('.').next().unwrap_or(name);
        let low = short.to_ascii_lowercase();
        let stem = low.strip_suffix("async").unwrap_or(&low);
        if matches!(stem, "handle" | "execute" | "consume" | "__invoke") {
            return Some(m);
        }
    }
    let non_ctors: Vec<NodeIdx> = methods
        .iter()
        .copied()
        .filter(|&m| matches!(graph.data(m), NodeData::Function(fp) if fp.kind != FunctionKind::Constructor))
        .collect();
    (non_ctors.len() == 1).then(|| non_ctors[0])
}

fn extract_param_message_type(
    params: &[(u16, String, Option<String>)],
    declared_types: &FxHashMap<String, NodeIdx>,
) -> Option<String> {
    for (_, _, dt_opt) in params {
        let Some(raw_dt) = dt_opt.as_deref() else {
            continue;
        };
        let outer = clean_type_name(raw_dt);
        if outer.is_empty() {
            continue;
        }
        let low = outer.to_ascii_lowercase();
        if low.ends_with("context")
            && let Some((_, inner_args)) = extract_generic_args(raw_dt)
            && let Some(first_inner) = inner_args.first()
        {
            let inner = clean_type_name(first_inner);
            if !inner.is_empty() && !is_likely_type_param(inner, declared_types) {
                return Some(inner.to_owned());
            }
        }
        if low.ends_with("token") || low.ends_with("context") {
            continue;
        }
        if declared_types.contains_key(outer)
            || outer.starts_with(|c: char| c.is_ascii_uppercase())
        {
            return Some(outer.to_owned());
        }
    }
    None
}

type FnParamEntry = (u16, String, Option<String>);

fn resolve_arg_type<'a>(
    graph: &WorkGraph,
    caller: NodeIdx,
    ident: &str,
    tail: &str,
    fn_params: &'a FxHashMap<NodeIdx, Vec<FnParamEntry>>,
    var_bindings: &'a FxHashMap<(NodeIdx, String), String>,
    fn_owner_type: &FxHashMap<NodeIdx, NodeIdx>,
) -> Option<&'a str> {
    if let Some(params) = fn_params.get(&caller) {
        for (_, pname, dt) in params {
            if (pname == ident || pname == tail)
                && let Some(ty) = dt.as_deref()
            {
                return Some(ty);
            }
        }
    }
    if let Some(ty) = var_bindings
        .get(&(caller, ident.to_owned()))
        .or_else(|| var_bindings.get(&(caller, tail.to_owned())))
    {
        return Some(ty.as_str());
    }
    if let Some(&owner_type) = fn_owner_type.get(&caller)
        && let Some(ty) = var_bindings
            .get(&(owner_type, ident.to_owned()))
            .or_else(|| var_bindings.get(&(owner_type, tail.to_owned())))
    {
        return Some(ty.as_str());
    }
    if let Some(owner_file) = graph.owner_file(caller)
        && let Some(ty) = var_bindings
            .get(&(owner_file, ident.to_owned()))
            .or_else(|| var_bindings.get(&(owner_file, tail.to_owned())))
    {
        return Some(ty.as_str());
    }
    None
}

fn collect_type_candidates(raw_ty: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let outer = clean_type_name(raw_ty);
    if !outer.is_empty() {
        out.push(outer);
    }
    if let Some((_, gargs)) = extract_generic_args(raw_ty) {
        for g in gargs {
            let clean = clean_type_name(g);
            if !clean.is_empty() && !out.contains(&clean) {
                out.push(clean);
            }
        }
    }
    out
}

fn contains_word(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let mut offset = 0;
    while let Some(pos) = haystack[offset..].find(needle) {
        let start = offset + pos;
        let end = start + needle.len();
        let left_ok = start == 0 || !is_ident_byte(bytes[start - 1]);
        let right_ok = end == bytes.len() || !is_ident_byte(bytes[end]);
        if left_ok && right_ok {
            return true;
        }
        offset = start + 1;
    }
    false
}

#[inline]
fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn resolve_message_role(
    handler_head: &str,
    msg_name: &str,
    declared_types: &FxHashMap<String, NodeIdx>,
    type_hints: &FxHashMap<NodeIdx, crate::graph::scratch::TypeScratchHints>,
) -> (CqrsMessageRole, RelationshipKind) {
    if let Some(role_pair) = classify_role_from_tokens(handler_head) {
        return role_pair;
    }
    if let Some(&msg_tidx) = declared_types.get(msg_name)
        && let Some(hint) = type_hints.get(&msg_tidx)
    {
        for bt in &hint.base_types {
            if let Some(role_pair) = classify_role_from_tokens(bt) {
                return role_pair;
            }
        }
    }
    classify_message_role(msg_name)
}

fn is_handler_suffix_with_known_msg(short_attr: &str, short_msg: &str) -> bool {
    short_attr.ends_with("Handler") && classify_role_from_tokens(short_msg).is_some()
}

fn is_bus_receiver_name(receiver: &str) -> bool {
    let low = receiver.to_ascii_lowercase();
    low.contains("bus") || low.contains("mediator") || low.contains("dispatcher")
}

fn is_bus_execute_call(callee_leaf: &str, receiver: Option<&str>) -> bool {
    callee_leaf.eq_ignore_ascii_case("execute") && receiver.is_some_and(is_bus_receiver_name)
}

fn split_ident_words(ident: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = ident.chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        if !ch.is_ascii_alphanumeric() {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
            continue;
        }
        let prev_lower_or_digit = i > 0 && (chars[i - 1].is_ascii_lowercase() || chars[i - 1].is_ascii_digit());
        let next_lower = i + 1 < chars.len() && chars[i + 1].is_ascii_lowercase();
        let prev_upper = i > 0 && chars[i - 1].is_ascii_uppercase();
        if !cur.is_empty() && ch.is_ascii_uppercase() && (prev_lower_or_digit || (prev_upper && next_lower)) {
            words.push(std::mem::take(&mut cur));
        }
        cur.push(ch.to_ascii_lowercase());
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

fn role_and_rel_from_cqrs_role(role: CqrsMessageRole) -> (CqrsMessageRole, RelationshipKind) {
    match role {
        CqrsMessageRole::Query => (CqrsMessageRole::Query, RelationshipKind::HandlesQuery),
        CqrsMessageRole::Command => (CqrsMessageRole::Command, RelationshipKind::HandlesCommand),
        CqrsMessageRole::Event => (CqrsMessageRole::Event, RelationshipKind::HandlesEvent),
    }
}

fn classify_role_from_tokens(token: &str) -> Option<(CqrsMessageRole, RelationshipKind)> {
    let words = split_ident_words(token);
    ce_semantics::lexicon::classify_cqrs_role_tokens(words.iter().map(String::as_str))
        .map(role_and_rel_from_cqrs_role)
}

fn classify_message_role(name: &str) -> (CqrsMessageRole, RelationshipKind) {
    let words = split_ident_words(name);
    words
        .last()
        .and_then(|last| ce_semantics::lexicon::classify_cqrs_role_token(last))
        .map(role_and_rel_from_cqrs_role)
        .unwrap_or((CqrsMessageRole::Command, RelationshipKind::Handles))
}

#[cfg(test)]
mod tests {
    use ce_ontology::{
        CallLiteralRole, EdgeData, FunctionKind, FunctionProps, GraphNode, NodeData, NodeKind,
        RelationshipKind, TopicProps, TypeKind, TypeProps,
    };
    use ce_parser_sdk::ParserRegistry;

    use super::*;
    use crate::graph::scratch::{
        AnalysisScratch, CallSliceSignal, FnParamSignal, TypeScratchHints, VarBinding,
    };
    use crate::graph::WorkGraph;
    use crate::options::IndexOptions;
    use crate::semantics::SemanticsRegistry;

    fn run_pass(graph: &mut WorkGraph, scratch: &mut AnalysisScratch) -> PassStats {
        let parsers = ParserRegistry::new();
        let semantics = SemanticsRegistry::new();
        let options = IndexOptions::new(".", "test.db");
        let mut ctx = PassContext {
            graph,
            scratch,
            parsers: &parsers,
            semantics: &semantics,
            options: &options,
        };
        CqrsPass.run(&mut ctx)
    }

    #[test]
    fn handles_nested_generics_multi_interfaces_and_filters_type_params() {
        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();

        let (cmd_ty, _) = g.add_node_or_get(GraphNode::new(
            "sym:Orders.cs:Type:IdentifiedCommand",
            "IdentifiedCommand",
            NodeData::Type(TypeProps {
                kind: TypeKind::Class,
                ..Default::default()
            }),
        ));
        let (h_ty, _) = g.add_node_or_get(GraphNode::new(
            "sym:Orders.cs:Type:IdentifiedCommandHandler",
            "IdentifiedCommandHandler",
            NodeData::Type(TypeProps {
                kind: TypeKind::Class,
                ..Default::default()
            }),
        ));
        let (h_fn, _) = g.add_node_or_get(GraphNode::new(
            "sym:Orders.cs:Function:Handle",
            "Handle",
            NodeData::Function(FunctionProps {
                kind: FunctionKind::Method,
                ..Default::default()
            }),
        ));
        g.add_edge(h_ty, h_fn, RelationshipKind::HasMethod, EdgeData::None);
        scratch.type_hints.insert(
            h_ty,
            TypeScratchHints {
                base_types: vec![
                    "IRequestHandler<IdentifiedCommand<T, R>, R>".into(),
                    "IIntegrationEventHandler<OrderShippedIntegrationEvent>".into(),
                ],
                ..Default::default()
            },
        );

        // Library generic consumer `Consumer<TKey, TValue> : IConsumer<TKey, TValue>` must NOT emit `TKey`.
        let (lib_ty, _) = g.add_node_or_get(GraphNode::new(
            "sym:Consumer.cs:Type:Consumer",
            "Consumer",
            NodeData::Type(TypeProps {
                kind: TypeKind::Class,
                ..Default::default()
            }),
        ));
        scratch.type_hints.insert(
            lib_ty,
            TypeScratchHints {
                base_types: vec!["IConsumer<TKey, TValue>".into()],
                ..Default::default()
            },
        );

        run_pass(&mut g, &mut scratch);

        let cmd_msg = g.get_by_id("msg:IdentifiedCommand").expect("IdentifiedCommand");
        let evt_msg = g
            .get_by_id("msg:OrderShippedIntegrationEvent")
            .expect("OrderShippedIntegrationEvent");
        assert_eq!(g.get_by_id("msg:TKey"), None);

        assert!(g.out_edges(h_fn).any(|e| e.to == cmd_msg && e.kind == RelationshipKind::HandlesCommand));
        assert!(g.out_edges(h_fn).any(|e| e.to == evt_msg && e.kind == RelationshipKind::HandlesEvent));
        assert!(g.out_edges(cmd_msg).any(|e| e.to == h_fn && e.kind == RelationshipKind::Triggers));
        assert!(g.out_edges(cmd_msg).any(|e| e.to == cmd_ty && e.kind == RelationshipKind::ImplementedBy));
    }

    #[test]
    fn handles_method_annotations_and_typed_publishers() {
        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();

        let (handler_fn, _) = g.add_node_or_get(GraphNode::new(
            "sym:Handler.java:Function:onCreate",
            "onCreate",
            NodeData::Function(FunctionProps {
                kind: FunctionKind::Method,
                attributes: vec!["CommandHandler".into()],
                ..Default::default()
            }),
        ));
        scratch.fn_params.push(FnParamSignal {
            function: handler_fn,
            position: 0,
            name: "cmd".into(),
            data_type: Some("CreateOrderCommand".into()),
            nature: None,
        });

        let (pub_fn, _) = g.add_node_or_get(GraphNode::new(
            "sym:Api.cs:Function:CreateOrder",
            "CreateOrder",
            NodeData::Function(FunctionProps {
                kind: FunctionKind::Method,
                ..Default::default()
            }),
        ));
        scratch.var_bindings.push(VarBinding {
            scope: pub_fn,
            var_name: "req".into(),
            type_name: "CreateOrderCommand".into(),
        });
        scratch.call_slices.push(CallSliceSignal {
            caller: pub_fn,
            callee_name: "Send".into(),
            receiver: Some("mediator".into()),
            arg_index: 0,
            raw_expr: "req".into(),
            resolved_value: None,
            role: CallLiteralRole::Business,
            line: 20,
        });

        let (gen_pub_fn, _) = g.add_node_or_get(GraphNode::new(
            "sym:Bus.cs:Function:Notify",
            "Notify",
            NodeData::Function(FunctionProps {
                kind: FunctionKind::Method,
                ..Default::default()
            }),
        ));
        scratch.call_slices.push(CallSliceSignal {
            caller: gen_pub_fn,
            callee_name: "Publish<CreateOrderCommand>".into(),
            receiver: Some("bus".into()),
            arg_index: 0,
            raw_expr: "new { Id = 1 }".into(),
            resolved_value: None,
            role: CallLiteralRole::Business,
            line: 30,
        });

        // Bridge `Topic` `Publishes` / `Consumes` edges to canonical `PublishesTo` / `SubscribesTo`.
        let (topic_idx, _) = g.add_node_or_get(GraphNode::new(
            "topic:orders",
            "orders",
            NodeData::Topic(TopicProps {
                channel: Some("orders".into()),
                ..Default::default()
            }),
        ));
        g.add_edge(pub_fn, topic_idx, RelationshipKind::Publishes, EdgeData::None);
        g.add_edge(handler_fn, topic_idx, RelationshipKind::Consumes, EdgeData::None);

        run_pass(&mut g, &mut scratch);

        let msg_idx = g.get_by_id("msg:CreateOrderCommand").expect("CreateOrderCommand");
        assert!(g
            .out_edges(handler_fn)
            .any(|e| e.to == msg_idx && e.kind == RelationshipKind::HandlesCommand));
        assert!(g
            .out_edges(pub_fn)
            .any(|e| e.to == msg_idx && e.kind == RelationshipKind::PublishesTo));
        assert!(g
            .out_edges(gen_pub_fn)
            .any(|e| e.to == msg_idx && e.kind == RelationshipKind::PublishesTo));
        assert!(g
            .out_edges(pub_fn)
            .any(|e| e.to == topic_idx && e.kind == RelationshipKind::PublishesTo));
        assert!(g
            .out_edges(handler_fn)
            .any(|e| e.to == topic_idx && e.kind == RelationshipKind::SubscribesTo));
        assert_eq!(g.nodes_of_kind(NodeKind::Message).count(), 1);
    }
}
