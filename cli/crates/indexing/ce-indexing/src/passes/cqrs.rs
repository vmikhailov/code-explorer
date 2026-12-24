//! Stage 5.6a: CQRS `Message` materialization, handler/publisher wiring, and canonical `Topic` edge bridging.

use ce_ontology::{
    BrokerKind, CqrsMessageRole, EdgeData, EntryPointProps, EvidenceKind, FunctionKind, GraphNode,
    MessageProps, NodeData, NodeKind, RelationshipKind, SymbolEvidenceProps, TargetRefKind,
    TopicProps, TypeKind,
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
                    tp.is_test
                        || matches!(tp.kind, TypeKind::Interface | TypeKind::Annotation)
                        || is_test_node(ctx.graph, type_idx),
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
                    if short_msg.is_empty()
                        || is_likely_type_param(short_msg, &declared_types)
                        || is_cqrs_marker_type(short_msg, profile.cqrs_marker_types)
                    {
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
                        && !matches!(tp.kind, TypeKind::Interface | TypeKind::Annotation)
                        && !is_test_node(ctx.graph, type_idx) =>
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
                    tp.is_test
                        || matches!(tp.kind, TypeKind::Interface | TypeKind::Annotation)
                        || is_test_node(ctx.graph, type_idx),
                    ctx.graph.node(type_idx).name.clone(),
                ),
                _ => (true, String::new()),
            };
            let Some(handler_stem) = strip_handler_suffix(&type_name) else {
                continue;
            };
            if skip {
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
                || is_non_bus_dto_name(&short_msg)
                || !has_terminal_cqrs_role_token(&short_msg)
            {
                continue;
            }
            let stem_matches_msg = handler_stem.len() >= 3
                && short_msg.to_ascii_lowercase().starts_with(&handler_stem.to_ascii_lowercase());
            let handler_has_cqrs_role = classify_role_from_tokens(&type_name).is_some();
            if !stem_matches_msg && !handler_has_cqrs_role {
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
                NodeData::Function(fp)
                    if !fp.is_test
                        && !fp.attributes.is_empty()
                        && !is_test_node(ctx.graph, fn_idx) => (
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
                if is_test || is_test_node(ctx.graph, cs.caller) {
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
        let broker_wrapper_fns =
            propagate_broker_wrapper_sinks(ctx, &declared_types, &fn_params_by_fn, &mut stats);
        let consumer_wrapper_fns =
            propagate_metadata_reflection_consumers(ctx, &declared_types, &mut stats);
        propagate_di_token_broker_bindings(
            ctx,
            &declared_types,
            &fn_params_by_fn,
            &broker_wrapper_fns,
            &consumer_wrapper_fns,
            &mut stats,
        );
        prune_test_only_topics_and_messages(ctx.graph, &mut stats);

        stats
    }
}

fn is_noise_topic_or_message_name(name: &str, concrete_types: &FxHashSet<String>) -> bool {
    let trimmed = name.trim().trim_end_matches(['?', '[', ']']).trim();
    if trimmed.is_empty() {
        return true;
    }
    if ce_semantics::lexicon::is_primitive_message_noise(trimmed) {
        return true;
    }
    crate::semantics::is_generic_type_param_name(trimmed) && !concrete_types.contains(trimmed)
}

fn prune_test_only_topics_and_messages(graph: &mut WorkGraph, stats: &mut PassStats) {
    let concrete_types: FxHashSet<String> = graph
        .nodes_of_kind(NodeKind::Type)
        .map(|t| graph.node(t).name.clone())
        .collect();
    // Language-agnostic structural ontology guard: an abstract base contract
    // (Interface / Trait / abstract class) that has concrete implementors or subclasses
    // in the graph (e.g. `IEvent`, `IDomainEvent`, `EventBase`) is a polymorphic marker,
    // never a concrete message broker topic.
    let abstract_base_contracts: FxHashSet<String> = graph
        .nodes_of_kind(NodeKind::Type)
        .filter(|&tidx| {
            let is_abstract_contract = match graph.data(tidx) {
                NodeData::Type(tp) => {
                    matches!(tp.kind, TypeKind::Interface | TypeKind::Trait) || tp.is_abstract
                }
                _ => false,
            };
            is_abstract_contract
                && graph.in_edges(tidx).any(|e| {
                    matches!(
                        e.kind,
                        RelationshipKind::Implements | RelationshipKind::InheritsFrom
                    ) && graph.is_alive(e.from)
                })
        })
        .map(|tidx| graph.node(tidx).name.to_ascii_lowercase())
        .collect();
    let topics = graph.collect_kind(NodeKind::Topic);
    for tidx in topics {
        let tname = &graph.node(tidx).name;
        if is_noise_topic_or_message_name(tname, &concrete_types)
            || abstract_base_contracts.contains(&tname.to_ascii_lowercase())
        {
            if graph.tombstone_node(tidx) {
                stats.nodes_pruned += 1;
            }
            continue;
        }
        let participants: Vec<NodeIdx> = graph
            .in_edges(tidx)
            .filter(|e| {
                matches!(
                    e.kind,
                    RelationshipKind::Publishes
                        | RelationshipKind::PublishesTo
                        | RelationshipKind::Produces
                        | RelationshipKind::Consumes
                        | RelationshipKind::Subscribes
                        | RelationshipKind::SubscribesTo
                ) && graph.is_alive(e.from)
            })
            .map(|e| e.from)
            .collect();
        let all_test = if !participants.is_empty() {
            participants.iter().all(|&p| is_test_node(graph, p))
        } else {
            is_test_node(graph, tidx)
        };
        if all_test && graph.tombstone_node(tidx) {
            stats.nodes_pruned += 1;
        }
    }
    let messages = graph.collect_kind(NodeKind::Message);
    for midx in messages {
        let mname = &graph.node(midx).name;
        if is_noise_topic_or_message_name(mname, &concrete_types)
            || abstract_base_contracts.contains(&mname.to_ascii_lowercase())
        {
            if graph.tombstone_node(midx) {
                stats.nodes_pruned += 1;
            }
            continue;
        }
        let participants: Vec<NodeIdx> = graph
            .in_edges(midx)
            .filter(|e| e.kind != RelationshipKind::Contains && graph.is_alive(e.from))
            .map(|e| e.from)
            .chain(
                graph
                    .out_edges(midx)
                    .filter(|e| {
                        matches!(
                            e.kind,
                            RelationshipKind::Triggers | RelationshipKind::ImplementedBy
                        ) && graph.is_alive(e.to)
                    })
                    .map(|e| e.to),
            )
            .collect();
        let all_test = if !participants.is_empty() {
            participants.iter().all(|&p| is_test_node(graph, p))
        } else {
            is_test_node(graph, midx)
        };
        if all_test && graph.tombstone_node(midx) {
            stats.nodes_pruned += 1;
        }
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
    if is_cqrs_marker_type(
        short_msg,
        ce_semantics::typed_bridge::default_vocab::CQRS_MARKER_TYPES,
    ) || is_non_bus_dto_name(short_msg)
    {
        return;
    }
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

type FnParamsMap = FxHashMap<NodeIdx, Vec<(u16, String, Option<String>)>>;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct BrokerSinkParam {
    broker: Option<BrokerKind>,
    param_pos: u16,
    prop_key: Option<String>,
}

/// Propagates parameterized broker publish sinks (`fn(topic)` / `fn({ key: topic })` /
/// `fn(items)` -> `broker.publish(item.key)`) backward across `CALLS` and `IMPLEMENTS`
/// wrapper boundaries, materializing concrete `(Caller)-[:PUBLISHES_TO]->(Topic)` edges
/// whenever a non-test caller supplies a literal, constant/enum, or language-spec reflected
/// type name (`Class.name` / `Class.__name__`).
fn propagate_broker_wrapper_sinks(
    ctx: &mut PassContext<'_>,
    declared_types: &FxHashMap<String, NodeIdx>,
    fn_params_by_fn: &FnParamsMap,
    stats: &mut PassStats,
) -> FxHashMap<NodeIdx, Option<BrokerKind>> {
    let mut proved_fns: FxHashMap<NodeIdx, Option<BrokerKind>> = FxHashMap::default();
    if (ctx.scratch.dynamic_topic_sinks.is_empty() && ctx.scratch.seeded_broker_wrappers.is_empty())
        || ctx.scratch.call_slices.is_empty()
    {
        return proved_fns;
    }

    let declared_type_names: FxHashSet<String> = declared_types.keys().cloned().collect();

    // 1. Seed direct broker publish sinks whose unresolved channel expression references a parameter
    //    (plus any pre-resolved broker wrappers hydrated from `metadata` during incremental updates).
    let mut wrappers: FxHashMap<NodeIdx, Vec<BrokerSinkParam>> = FxHashMap::default();
    for seed in &ctx.scratch.seeded_broker_wrappers {
        if let Some(wfn) = ctx.graph.get_by_id(&seed.fn_id)
            && ctx.graph.is_alive(wfn)
        {
            let broker_kind = seed.broker.as_deref().and_then(BrokerKind::from_label);
            proved_fns.entry(wfn).or_insert(broker_kind);
            insert_sink_param(
                &mut wrappers,
                wfn,
                BrokerSinkParam {
                    broker: broker_kind,
                    param_pos: seed.param_pos,
                    prop_key: seed.prop_key.clone(),
                },
            );
        }
    }
    for sink in &ctx.scratch.dynamic_topic_sinks {
        if sink.is_consumer
            || !ctx.graph.is_alive(sink.publisher)
            || is_test_node(ctx.graph, sink.publisher)
        {
            continue;
        }
        proved_fns.entry(sink.publisher).or_insert(sink.broker);
        let Some(params) = fn_params_by_fn.get(&sink.publisher) else {
            continue;
        };
        if let Some((param_pos, prop_key)) =
            match_expr_to_param(&sink.raw_channel, params, &declared_type_names)
        {
            insert_sink_param(
                &mut wrappers,
                sink.publisher,
                BrokerSinkParam {
                    broker: sink.broker,
                    param_pos,
                    prop_key,
                },
            );
        }
    }
    if wrappers.is_empty() {
        return proved_fns;
    }

    // 2. Pre-index `impl_fn -> iface_fns` across `Implements` / `InheritsFrom` boundaries.
    let impl_to_iface = build_impl_to_iface_methods(ctx.graph);

    // 3. Index `call_slices` only for functions that call at least one wrapper (rebuilt per hop
    //    incrementally so we never scan unrelated callers).
    let mut slices_by_caller: FxHashMap<NodeIdx, Vec<usize>> = FxHashMap::default();
    let mut indexed_callers: FxHashSet<NodeIdx> = FxHashSet::default();
    let collect_caller_slices = |wrapper_set: &FxHashMap<NodeIdx, Vec<BrokerSinkParam>>,
                                     graph: &WorkGraph,
                                     slices_by_caller: &mut FxHashMap<NodeIdx, Vec<usize>>,
                                     indexed_callers: &mut FxHashSet<NodeIdx>| {
        let mut new_callers: FxHashSet<NodeIdx> = FxHashSet::default();
        for &wfn in wrapper_set.keys() {
            for e in graph.in_edges(wfn) {
                if e.kind == RelationshipKind::Calls
                    && graph.node(e.from).kind() == NodeKind::Function
                    && !is_test_node(graph, e.from)
                    && indexed_callers.insert(e.from)
                {
                    new_callers.insert(e.from);
                }
            }
        }
        if new_callers.is_empty() {
            return;
        }
        for (idx, cs) in ctx.scratch.call_slices.iter().enumerate() {
            if new_callers.contains(&cs.caller) {
                slices_by_caller.entry(cs.caller).or_default().push(idx);
            }
        }
    };

    // Fixed-point backward propagation across interfaces and thin wrapper functions (max 3 hops).
    for _round in 0..3 {
        let mut changed = false;

        // 3a. Lift concrete implementation sinks to their interface / base methods.
        let cur_wrappers: Vec<(NodeIdx, Vec<BrokerSinkParam>)> = wrappers
            .iter()
            .map(|(&k, v)| (k, v.clone()))
            .collect();
        for (impl_fn, specs) in &cur_wrappers {
            if let Some(ifaces) = impl_to_iface.get(impl_fn) {
                for &iface_fn in ifaces {
                    for sp in specs {
                        if insert_sink_param(&mut wrappers, iface_fn, sp.clone()) {
                            changed = true;
                        }
                    }
                }
            }
        }

        collect_caller_slices(
            &wrappers,
            ctx.graph,
            &mut slices_by_caller,
            &mut indexed_callers,
        );

        // 3b. Propagate from wrapper callees to wrapper callers that forward a parameter.
        let mut new_entries: Vec<(NodeIdx, BrokerSinkParam)> = Vec::new();
        let wrapper_keys: Vec<NodeIdx> = wrappers.keys().copied().collect();
        for wfn in wrapper_keys {
            let Some(w_specs) = wrappers.get(&wfn) else {
                continue;
            };
            let w_name = ctx.graph.node(wfn).name.as_str();
            for e in ctx.graph.in_edges(wfn) {
                if e.kind != RelationshipKind::Calls
                    || ctx.graph.node(e.from).kind() != NodeKind::Function
                    || is_test_node(ctx.graph, e.from)
                {
                    continue;
                }
                let caller = e.from;
                let Some(caller_params) = fn_params_by_fn.get(&caller) else {
                    continue;
                };
                let Some(slice_idxs) = slices_by_caller.get(&caller) else {
                    continue;
                };
                for &si in slice_idxs {
                    let cs = &ctx.scratch.call_slices[si];
                    if cs.callee_name != w_name {
                        continue;
                    }
                    for sp in w_specs {
                        if cs.arg_index != sp.param_pos {
                            continue;
                        }
                        if let Some((c_pos, c_prop)) = forward_arg_to_caller_param(
                            &cs.raw_expr,
                            sp.prop_key.as_deref(),
                            caller_params,
                            &declared_type_names,
                        ) {
                            new_entries.push((
                                caller,
                                BrokerSinkParam {
                                    broker: sp.broker,
                                    param_pos: c_pos,
                                    prop_key: c_prop,
                                },
                            ));
                        }
                    }
                }
            }
        }
        for (caller, sp) in new_entries {
            if insert_sink_param(&mut wrappers, caller, sp) {
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    collect_caller_slices(
        &wrappers,
        ctx.graph,
        &mut slices_by_caller,
        &mut indexed_callers,
    );

    // Export resolved wrappers (deterministic order) so full scans can persist `cqrs_wrappers_v1`
    // in `metadata` for zero-hack incremental updates.
    if ctx.scratch.seeded_broker_wrappers.is_empty() && !wrappers.is_empty() {
        let mut exported: Vec<crate::graph::scratch::BrokerWrapperSeed> = Vec::new();
        for (&wfn, specs) in &wrappers {
            let fn_id = ctx.graph.node(wfn).id.clone();
            for sp in specs {
                exported.push(crate::graph::scratch::BrokerWrapperSeed {
                    fn_id: fn_id.clone(),
                    broker: sp.broker.map(|b| b.as_str().to_owned()),
                    param_pos: sp.param_pos,
                    prop_key: sp.prop_key.clone(),
                });
            }
        }
        exported.sort_by(|a, b| {
            a.fn_id
                .cmp(&b.fn_id)
                .then_with(|| a.param_pos.cmp(&b.param_pos))
                .then_with(|| a.prop_key.cmp(&b.prop_key))
        });
        exported.dedup();
        ctx.scratch.resolved_broker_wrappers = exported;
    }

    // 4. Build lightweight constant + declared-type lookup for concrete topic materialization.
    let mut local_consts: FxHashMap<(NodeIdx, String), String> = FxHashMap::default();
    let mut global_consts: FxHashMap<String, Option<String>> = FxHashMap::default();
    for (&fidx, entries) in &ctx.scratch.const_tables {
        let f_is_test = is_test_node(ctx.graph, fidx);
        for e in entries {
            let v = e.value.trim();
            if v.is_empty()
                || v.len() > 160
                || ce_semantics::canonical::is_unresolved_template_topic(v)
            {
                continue;
            }
            local_consts.insert((fidx, e.name.clone()), v.to_owned());
            if e.is_exported && !f_is_test {
                match global_consts.get_mut(&e.name) {
                    None => {
                        global_consts.insert(e.name.clone(), Some(v.to_owned()));
                    }
                    Some(slot) if slot.as_deref() != Some(v) => {
                        *slot = None;
                    }
                    _ => {}
                }
                if let Some((_, short)) = e.name.rsplit_once('.') {
                    match global_consts.get_mut(short) {
                        None => {
                            global_consts.insert(short.to_owned(), Some(v.to_owned()));
                        }
                        Some(slot) if slot.as_deref() != Some(v) => {
                            *slot = None;
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    // 5. Materialize concrete `(Caller)-[:PUBLISHES_TO]->(Topic)` edges.
    let mut topic_by_name: FxHashMap<String, NodeIdx> = FxHashMap::default();
    for tidx in ctx.graph.nodes_of_kind(NodeKind::Topic) {
        topic_by_name
            .entry(ctx.graph.node(tidx).name.to_ascii_lowercase())
            .or_insert(tidx);
    }

    let mut additions: Vec<(NodeIdx, Option<BrokerKind>, String, u32)> = Vec::new();
    let mut seen_add: FxHashSet<(NodeIdx, String)> = FxHashSet::default();
    for (&wfn, w_specs) in &wrappers {
        let w_name = ctx.graph.node(wfn).name.as_str();
        for e in ctx.graph.in_edges(wfn) {
            if e.kind != RelationshipKind::Calls
                || ctx.graph.node(e.from).kind() != NodeKind::Function
                || is_test_node(ctx.graph, e.from)
            {
                continue;
            }
            let caller = e.from;
            let caller_params = fn_params_by_fn.get(&caller);
            let Some(slice_idxs) = slices_by_caller.get(&caller) else {
                continue;
            };
            let owner_file = ctx.graph.owner_file(caller);
            let owner_lang = owner_file.and_then(|f| match ctx.graph.data(f) {
                NodeData::File(fp) => fp.language.as_deref(),
                _ => None,
            });
            for &si in slice_idxs {
                let cs = &ctx.scratch.call_slices[si];
                if cs.callee_name != w_name {
                    continue;
                }
                for sp in w_specs {
                    if cs.arg_index != sp.param_pos {
                        continue;
                    }
                    let resolved_list: Vec<String> = match sp.prop_key.as_deref() {
                        None => {
                            let raw_t = cs.raw_expr.trim();
                            if caller_params.is_some_and(|ps| {
                                match_expr_to_param(raw_t, ps, &declared_type_names).is_some()
                            }) {
                                Vec::new()
                            } else if let Some(ref rv) = cs.resolved_value {
                                if let Some(inner) =
                                    crate::passes::constants::unwrap_single_placeholder(rv)
                                {
                                    resolve_concrete_topic_value(
                                        inner,
                                        owner_file,
                                        owner_lang,
                                        &local_consts,
                                        &global_consts,
                                        &declared_type_names,
                                    )
                                    .into_iter()
                                    .collect()
                                } else {
                                    validate_concrete_topic_value(rv).into_iter().collect()
                                }
                            } else {
                                resolve_concrete_topic_value(
                                    raw_t,
                                    owner_file,
                                    owner_lang,
                                    &local_consts,
                                    &global_consts,
                                    &declared_type_names,
                                )
                                .into_iter()
                                .collect()
                            }
                        }
                        Some(k) => extract_all_prop_exprs_from_arg(&cs.raw_expr, k)
                            .into_iter()
                            .filter(|cand| {
                                !caller_params.is_some_and(|ps| {
                                    match_expr_to_param(cand, ps, &declared_type_names).is_some()
                                })
                            })
                            .filter_map(|cand| {
                                resolve_concrete_topic_value(
                                    &cand,
                                    owner_file,
                                    owner_lang,
                                    &local_consts,
                                    &global_consts,
                                    &declared_type_names,
                                )
                            })
                            .collect(),
                    };
                    for resolved in resolved_list {
                        if seen_add.insert((caller, resolved.to_ascii_lowercase())) {
                            additions.push((caller, sp.broker, resolved, cs.line));
                        }
                    }
                }
            }
        }
    }

    let sem_struct = ctx.graph.get_by_id(ids::SEMANTIC_STRUCT_ID);
    for (caller, broker, topic_name, call_line) in additions {
        let low = topic_name.to_ascii_lowercase();
        let caller_fp = ctx.graph.node(caller).file_path.clone();
        let topic_idx = if let Some(&existing) = topic_by_name.get(&low) {
            existing
        } else {
            let mut tnode = GraphNode::new(
                ids::topic_id(&topic_name),
                topic_name.clone(),
                NodeData::Topic(TopicProps {
                    broker,
                    channel: Some(topic_name.clone()),
                    target_kind: TargetRefKind::Concrete,
                }),
            );
            tnode.file_path = caller_fp.clone();
            let (tidx, inserted) = ctx.graph.add_node_or_get(tnode);
            if inserted {
                ctx.graph.set_owner(
                    tidx,
                    ctx.graph.owner_file(caller),
                    ctx.graph.owner_project(caller),
                    0,
                );
                stats.nodes_added += 1;
                if let Some(ss) = sem_struct
                    && ctx
                        .graph
                        .add_edge(ss, tidx, RelationshipKind::Contains, EdgeData::None)
                        .is_some()
                {
                    stats.edges_added += 1;
                }
            }
            topic_by_name.insert(low, tidx);
            tidx
        };
        let evidence = EdgeData::Semantic(SymbolEvidenceProps {
            file_path: caller_fp,
            line: (call_line > 0).then_some(call_line),
            line_end: (call_line > 0).then_some(call_line),
            operation: Some("publish".to_owned()),
            evidence_kind: Some(EvidenceKind::Publish),
        });
        if ctx
            .graph
            .add_edge(caller, topic_idx, RelationshipKind::PublishesTo, evidence)
            .is_some()
        {
            stats.edges_added += 1;
        }
    }

    for (&wfn, specs) in &wrappers {
        let broker = specs.iter().find_map(|s| s.broker);
        proved_fns.entry(wfn).or_insert(broker);
    }
    proved_fns
}

type TopicConstTables = (
    FxHashMap<(NodeIdx, String), String>,
    FxHashMap<String, Option<String>>,
);

/// Builds per-file and unambiguous workspace-wide constant lookup tables for topic resolution.
fn build_topic_const_tables(ctx: &PassContext<'_>) -> TopicConstTables {
    let mut local_consts: FxHashMap<(NodeIdx, String), String> = FxHashMap::default();
    let mut global_consts: FxHashMap<String, Option<String>> = FxHashMap::default();
    for (&fidx, entries) in &ctx.scratch.const_tables {
        let f_is_test = is_test_node(ctx.graph, fidx);
        for e in entries {
            let v = e.value.trim();
            if v.is_empty() || v.contains('{') {
                continue;
            }
            local_consts.insert((fidx, e.name.clone()), v.to_owned());
            if let Some((_, short)) = e.name.rsplit_once('.') {
                local_consts
                    .entry((fidx, short.to_owned()))
                    .or_insert_with(|| v.to_owned());
            }
            if e.is_exported && !f_is_test {
                match global_consts.get_mut(&e.name) {
                    None => {
                        global_consts.insert(e.name.clone(), Some(v.to_owned()));
                    }
                    Some(slot) if slot.as_deref() != Some(v) => {
                        *slot = None;
                    }
                    _ => {}
                }
                if let Some((_, short)) = e.name.rsplit_once('.') {
                    match global_consts.get_mut(short) {
                        None => {
                            global_consts.insert(short.to_owned(), Some(v.to_owned()));
                        }
                        Some(slot) if slot.as_deref() != Some(v) => {
                            *slot = None;
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    (local_consts, global_consts)
}

/// Resolves the enclosing named `Function` for an expression/call site (walking out of anonymous
/// returned arrow functions such as `export function Processor(opts) { return (target) => SetMetadata(...); }`).
fn enclosing_named_function(graph: &WorkGraph, mut fn_idx: NodeIdx) -> Option<NodeIdx> {
    for _ in 0..4 {
        let name = graph.node(fn_idx).name.as_str();
        let is_anon = name.is_empty()
            || name.starts_with('<')
            || name.starts_with("anon")
            || name.contains('#')
            || name == "=>";
        if !is_anon {
            return Some(fn_idx);
        }
        let parent = graph
            .in_edges(fn_idx)
            .find(|e| e.kind == RelationshipKind::Declares && graph.node(e.from).kind() == NodeKind::Function)
            .map(|e| e.from)?;
        fn_idx = parent;
    }
    None
}

/// Maps every `Function` to its owning `Type` (via incoming `HasMethod` edge).
fn build_fn_owner_type_map(graph: &WorkGraph) -> FxHashMap<NodeIdx, NodeIdx> {
    let mut map = FxHashMap::default();
    for tidx in graph.nodes_of_kind(NodeKind::Type) {
        for e in graph.out_edges(tidx) {
            if e.kind == RelationshipKind::HasMethod
                && graph.node(e.to).kind() == NodeKind::Function
            {
                map.entry(e.to).or_insert(tidx);
            }
        }
    }
    map
}

/// Canonicalizes a metadata key argument (`SetMetadata(KEY, ...)` / `reflector.get(KEY, ...)`)
/// so definitions and reflection readers match whether the key folded to a constant or remained symbolic.
fn canonicalize_metadata_key(
    cs: &crate::graph::scratch::CallSliceSignal,
    owner_file: Option<NodeIdx>,
    owner_lang: Option<&str>,
    local_consts: &FxHashMap<(NodeIdx, String), String>,
    global_consts: &FxHashMap<String, Option<String>>,
    declared_type_names: &FxHashSet<String>,
) -> Option<String> {
    if let Some(rv) = cs.resolved_value.as_deref()
        && !rv.trim().is_empty()
        && !rv.contains('{')
    {
        return Some(rv.trim().to_ascii_lowercase());
    }
    if let Some(resolved) = resolve_concrete_topic_value(
        &cs.raw_expr,
        owner_file,
        owner_lang,
        local_consts,
        global_consts,
        declared_type_names,
    ) {
        return Some(resolved.to_ascii_lowercase());
    }
    let (expr, _) = unwrap_arg_expr_or_literal(&cs.raw_expr);
    let clean = expr.trim();
    if clean.is_empty() || clean.len() > 160 {
        return None;
    }
    Some(clean.to_ascii_lowercase())
}

/// Ensures a canonical `Topic` node exists in `graph` and returns its `NodeIdx`.
fn ensure_canonical_topic(
    graph: &mut WorkGraph,
    topic_by_name: &mut FxHashMap<String, NodeIdx>,
    sem_struct: Option<NodeIdx>,
    anchor_node: NodeIdx,
    broker: Option<BrokerKind>,
    topic_name: &str,
    stats: &mut PassStats,
) -> NodeIdx {
    let low = topic_name.to_ascii_lowercase();
    if let Some(&existing) = topic_by_name.get(&low) {
        return existing;
    }
    let mut tnode = GraphNode::new(
        ids::topic_id(topic_name),
        topic_name.to_owned(),
        NodeData::Topic(TopicProps {
            broker,
            channel: Some(topic_name.to_owned()),
            target_kind: TargetRefKind::Concrete,
        }),
    );
    tnode.file_path = graph.node(anchor_node).file_path.clone();
    let (tidx, inserted) = graph.add_node_or_get(tnode);
    if inserted {
        graph.set_owner(
            tidx,
            graph.owner_file(anchor_node),
            graph.owner_project(anchor_node),
            0,
        );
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
}

/// Pattern 1: Metadata-Key Reflection Discovery (`Decorator -> SetMetadata(KEY) <-> reflector.get(KEY) -> Broker Consumer Sink`).
///
/// Discovers custom application/framework consumer decorators without hardcoding their names:
/// 1. Finds decorator factory functions that call `SetMetadata(KEY, ...)` / `Reflect.defineMetadata(KEY, ...)`.
/// 2. Finds reflection readers calling `reflector.get*(KEY, ...)` / `Reflect.getMetadata(KEY, ...)`.
/// 3. Proves a `KEY` is a message-broker consumer key ONLY when the reader function (or its owning
///    type / callers within 4 hops across `CALLS` and `IMPLEMENTS`) reaches a real broker consumer
///    sink (e.g. `new Worker(...)`, `channel.consume(...)`, `consumer.subscribe(...)`).
/// 4. Materializes `(Target)-[:SUBSCRIBES_TO]->(Topic)` + `EntryPoint(message-consumer)` with
///    exact creation-time `SymbolEvidenceProps` for every non-test `@Decorator(...)` site.
fn propagate_metadata_reflection_consumers(
    ctx: &mut PassContext<'_>,
    declared_types: &FxHashMap<String, NodeIdx>,
    stats: &mut PassStats,
) -> FxHashMap<NodeIdx, Option<BrokerKind>> {
    let mut consumer_sink_fns: FxHashMap<NodeIdx, Option<BrokerKind>> = FxHashMap::default();

    // Seed direct consumer broker sinks (both unresolved symbolic sinks and concrete live sinks).
    for sink in &ctx.scratch.dynamic_topic_sinks {
        if sink.is_consumer
            && ctx.graph.is_alive(sink.publisher)
            && !is_test_node(ctx.graph, sink.publisher)
        {
            consumer_sink_fns.entry(sink.publisher).or_insert(sink.broker);
        }
    }
    for tidx in ctx.graph.nodes_of_kind(NodeKind::Topic) {
        let broker = match ctx.graph.data(tidx) {
            NodeData::Topic(tp) => tp.broker,
            _ => None,
        };
        if broker.is_some_and(BrokerKind::is_in_process) {
            continue;
        }
        for e in ctx.graph.in_edges(tidx) {
            if matches!(
                e.kind,
                RelationshipKind::SubscribesTo
                    | RelationshipKind::Consumes
                    | RelationshipKind::SubscribedBy
            ) && ctx.graph.node(e.from).kind() == NodeKind::Function
                && !is_test_node(ctx.graph, e.from)
            {
                consumer_sink_fns.entry(e.from).or_insert(broker);
            }
        }
    }

    if consumer_sink_fns.is_empty()
        || ctx.scratch.call_slices.is_empty()
        || ctx.scratch.decorator_sites.is_empty()
    {
        return consumer_sink_fns;
    }

    // Propagate consumer sink reachability backward across `IMPLEMENTS` and `CALLS` (max 4 hops).
    let impl_to_iface = build_impl_to_iface_methods(ctx.graph);
    for _ in 0..4 {
        let mut to_add: Vec<(NodeIdx, Option<BrokerKind>)> = Vec::new();
        for (&sfn, &broker) in &consumer_sink_fns {
            if let Some(ifaces) = impl_to_iface.get(&sfn) {
                for &ifn in ifaces {
                    if !consumer_sink_fns.contains_key(&ifn) {
                        to_add.push((ifn, broker));
                    }
                }
            }
            for e in ctx.graph.in_edges(sfn) {
                if e.kind == RelationshipKind::Calls
                    && ctx.graph.node(e.from).kind() == NodeKind::Function
                    && !is_test_node(ctx.graph, e.from)
                    && !consumer_sink_fns.contains_key(&e.from)
                {
                    to_add.push((e.from, broker));
                }
            }
        }
        if to_add.is_empty() {
            break;
        }
        for (f, b) in to_add {
            consumer_sink_fns.entry(f).or_insert(b);
        }
    }

    let fn_owner_type = build_fn_owner_type_map(ctx.graph);
    let mut consumer_sink_types: FxHashMap<NodeIdx, Option<BrokerKind>> = FxHashMap::default();
    for (&sfn, &broker) in &consumer_sink_fns {
        if let Some(&ty) = fn_owner_type.get(&sfn) {
            consumer_sink_types.entry(ty).or_insert(broker);
        }
    }

    let declared_type_names: FxHashSet<String> = declared_types.keys().cloned().collect();
    let (local_consts, global_consts) = build_topic_const_tables(ctx);

    // 1. Collect `metadata_key -> Vec<decorator_name>` from `SetMetadata` / `defineMetadata` calls,
    //    and `(reader_fn, metadata_key)` from `reflector.get*` / `Reflect.getMetadata` calls.
    let mut key_to_decorators: FxHashMap<String, Vec<String>> = FxHashMap::default();
    let mut reflector_reads: Vec<(NodeIdx, String)> = Vec::new();

    for cs in &ctx.scratch.call_slices {
        if cs.arg_index != 0 || !ctx.graph.is_alive(cs.caller) || is_test_node(ctx.graph, cs.caller)
        {
            continue;
        }
        let owner_file = ctx.graph.owner_file(cs.caller);
        let owner_lang = owner_file.and_then(|f| match ctx.graph.data(f) {
            NodeData::File(fp) => fp.language.as_deref(),
            _ => None,
        });

        let is_set_meta = cs.callee_name == "SetMetadata"
            || (cs.callee_name == "defineMetadata"
                && cs
                    .receiver
                    .as_deref()
                    .is_some_and(|r| r.eq_ignore_ascii_case("Reflect")));
        if is_set_meta {
            if let Some(dec_fn) = enclosing_named_function(ctx.graph, cs.caller)
                && let Some(key) = canonicalize_metadata_key(
                    cs,
                    owner_file,
                    owner_lang,
                    &local_consts,
                    &global_consts,
                    &declared_type_names,
                )
            {
                let dec_name = ctx.graph.node(dec_fn).name.clone();
                let list = key_to_decorators.entry(key).or_default();
                if !list.contains(&dec_name) {
                    list.push(dec_name);
                }
            }
            continue;
        }

        let is_get_meta = (matches!(
            cs.callee_name.as_str(),
            "get" | "getAll" | "getAllAndOverride" | "getAllAndMerge"
        ) && cs
            .receiver
            .as_deref()
            .is_some_and(|r| r.to_ascii_lowercase().contains("reflector")))
            || (cs.callee_name == "getMetadata"
                && cs
                    .receiver
                    .as_deref()
                    .is_some_and(|r| r.eq_ignore_ascii_case("Reflect")));
        if is_get_meta
            && let Some(key) = canonicalize_metadata_key(
                cs,
                owner_file,
                owner_lang,
                &local_consts,
                &global_consts,
                &declared_type_names,
            )
        {
            reflector_reads.push((cs.caller, key));
        }
    }

    if key_to_decorators.is_empty() || reflector_reads.is_empty() {
        return consumer_sink_fns;
    }

    // 2. Prove which metadata keys flow into a broker consumer sink.
    let mut proven_decorators: FxHashMap<String, Option<BrokerKind>> = FxHashMap::default();
    for (reader_fn, key) in reflector_reads {
        let Some(dec_names) = key_to_decorators.get(&key) else {
            continue;
        };
        let mut proven_broker: Option<Option<BrokerKind>> = None;

        // Direct or same-type proof (e.g. `JobRepository.setup` + `JobRepository.startWorkers`).
        if let Some(&b) = consumer_sink_fns.get(&reader_fn) {
            proven_broker = Some(b);
        } else if let Some(&ty) = fn_owner_type.get(&reader_fn)
            && let Some(&b) = consumer_sink_types.get(&ty)
        {
            proven_broker = Some(b);
        } else {
            // Walk callers of `reader_fn` up to 3 hops to check if a consumer dispatcher calls it
            // (e.g. `MessageQueueMetadataAccessor.getProcessorMetadata` <- `MessageQueueExplorer.explore`).
            let mut visited: FxHashSet<NodeIdx> = FxHashSet::default();
            let mut frontier: Vec<NodeIdx> = vec![reader_fn];
            visited.insert(reader_fn);
            for _ in 0..3 {
                let mut next = Vec::new();
                for cur in frontier {
                    for e in ctx.graph.in_edges(cur) {
                        if e.kind == RelationshipKind::Calls
                            && ctx.graph.node(e.from).kind() == NodeKind::Function
                            && !is_test_node(ctx.graph, e.from)
                            && visited.insert(e.from)
                        {
                            if let Some(&b) = consumer_sink_fns.get(&e.from) {
                                proven_broker = Some(b);
                                break;
                            }
                            if let Some(&ty) = fn_owner_type.get(&e.from)
                                && let Some(&b) = consumer_sink_types.get(&ty)
                            {
                                proven_broker = Some(b);
                                break;
                            }
                            next.push(e.from);
                        }
                    }
                    if proven_broker.is_some() {
                        break;
                    }
                }
                if proven_broker.is_some() || next.is_empty() {
                    break;
                }
                frontier = next;
            }
        }

        if let Some(broker) = proven_broker {
            for dname in dec_names {
                proven_decorators.entry(dname.clone()).or_insert(broker);
            }
        }
    }

    if proven_decorators.is_empty() {
        return consumer_sink_fns;
    }

    // 3. Materialize consumer `Topic` + `SUBSCRIBES_TO` + `EntryPoint(message-consumer)` for
    //    every non-test `@Decorator(...)` site whose decorator was proven above.
    let mut topic_by_name: FxHashMap<String, NodeIdx> = FxHashMap::default();
    for tidx in ctx.graph.nodes_of_kind(NodeKind::Topic) {
        topic_by_name
            .entry(ctx.graph.node(tidx).name.to_ascii_lowercase())
            .or_insert(tidx);
    }

    let mut additions: Vec<(NodeIdx, Option<BrokerKind>, String, u32)> = Vec::new();
    let mut seen_add: FxHashSet<(NodeIdx, String)> = FxHashSet::default();

    for dec in &ctx.scratch.decorator_sites {
        if !ctx.graph.is_alive(dec.target) || is_test_node(ctx.graph, dec.target) {
            continue;
        }
        let short_dec = dec.name.rsplit(['.', ':']).next().unwrap_or(&dec.name).trim();
        let Some(&broker) = proven_decorators.get(short_dec) else {
            continue;
        };
        let Some(arg0) = dec.args.first().map(|s| s.trim()).filter(|s| !s.is_empty()) else {
            continue;
        };

        let owner_file = ctx.graph.owner_file(dec.target);
        let owner_lang = owner_file.and_then(|f| match ctx.graph.data(f) {
            NodeData::File(fp) => fp.language.as_deref(),
            _ => None,
        });

        let resolved_topics: Vec<String> = if arg0.starts_with('{') {
            const PRIMARY_KEYS: &[&str] = &["name", "jobName", "topic", "channel"];
            const QUEUE_KEYS: &[&str] = &["queueName", "queue"];
            let mut found: Vec<String> = PRIMARY_KEYS
                .iter()
                .flat_map(|k| extract_all_prop_exprs_from_arg(arg0, k))
                .filter_map(|cand| {
                    resolve_concrete_topic_value(
                        &cand,
                        owner_file,
                        owner_lang,
                        &local_consts,
                        &global_consts,
                        &declared_type_names,
                    )
                })
                .collect();
            if found.is_empty() {
                found = QUEUE_KEYS
                    .iter()
                    .flat_map(|k| extract_all_prop_exprs_from_arg(arg0, k))
                    .filter_map(|cand| {
                        resolve_concrete_topic_value(
                            &cand,
                            owner_file,
                            owner_lang,
                            &local_consts,
                            &global_consts,
                            &declared_type_names,
                        )
                    })
                    .collect();
            }
            found
        } else {
            resolve_concrete_topic_value(
                arg0,
                owner_file,
                owner_lang,
                &local_consts,
                &global_consts,
                &declared_type_names,
            )
            .into_iter()
            .collect()
        };

        for topic_name in resolved_topics {
            if seen_add.insert((dec.target, topic_name.to_ascii_lowercase())) {
                additions.push((dec.target, broker, topic_name, dec.line));
            }
        }
    }

    let sem_struct = ctx.graph.get_by_id(ids::SEMANTIC_STRUCT_ID);
    for (target, broker, topic_name, dec_line) in additions {
        let topic_idx = ensure_canonical_topic(
            ctx.graph,
            &mut topic_by_name,
            sem_struct,
            target,
            broker,
            &topic_name,
            stats,
        );
        let target_fp = ctx.graph.node(target).file_path.clone();
        let evidence = EdgeData::Semantic(SymbolEvidenceProps {
            file_path: target_fp.clone(),
            line: (dec_line > 0).then_some(dec_line),
            line_end: (dec_line > 0).then_some(dec_line),
            operation: Some("subscribe".to_owned()),
            evidence_kind: Some(EvidenceKind::Subscribe),
        });
        if ctx
            .graph
            .add_edge(target, topic_idx, RelationshipKind::SubscribesTo, evidence)
            .is_some()
        {
            stats.edges_added += 1;
        }

        // Materialize corresponding `EntryPoint(kind = "message-consumer")` -> `TRIGGERS` -> `target`.
        let owner_proj = ctx.graph.owner_project(target);
        let proj_name = owner_proj
            .map(|p| ctx.graph.node(p).name.clone())
            .unwrap_or_else(|| "default".to_owned());
        let broker_label = broker.map(BrokerKind::as_str).unwrap_or("queue");
        let ep_id = ids::entrypoint_id(&proj_name, "message-consumer", &topic_name);
        let mut ep_node = GraphNode::new(
            ep_id,
            format!("{broker_label}:{topic_name}"),
            NodeData::EntryPoint(EntryPointProps {
                kind: "message-consumer".to_owned(),
                project_name: Some(proj_name),
                line: dec_line,
                android_component: None,
                is_launcher: false,
            }),
        );
        ep_node.file_path = target_fp.clone();
        let (ep_idx, ep_inserted) = ctx.graph.add_node_or_get(ep_node);
        if ep_inserted {
            ctx.graph
                .set_owner(ep_idx, ctx.graph.owner_file(target), owner_proj, 0);
            stats.nodes_added += 1;
            if let Some(ss) = sem_struct
                && ctx
                    .graph
                    .add_edge(ss, ep_idx, RelationshipKind::Contains, EdgeData::None)
                    .is_some()
            {
                stats.edges_added += 1;
            }
        }
        let ep_ev = EdgeData::Semantic(SymbolEvidenceProps {
            file_path: target_fp,
            line: (dec_line > 0).then_some(dec_line),
            line_end: (dec_line > 0).then_some(dec_line),
            operation: Some("message-consumer".to_owned()),
            evidence_kind: Some(EvidenceKind::Entrypoint),
        });
        if ctx
            .graph
            .add_edge(ep_idx, target, RelationshipKind::Triggers, ep_ev)
            .is_some()
        {
            stats.edges_added += 1;
        }
    }

    consumer_sink_fns
}

/// Pattern 2: DI Token-Factory Forwarding (`@CustomInject(queue) svc: BrokerWrapper`).
///
/// Discovers custom DI parameter decorators without hardcoding their names:
/// 1. Finds decorator functions that delegate to `Inject(...)` (e.g. `Inject(getQueueToken(queueName))`)
///    using one of their parameters.
/// 2. Collects every `Type` (and its base/interface `Type`s) proven by the graph to wrap a real
///    message-broker publish or consume sink.
/// 3. For every non-test parameter decorated with a discovered DI decorator whose declared type is
///    a proven broker wrapper, resolves the decorator argument via workspace constants/enums and
///    emits `(Function)-[:PUBLISHES_TO]->(Topic)` with creation-time `SymbolEvidenceProps`.
fn propagate_di_token_broker_bindings(
    ctx: &mut PassContext<'_>,
    declared_types: &FxHashMap<String, NodeIdx>,
    fn_params_by_fn: &FnParamsMap,
    broker_wrapper_fns: &FxHashMap<NodeIdx, Option<BrokerKind>>,
    consumer_wrapper_fns: &FxHashMap<NodeIdx, Option<BrokerKind>>,
    stats: &mut PassStats,
) {
    if ctx.scratch.param_decorators.is_empty()
        || ctx.scratch.call_slices.is_empty()
        || (broker_wrapper_fns.is_empty() && consumer_wrapper_fns.is_empty())
    {
        return;
    }

    // 1. Collect DI parameter-decorator factories calling `Inject(...)`.
    let mut di_decorators: FxHashSet<String> = FxHashSet::default();
    for cs in &ctx.scratch.call_slices {
        if cs.callee_name != "Inject"
            || cs.arg_index != 0
            || !ctx.graph.is_alive(cs.caller)
            || is_test_node(ctx.graph, cs.caller)
        {
            continue;
        }
        let Some(dec_fn) = enclosing_named_function(ctx.graph, cs.caller) else {
            continue;
        };
        let Some(params) = fn_params_by_fn.get(&dec_fn) else {
            continue;
        };
        if params.is_empty() {
            continue;
        }
        let raw = cs.raw_expr.trim();
        let references_param = params.iter().any(|(_, pname, _)| {
            let p = pname.trim();
            !p.is_empty() && raw.contains(p)
        });
        if references_param {
            di_decorators.insert(ctx.graph.node(dec_fn).name.clone());
        }
    }
    if di_decorators.is_empty() {
        return;
    }

    // 2. Collect all `Type` names proven to wrap a broker sink (directly, via methods, or via
    //    `Implements`/`InheritsFrom`).
    let fn_owner_type = build_fn_owner_type_map(ctx.graph);
    let mut broker_type_nodes: FxHashMap<NodeIdx, Option<BrokerKind>> = FxHashMap::default();
    for (&fidx, &broker) in broker_wrapper_fns.iter().chain(consumer_wrapper_fns.iter()) {
        if let Some(&ty) = fn_owner_type.get(&fidx) {
            broker_type_nodes.entry(ty).or_insert(broker);
        }
    }
    // Lift across `Implements` / `InheritsFrom` (e.g. `BullMQDriver` -> `MessageQueueDriver`).
    let mut extra_types: Vec<(NodeIdx, Option<BrokerKind>)> = Vec::new();
    for (&ty, &broker) in &broker_type_nodes {
        for e in ctx.graph.out_edges(ty) {
            if matches!(
                e.kind,
                RelationshipKind::Implements | RelationshipKind::InheritsFrom
            ) && ctx.graph.node(e.to).kind() == NodeKind::Type
            {
                extra_types.push((e.to, broker));
            }
        }
    }
    for (ty, broker) in extra_types {
        broker_type_nodes.entry(ty).or_insert(broker);
    }

    let mut broker_type_names: FxHashMap<String, Option<BrokerKind>> = FxHashMap::default();
    for (ty, broker) in broker_type_nodes {
        broker_type_names
            .entry(ctx.graph.node(ty).name.clone())
            .or_insert(broker);
    }
    if broker_type_names.is_empty() {
        return;
    }

    // 3. Resolve decorated constructor/function parameters whose type is a proven broker wrapper.
    let declared_type_names: FxHashSet<String> = declared_types.keys().cloned().collect();
    let (local_consts, global_consts) = build_topic_const_tables(ctx);

    let mut topic_by_name: FxHashMap<String, NodeIdx> = FxHashMap::default();
    for tidx in ctx.graph.nodes_of_kind(NodeKind::Topic) {
        topic_by_name
            .entry(ctx.graph.node(tidx).name.to_ascii_lowercase())
            .or_insert(tidx);
    }

    let mut additions: Vec<(NodeIdx, Option<BrokerKind>, String, u32)> = Vec::new();
    let mut seen_add: FxHashSet<(NodeIdx, String)> = FxHashSet::default();

    for pd in &ctx.scratch.param_decorators {
        if !ctx.graph.is_alive(pd.function) || is_test_node(ctx.graph, pd.function) {
            continue;
        }
        let short_dec = pd
            .decorator_name
            .rsplit(['.', ':'])
            .next()
            .unwrap_or(&pd.decorator_name)
            .trim();
        if !di_decorators.contains(short_dec) {
            continue;
        }
        let Some(ptype) = pd.param_type.as_deref() else {
            continue;
        };
        let Some(&broker) = broker_type_names.get(ptype) else {
            continue;
        };

        let owner_file = ctx.graph.owner_file(pd.function);
        let owner_lang = owner_file.and_then(|f| match ctx.graph.data(f) {
            NodeData::File(fp) => fp.language.as_deref(),
            _ => None,
        });
        let Some(topic_name) = resolve_concrete_topic_value(
            &pd.arg0,
            owner_file,
            owner_lang,
            &local_consts,
            &global_consts,
            &declared_type_names,
        ) else {
            continue;
        };

        if seen_add.insert((pd.function, topic_name.to_ascii_lowercase())) {
            additions.push((pd.function, broker, topic_name, pd.line));
        }
    }

    let sem_struct = ctx.graph.get_by_id(ids::SEMANTIC_STRUCT_ID);
    for (fn_idx, broker, topic_name, line) in additions {
        let topic_idx = ensure_canonical_topic(
            ctx.graph,
            &mut topic_by_name,
            sem_struct,
            fn_idx,
            broker,
            &topic_name,
            stats,
        );
        let fp = ctx.graph.node(fn_idx).file_path.clone();
        let evidence = EdgeData::Semantic(SymbolEvidenceProps {
            file_path: fp,
            line: (line > 0).then_some(line),
            line_end: (line > 0).then_some(line),
            operation: Some("inject_queue".to_owned()),
            evidence_kind: Some(EvidenceKind::Publish),
        });
        if ctx
            .graph
            .add_edge(fn_idx, topic_idx, RelationshipKind::PublishesTo, evidence)
            .is_some()
        {
            stats.edges_added += 1;
        }
    }
}

fn insert_sink_param(
    map: &mut FxHashMap<NodeIdx, Vec<BrokerSinkParam>>,
    fn_idx: NodeIdx,
    spec: BrokerSinkParam,
) -> bool {
    let list = map.entry(fn_idx).or_default();
    if list.contains(&spec) {
        false
    } else {
        list.push(spec);
        true
    }
}

fn build_impl_to_iface_methods(graph: &WorkGraph) -> FxHashMap<NodeIdx, Vec<NodeIdx>> {
    let mut type_methods: FxHashMap<(NodeIdx, String), Vec<NodeIdx>> = FxHashMap::default();
    for tidx in graph.nodes_of_kind(NodeKind::Type) {
        for e in graph.out_edges(tidx) {
            if e.kind == RelationshipKind::HasMethod
                && graph.node(e.to).kind() == NodeKind::Function
            {
                type_methods
                    .entry((tidx, graph.node(e.to).name.clone()))
                    .or_default()
                    .push(e.to);
            }
        }
    }
    let mut impl_to_iface: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
    for impl_ty in graph.nodes_of_kind(NodeKind::Type) {
        for e in graph.out_edges(impl_ty) {
            if !matches!(
                e.kind,
                RelationshipKind::Implements | RelationshipKind::InheritsFrom
            ) || graph.node(e.to).kind() != NodeKind::Type
            {
                continue;
            }
            let iface_ty = e.to;
            for me in graph.out_edges(iface_ty) {
                if me.kind == RelationshipKind::HasMethod
                    && graph.node(me.to).kind() == NodeKind::Function
                {
                    let mname = graph.node(me.to).name.clone();
                    if let Some(impl_fns) = type_methods.get(&(impl_ty, mname)) {
                        for &imf in impl_fns {
                            let list = impl_to_iface.entry(imf).or_default();
                            if !list.contains(&me.to) {
                                list.push(me.to);
                            }
                        }
                    }
                }
            }
        }
    }
    impl_to_iface
}

fn match_expr_to_param(
    raw_expr: &str,
    params: &[(u16, String, Option<String>)],
    declared_type_names: &FxHashSet<String>,
) -> Option<(u16, Option<String>)> {
    let (expr, is_sym) = unwrap_arg_expr_or_literal(raw_expr);
    if !is_sym || expr.is_empty() {
        return None;
    }
    // 1. Direct parameter match or destructured object parameter `{ prop, ... }`.
    for (pos, pname, _) in params {
        let p = pname.trim();
        if p == expr {
            return Some((*pos, None));
        }
        if let Some(orig_key) = destructured_binding_key(p, expr) {
            return Some((*pos, Some(orig_key)));
        }
    }
    // 2. Property access `<base>.<prop>` matching either a direct parameter or an element of a
    //    collection/array parameter (`for (const item of items) ... item.name`).
    if let Some((base, prop)) = expr.split_once('.')
        && !base.is_empty()
        && !prop.is_empty()
        && !prop.contains('.')
    {
        for (pos, pname, _) in params {
            if pname.trim() == base {
                return Some((*pos, Some(prop.to_owned())));
            }
        }
        if !declared_type_names.contains(base) {
            for (pos, pname, dtype) in params {
                if is_collection_param_for_elem(pname.trim(), dtype.as_deref(), base, params.len()) {
                    return Some((*pos, Some(prop.to_owned())));
                }
            }
        }
    }
    None
}

fn destructured_binding_key(param_pattern: &str, ident: &str) -> Option<String> {
    let inner = param_pattern
        .trim()
        .strip_prefix('{')?
        .strip_suffix('}')?;
    for part in inner.split(',') {
        let item = part.trim();
        if item.is_empty() {
            continue;
        }
        let (key, local) = match item.split_once(':') {
            Some((k, v)) => (k.trim(), v.trim()),
            None => (item, item),
        };
        let key_clean = key.split('=').next().unwrap_or(key).trim();
        let local_clean = local.split('=').next().unwrap_or(local).trim();
        if local_clean == ident && !key_clean.is_empty() {
            return Some(key_clean.to_owned());
        }
    }
    None
}

fn is_collection_param_for_elem(
    pname: &str,
    dtype: Option<&str>,
    elem_ident: &str,
    total_params: usize,
) -> bool {
    if pname.is_empty()
        || !pname
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
    {
        return false;
    }
    let Some(t) = dtype.map(str::trim) else {
        return false;
    };
    let is_array_slice = t.strip_suffix("[]").is_some() || t.strip_prefix("[]").is_some();
    let is_generic = t.contains('<') && t.contains('>');
    if !is_array_slice && !is_generic {
        return false;
    }
    let prefix_match = pname.len() > elem_ident.len() && pname.starts_with(elem_ident);
    let elem_is_local = elem_ident
        .bytes()
        .next()
        .is_some_and(|b| b.is_ascii_lowercase() || b == b'_');
    prefix_match || (is_array_slice && total_params == 1 && elem_is_local)
}

fn forward_arg_to_caller_param(
    raw_arg: &str,
    expected_prop: Option<&str>,
    caller_params: &[(u16, String, Option<String>)],
    declared_type_names: &FxHashSet<String>,
) -> Option<(u16, Option<String>)> {
    let arg = raw_arg.trim();
    if arg.is_empty() {
        return None;
    }
    match expected_prop {
        None => match_expr_to_param(arg, caller_params, declared_type_names),
        Some(prop) => {
            // Unwrap single-element array literal `[item]` -> `item` preserving `prop`.
            if let Some(inner) = arg.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                let inner = inner.trim();
                if let Some((c_pos, None)) =
                    match_expr_to_param(inner, caller_params, declared_type_names)
                {
                    return Some((c_pos, Some(prop.to_owned())));
                }
            }
            // Direct pass-through of the struct/object parameter itself (`forward(item)`).
            if let Some((c_pos, None)) =
                match_expr_to_param(arg, caller_params, declared_type_names)
            {
                return Some((c_pos, Some(prop.to_owned())));
            }
            // Object literal forwarding (`{ queueName: this.q, jobName }` or `{ jobName: x }`).
            if arg.starts_with('{') {
                for val_expr in extract_all_prop_exprs_from_arg(arg, prop) {
                    if let Some(matched) =
                        match_expr_to_param(&val_expr, caller_params, declared_type_names)
                    {
                        return Some(matched);
                    }
                }
            }
            None
        }
    }
}

/// Extracts all value expressions assigned to property `key` inside object literal(s) in `raw`
/// (handles `{ key: expr }`, `{ key: 'lit' }`, JS shorthand `{ key, ... }`, arrays of objects,
/// and `.map(x => ({ key: expr }))`).
fn extract_all_prop_exprs_from_arg(raw: &str, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = raw.as_bytes();
    let kbytes = key.as_bytes();
    if kbytes.is_empty() || bytes.len() < kbytes.len() {
        return out;
    }
    let mut i = 0usize;
    let mut in_quote: Option<u8> = None;
    let mut brace_depth = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_quote {
            if b == b'\\' && q != b'`' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == q {
                in_quote = None;
            }
            i += 1;
            continue;
        }
        if matches!(b, b'\'' | b'"' | b'`') {
            in_quote = Some(b);
            i += 1;
            continue;
        }
        if b == b'{' {
            brace_depth += 1;
            i += 1;
            continue;
        }
        if b == b'}' {
            brace_depth = brace_depth.saturating_sub(1);
            i += 1;
            continue;
        }
        if brace_depth > 0 && bytes[i..].starts_with(kbytes) {
            let before_ok = i == 0
                || !(bytes[i - 1].is_ascii_alphanumeric()
                    || matches!(bytes[i - 1], b'_' | b'.' | b'$'));
            let after_idx = i + kbytes.len();
            let after_ok = after_idx == bytes.len()
                || !(bytes[after_idx].is_ascii_alphanumeric() || bytes[after_idx] == b'_');
            if before_ok && after_ok {
                let mut j = after_idx;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b':' {
                    j += 1;
                    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if j < bytes.len() {
                        if matches!(bytes[j], b'\'' | b'"' | b'`') {
                            let q = bytes[j];
                            let start = j;
                            j += 1;
                            while j < bytes.len() {
                                if bytes[j] == b'\\' && q != b'`' && j + 1 < bytes.len() {
                                    j += 2;
                                    continue;
                                }
                                if bytes[j] == q {
                                    j += 1;
                                    break;
                                }
                                j += 1;
                            }
                            out.push(raw[start..j].trim().to_owned());
                            i = j;
                            continue;
                        }
                        let start = j;
                        while j < bytes.len()
                            && (bytes[j].is_ascii_alphanumeric()
                                || matches!(bytes[j], b'_' | b'.' | b'$'))
                        {
                            j += 1;
                        }
                        let mut peek = j;
                        while peek < bytes.len() && bytes[peek].is_ascii_whitespace() {
                            peek += 1;
                        }
                        let expr = raw[start..j].trim();
                        if !expr.is_empty() && bytes.get(peek) != Some(&b'(') {
                            out.push(expr.to_owned());
                        }
                        i = j;
                        continue;
                    }
                } else if j < bytes.len() && matches!(bytes[j], b',' | b'}') {
                    // JS/TS shorthand property `{ jobName, ... }` -> value expression is `jobName`.
                    out.push(key.to_owned());
                    i = j;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

fn resolve_concrete_topic_value(
    raw: &str,
    owner_file: Option<NodeIdx>,
    owner_lang: Option<&str>,
    local_consts: &FxHashMap<(NodeIdx, String), String>,
    global_consts: &FxHashMap<String, Option<String>>,
    declared_type_names: &FxHashSet<String>,
) -> Option<String> {
    let (expr, is_sym) = unwrap_arg_expr_or_literal(raw);
    if expr.is_empty() {
        return None;
    }
    let resolved = if !is_sym {
        expr.to_owned()
    } else if let Some(v) = owner_file
        .and_then(|f| local_consts.get(&(f, expr.to_owned())))
        .cloned()
        .or_else(|| global_consts.get(expr).and_then(|o| o.clone()))
    {
        v
    } else {
        crate::passes::constants::resolve_type_name_reflection(
            expr,
            owner_lang,
            declared_type_names,
        )?
        .to_owned()
    };
    validate_concrete_topic_value(&resolved)
}

/// Unwraps `extract.rs`-normalized object/argument values:
/// - `"{JobName.FileDelete}"` or `{JobName.FileDelete}` -> `("JobName.FileDelete", true)` (symbolic)
/// - `"orders.created"` / `'orders.created'` -> `("orders.created", false)` (concrete literal)
/// - `JobName.FileDelete` (unquoted raw expr) -> `("JobName.FileDelete", true)` (symbolic)
fn unwrap_arg_expr_or_literal(raw: &str) -> (&str, bool) {
    let t = raw.trim();
    if let Some(unq) = unquote_simple_str(t) {
        if let Some(inner) = crate::passes::constants::unwrap_single_placeholder(unq) {
            (inner, true)
        } else {
            (unq, false)
        }
    } else if let Some(inner) = crate::passes::constants::unwrap_single_placeholder(t) {
        (inner, true)
    } else {
        (t, true)
    }
}

fn validate_concrete_topic_value(raw: &str) -> Option<String> {
    let clean = raw.trim();
    if clean.is_empty()
        || clean.len() > 128
        || ce_semantics::canonical::is_unresolved_template_topic(clean)
        || matches!(
            clean.to_ascii_lowercase().as_str(),
            "true" | "false" | "null" | "undefined" | "placeholder"
        )
        || clean.chars().all(|c| c.is_ascii_digit() || c == '.')
    {
        return None;
    }
    Some(clean.to_owned())
}

fn unquote_simple_str(raw: &str) -> Option<&str> {
    let bytes = raw.as_bytes();
    if bytes.len() < 2 {
        return None;
    }
    let first = bytes[0];
    let last = bytes[bytes.len() - 1];
    if first == last && matches!(first, b'\'' | b'"' | b'`') {
        let inner = &raw[1..raw.len() - 1];
        if !inner.contains("${") {
            return Some(inner.trim());
        }
    }
    None
}

fn is_cqrs_marker_type(name: &str, marker_types: &[&str]) -> bool {
    marker_types.iter().any(|&m| m.eq_ignore_ascii_case(name))
}

fn is_test_node(graph: &WorkGraph, idx: NodeIdx) -> bool {
    let own_test = match graph.data(idx) {
        NodeData::Function(fp) | NodeData::Test(fp) => fp.is_test,
        NodeData::Type(tp) => tp.is_test,
        NodeData::File(f) => f.is_test,
        NodeData::Project(p) => p.is_test,
        _ => false,
    };
    own_test
        || graph
            .node(idx)
            .file_path
            .as_deref()
            .or(graph.node(idx).path.as_deref())
            .is_some_and(|p| {
                ce_semantics::is_generic_test_dir(p) || ce_semantics::is_docs_or_example_dir(p)
            })
        || graph.owner_file(idx).is_some_and(|f| {
            matches!(graph.data(f), NodeData::File(fp) if fp.is_test)
                || graph
                    .node(f)
                    .path
                    .as_deref()
                    .or(graph.node(f).file_path.as_deref())
                    .is_some_and(|p| {
                        ce_semantics::is_generic_test_dir(p)
                            || ce_semantics::is_docs_or_example_dir(p)
                    })
        })
        || graph.owner_project(idx).is_some_and(|p| {
            let pnode = graph.node(p);
            let ppath = pnode.path.as_deref().unwrap_or("");
            let pname_low = pnode.name.to_ascii_lowercase();
            ce_semantics::lexicon::is_docs_script_or_config_project(ppath, &pname_low)
                || matches!(
                    graph.data(p),
                    NodeData::Project(pp)
                        if pp.is_test
                            || matches!(
                                ce_ontology::domain_enums::ProjectRole::from_label(&pp.role),
                                Some(
                                    ce_ontology::domain_enums::ProjectRole::Docs
                                        | ce_ontology::domain_enums::ProjectRole::Infra
                                        | ce_ontology::domain_enums::ProjectRole::Script
                                        | ce_ontology::domain_enums::ProjectRole::TestSuite
                                )
                            )
                )
        })
}

#[inline]
fn is_non_bus_dto_name(name: &str) -> bool {
    ce_semantics::lexicon::is_non_bus_dto_name(name)
}

fn has_terminal_cqrs_role_token(name: &str) -> bool {
    let words = split_ident_words(name);
    words
        .last()
        .is_some_and(|last| ce_semantics::lexicon::classify_cqrs_role_token(last).is_some())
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

    #[test]
    fn broker_wrapper_sinks_propagate_across_interface_destructured_and_array_wrappers() {
        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();
        let (fidx, _) = g.add_node_or_get(GraphNode::new(
            "file:src/queues.ts",
            "queues.ts",
            NodeData::File(ce_ontology::FileProps {
                language: Some("typescript".into()),
                ..Default::default()
            }),
        ));
        let (job_ty, _) = g.add_node_or_get(GraphNode::new(
            "type:SyncBillingJob",
            "SyncBillingJob",
            NodeData::Type(TypeProps::default()),
        ));
        g.set_owner(job_ty, Some(fidx), None, 0);

        // 1. Interface + destructured options wrapper chain:
        //    cronCaller -> svc.schedule({ jobName: SyncBillingJob.name })
        //               -> IDriver.schedule({ queueName, jobName })
        //               -> Driver.schedule({ queueName, jobName }) [broker sink: jobName]
        let (iface_ty, _) = g.add_node_or_get(GraphNode::new(
            "type:IDriver",
            "IDriver",
            NodeData::Type(TypeProps {
                kind: TypeKind::Interface,
                ..Default::default()
            }),
        ));
        let (impl_ty, _) = g.add_node_or_get(GraphNode::new(
            "type:Driver",
            "Driver",
            NodeData::Type(TypeProps::default()),
        ));
        g.add_edge(impl_ty, iface_ty, RelationshipKind::Implements, EdgeData::None);

        let (iface_sched, _) = g.add_node_or_get(GraphNode::new(
            "fn:IDriver.schedule",
            "schedule",
            NodeData::Function(FunctionProps::default()),
        ));
        let (impl_sched, _) = g.add_node_or_get(GraphNode::new(
            "fn:Driver.schedule",
            "schedule",
            NodeData::Function(FunctionProps::default()),
        ));
        g.add_edge(iface_ty, iface_sched, RelationshipKind::HasMethod, EdgeData::None);
        g.add_edge(impl_ty, impl_sched, RelationshipKind::HasMethod, EdgeData::None);

        let (svc_sched, _) = g.add_node_or_get(GraphNode::new(
            "fn:Svc.schedule",
            "schedule",
            NodeData::Function(FunctionProps::default()),
        ));
        let (cron_caller, _) = g.add_node_or_get(GraphNode::new(
            "fn:Cron.run",
            "run",
            NodeData::Function(FunctionProps::default()),
        ));
        for f in [iface_sched, impl_sched, svc_sched, cron_caller] {
            g.set_owner(f, Some(fidx), None, 0);
        }
        g.add_edge(svc_sched, iface_sched, RelationshipKind::Calls, EdgeData::None);
        g.add_edge(cron_caller, svc_sched, RelationshipKind::Calls, EdgeData::None);

        scratch.fn_params.push(crate::graph::scratch::FnParamSignal {
            function: impl_sched,
            position: 0,
            name: "{ queueName, jobName, data }".into(),
            data_type: None,
            nature: None,
        });
        scratch.fn_params.push(crate::graph::scratch::FnParamSignal {
            function: svc_sched,
            position: 0,
            name: "{ jobName, data }".into(),
            data_type: None,
            nature: None,
        });
        scratch.dynamic_topic_sinks.push(crate::graph::scratch::DynamicTopicSink {
            publisher: impl_sched,
            broker: Some(BrokerKind::BullMq),
            raw_channel: "jobName".into(),
            is_consumer: false,
        });
        scratch.call_slices.push(CallSliceSignal {
            caller: svc_sched,
            callee_name: "schedule".into(),
            receiver: Some("this.driver".into()),
            arg_index: 0,
            raw_expr: "{ queueName: \"{this.q}\", jobName: \"{jobName}\", data: \"{data}\" }".into(),
            resolved_value: None,
            role: CallLiteralRole::Business,
            line: 10,
        });
        scratch.call_slices.push(CallSliceSignal {
            caller: cron_caller,
            callee_name: "schedule".into(),
            receiver: Some("this.svc".into()),
            arg_index: 0,
            raw_expr: "{ jobName: \"{SyncBillingJob.name}\", data: {} }".into(),
            resolved_value: None,
            role: CallLiteralRole::Business,
            line: 20,
        });

        // 2. Array-element wrapper chain:
        //    deleteCaller -> repo.enqueue({ name: JobEnum.FileDelete })
        //                 -> repo.enqueueAll([item])
        //                 -> broker.add(item.name) [broker sink: item.name]
        let (enqueue_all, _) = g.add_node_or_get(GraphNode::new(
            "fn:Repo.enqueueAll",
            "enqueueAll",
            NodeData::Function(FunctionProps::default()),
        ));
        let (enqueue_one, _) = g.add_node_or_get(GraphNode::new(
            "fn:Repo.enqueue",
            "enqueue",
            NodeData::Function(FunctionProps::default()),
        ));
        let (delete_caller, _) = g.add_node_or_get(GraphNode::new(
            "fn:AssetSvc.delete",
            "delete",
            NodeData::Function(FunctionProps::default()),
        ));
        let (batch_caller, _) = g.add_node_or_get(GraphNode::new(
            "fn:TagSvc.syncTags",
            "syncTags",
            NodeData::Function(FunctionProps::default()),
        ));
        let (destructured_caller, _) = g.add_node_or_get(GraphNode::new(
            "fn:NotifySvc.onShow",
            "onShow",
            NodeData::Function(FunctionProps::default()),
        ));
        let (job_enum_ty, _) = g.add_node_or_get(GraphNode::new(
            "ty:JobEnum",
            "JobEnum",
            NodeData::Type(TypeProps::default()),
        ));
        for f in [
            enqueue_all,
            enqueue_one,
            delete_caller,
            batch_caller,
            destructured_caller,
            job_enum_ty,
        ] {
            g.set_owner(f, Some(fidx), None, 0);
        }
        g.add_edge(enqueue_one, enqueue_all, RelationshipKind::Calls, EdgeData::None);
        g.add_edge(delete_caller, enqueue_one, RelationshipKind::Calls, EdgeData::None);
        g.add_edge(batch_caller, enqueue_all, RelationshipKind::Calls, EdgeData::None);
        g.add_edge(destructured_caller, enqueue_one, RelationshipKind::Calls, EdgeData::None);

        scratch.fn_params.push(crate::graph::scratch::FnParamSignal {
            function: enqueue_all,
            position: 0,
            name: "items".into(),
            data_type: Some("JobItem[]".into()),
            nature: None,
        });
        scratch.fn_params.push(crate::graph::scratch::FnParamSignal {
            function: enqueue_one,
            position: 0,
            name: "item".into(),
            data_type: Some("JobItem".into()),
            nature: None,
        });
        // Single-param array & destructured-generic callers must NOT mistake enum/type member
        // access (`JobEnum.FileDelete`) for an element variable of their own parameter.
        scratch.fn_params.push(crate::graph::scratch::FnParamSignal {
            function: batch_caller,
            position: 0,
            name: "assetIds".into(),
            data_type: Some("string[]".into()),
            nature: None,
        });
        scratch.fn_params.push(crate::graph::scratch::FnParamSignal {
            function: destructured_caller,
            position: 0,
            name: "{ assetId }".into(),
            data_type: Some("ArgOf<'Show'>".into()),
            nature: None,
        });
        scratch.dynamic_topic_sinks.push(crate::graph::scratch::DynamicTopicSink {
            publisher: enqueue_all,
            broker: Some(BrokerKind::BullMq),
            raw_channel: "item.name".into(),
            is_consumer: false,
        });
        scratch.call_slices.push(CallSliceSignal {
            caller: enqueue_one,
            callee_name: "enqueueAll".into(),
            receiver: Some("this".into()),
            arg_index: 0,
            raw_expr: "[item]".into(),
            resolved_value: None,
            role: CallLiteralRole::Business,
            line: 30,
        });
        scratch.call_slices.push(CallSliceSignal {
            caller: delete_caller,
            callee_name: "enqueue".into(),
            receiver: Some("this.repo".into()),
            arg_index: 0,
            raw_expr: "{ name: \"{JobEnum.FileDelete}\", data: { id } }".into(),
            resolved_value: None,
            role: CallLiteralRole::Business,
            line: 40,
        });
        scratch.call_slices.push(CallSliceSignal {
            caller: batch_caller,
            callee_name: "enqueueAll".into(),
            receiver: Some("this.repo".into()),
            arg_index: 0,
            raw_expr: "assetIds.map((id) => ({ name: JobEnum.FileDelete, data: { id } }))".into(),
            resolved_value: None,
            role: CallLiteralRole::Business,
            line: 45,
        });
        scratch.call_slices.push(CallSliceSignal {
            caller: destructured_caller,
            callee_name: "enqueue".into(),
            receiver: Some("this.repo".into()),
            arg_index: 0,
            raw_expr: "{ name: \"{JobEnum.FileDelete}\", data: { id: assetId } }".into(),
            resolved_value: None,
            role: CallLiteralRole::Business,
            line: 50,
        });
        scratch.const_tables.insert(
            fidx,
            vec![crate::graph::scratch::ConstEntry {
                name: "JobEnum.FileDelete".into(),
                value: "file-delete".into(),
                is_exported: true,
                is_call_derived: false,
            }],
        );

        run_pass(&mut g, &mut scratch);

        let billing_topic = g
            .get_by_id(&ids::topic_id("SyncBillingJob"))
            .expect("SyncBillingJob topic materialized via interface + destructured wrapper");
        assert_eq!(g.node(billing_topic).name, "SyncBillingJob");
        assert!(g
            .out_edges(cron_caller)
            .any(|e| e.to == billing_topic && e.kind == RelationshipKind::PublishesTo));

        let delete_topic = g
            .get_by_id(&ids::topic_id("file-delete"))
            .expect("file-delete topic materialized via array wrapper + enum");
        assert_eq!(g.node(delete_topic).name, "file-delete");
        for caller in [delete_caller, batch_caller, destructured_caller] {
            assert!(g
                .out_edges(caller)
                .any(|e| e.to == delete_topic && e.kind == RelationshipKind::PublishesTo));
        }
    }

    #[test]
    fn metadata_reflection_and_di_token_patterns_materialize_topics_without_false_positives() {
        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();

        let (fidx, _) = g.add_node_or_get(GraphNode::new(
            "file:src/queues.ts",
            "queues.ts",
            NodeData::File(ce_ontology::FileProps {
                language: Some("typescript".into()),
                ..Default::default()
            }),
        ));
        let (pidx, _) = g.add_node_or_get(GraphNode::new(
            "proj:server",
            "server",
            NodeData::Project(ce_ontology::ProjectProps::default()),
        ));

        // --- Pattern 1A: Same-type reflector + consumer sink (@CustomJob -> SetMetadata(JOB_KEY) <-> Repo.setup/startWorkers) ---
        let (job_dec_fn, _) = g.add_node_or_get(GraphNode::new(
            "fn:CustomJob",
            "CustomJob",
            NodeData::Function(FunctionProps::default()),
        ));
        let (audit_dec_fn, _) = g.add_node_or_get(GraphNode::new(
            "fn:AuditEvent",
            "AuditEvent",
            NodeData::Function(FunctionProps::default()),
        ));
        let (repo_ty, _) = g.add_node_or_get(GraphNode::new(
            "type:WorkerRepo",
            "WorkerRepo",
            NodeData::Type(ce_ontology::TypeProps::default()),
        ));
        let (repo_setup, _) = g.add_node_or_get(GraphNode::new(
            "fn:WorkerRepo.setup",
            "setup",
            NodeData::Function(FunctionProps::default()),
        ));
        let (repo_start, _) = g.add_node_or_get(GraphNode::new(
            "fn:WorkerRepo.startWorkers",
            "startWorkers",
            NodeData::Function(FunctionProps::default()),
        ));
        let (audit_repo_ty, _) = g.add_node_or_get(GraphNode::new(
            "type:AuditRepo",
            "AuditRepo",
            NodeData::Type(ce_ontology::TypeProps::default()),
        ));
        let (audit_setup, _) = g.add_node_or_get(GraphNode::new(
            "fn:AuditRepo.setup",
            "setup",
            NodeData::Function(FunctionProps::default()),
        ));
        let (handler_fn, _) = g.add_node_or_get(GraphNode::new(
            "fn:MediaSvc.handleThumb",
            "handleThumb",
            NodeData::Function(FunctionProps::default()),
        ));
        let (audit_handler_fn, _) = g.add_node_or_get(GraphNode::new(
            "fn:AuditSvc.onAudit",
            "onAudit",
            NodeData::Function(FunctionProps::default()),
        ));

        // --- Pattern 2: DI token-factory decorator (@InjectQueueToken(QueueEnum.Email) svc: QueueWrapper) ---
        let (inject_dec_fn, _) = g.add_node_or_get(GraphNode::new(
            "fn:InjectQueueToken",
            "InjectQueueToken",
            NodeData::Function(FunctionProps::default()),
        ));
        let (wrapper_ty, _) = g.add_node_or_get(GraphNode::new(
            "type:QueueWrapper",
            "QueueWrapper",
            NodeData::Type(ce_ontology::TypeProps::default()),
        ));
        let (wrapper_add, _) = g.add_node_or_get(GraphNode::new(
            "fn:QueueWrapper.add",
            "add",
            NodeData::Function(FunctionProps::default()),
        ));
        let (cfg_ty, _) = g.add_node_or_get(GraphNode::new(
            "type:ConfigService",
            "ConfigService",
            NodeData::Type(ce_ontology::TypeProps::default()),
        ));
        let (svc_ctor, _) = g.add_node_or_get(GraphNode::new(
            "fn:Mailer.constructor",
            "constructor",
            NodeData::Function(FunctionProps {
                kind: FunctionKind::Constructor,
                ..Default::default()
            }),
        ));

        for n in [
            job_dec_fn,
            audit_dec_fn,
            repo_ty,
            repo_setup,
            repo_start,
            audit_repo_ty,
            audit_setup,
            handler_fn,
            audit_handler_fn,
            inject_dec_fn,
            wrapper_ty,
            wrapper_add,
            cfg_ty,
            svc_ctor,
        ] {
            g.set_owner(n, Some(fidx), Some(pidx), 0);
        }
        g.add_edge(repo_ty, repo_setup, RelationshipKind::HasMethod, EdgeData::None);
        g.add_edge(repo_ty, repo_start, RelationshipKind::HasMethod, EdgeData::None);
        g.add_edge(audit_repo_ty, audit_setup, RelationshipKind::HasMethod, EdgeData::None);
        g.add_edge(wrapper_ty, wrapper_add, RelationshipKind::HasMethod, EdgeData::None);

        // Consumer sink on WorkerRepo.startWorkers, publish sink on QueueWrapper.add.
        scratch.dynamic_topic_sinks.push(crate::graph::scratch::DynamicTopicSink {
            publisher: repo_start,
            broker: Some(BrokerKind::BullMq),
            raw_channel: "queueName".into(),
            is_consumer: true,
        });
        scratch.dynamic_topic_sinks.push(crate::graph::scratch::DynamicTopicSink {
            publisher: wrapper_add,
            broker: Some(BrokerKind::BullMq),
            raw_channel: "jobName".into(),
            is_consumer: false,
        });

        // SetMetadata & reflector.get slices
        scratch.call_slices.push(CallSliceSignal {
            caller: job_dec_fn,
            callee_name: "SetMetadata".into(),
            receiver: None,
            arg_index: 0,
            raw_expr: "MetaKey.JobConfig".into(),
            resolved_value: None,
            role: CallLiteralRole::Business,
            line: 5,
        });
        scratch.call_slices.push(CallSliceSignal {
            caller: audit_dec_fn,
            callee_name: "SetMetadata".into(),
            receiver: None,
            arg_index: 0,
            raw_expr: "MetaKey.AuditConfig".into(),
            resolved_value: None,
            role: CallLiteralRole::Business,
            line: 8,
        });
        scratch.call_slices.push(CallSliceSignal {
            caller: repo_setup,
            callee_name: "get".into(),
            receiver: Some("reflector".into()),
            arg_index: 0,
            raw_expr: "MetaKey.JobConfig".into(),
            resolved_value: None,
            role: CallLiteralRole::Business,
            line: 20,
        });
        scratch.call_slices.push(CallSliceSignal {
            caller: audit_setup,
            callee_name: "get".into(),
            receiver: Some("reflector".into()),
            arg_index: 0,
            raw_expr: "MetaKey.AuditConfig".into(),
            resolved_value: None,
            role: CallLiteralRole::Business,
            line: 25,
        });

        // Decorator usage sites
        scratch.decorator_sites.push(crate::graph::scratch::DecoratorSiteSignal {
            target: handler_fn,
            owner: None,
            name: "CustomJob".into(),
            args: vec!["{ name: JobEnum.ThumbGen, queue: QueueEnum.Media }".into()],
            is_type_level: false,
            line: 42,
        });
        scratch.decorator_sites.push(crate::graph::scratch::DecoratorSiteSignal {
            target: audit_handler_fn,
            owner: None,
            name: "AuditEvent".into(),
            args: vec!["{ name: \"UserLoggedIn\" }".into()],
            is_type_level: false,
            line: 55,
        });

        // Pattern 2 DI decorator + parameter usages (one broker wrapper, one non-broker ConfigService)
        scratch.fn_params.push(crate::graph::scratch::FnParamSignal {
            function: inject_dec_fn,
            position: 0,
            name: "queueName".into(),
            data_type: Some("QueueEnum".into()),
            nature: None,
        });
        scratch.call_slices.push(CallSliceSignal {
            caller: inject_dec_fn,
            callee_name: "Inject".into(),
            receiver: None,
            arg_index: 0,
            raw_expr: "getToken(queueName)".into(),
            resolved_value: None,
            role: CallLiteralRole::Business,
            line: 60,
        });
        scratch.param_decorators.push(crate::graph::scratch::ParamDecoratorSignal {
            function: svc_ctor,
            param_pos: 0,
            param_name: "queue".into(),
            param_type: Some("QueueWrapper".into()),
            decorator_name: "InjectQueueToken".into(),
            arg0: "QueueEnum.Email".into(),
            line: 70,
        });
        scratch.param_decorators.push(crate::graph::scratch::ParamDecoratorSignal {
            function: svc_ctor,
            param_pos: 1,
            param_name: "cfg".into(),
            param_type: Some("ConfigService".into()),
            decorator_name: "InjectQueueToken".into(),
            arg0: "QueueEnum.FakeNonBroker".into(),
            line: 71,
        });

        scratch.const_tables.insert(
            fidx,
            vec![
                crate::graph::scratch::ConstEntry {
                    name: "JobEnum.ThumbGen".into(),
                    value: "thumb-gen".into(),
                    is_exported: true,
                    is_call_derived: false,
                },
                crate::graph::scratch::ConstEntry {
                    name: "QueueEnum.Email".into(),
                    value: "email-queue".into(),
                    is_exported: true,
                    is_call_derived: false,
                },
                crate::graph::scratch::ConstEntry {
                    name: "QueueEnum.FakeNonBroker".into(),
                    value: "fake-non-broker".into(),
                    is_exported: true,
                    is_call_derived: false,
                },
            ],
        );

        run_pass(&mut g, &mut scratch);

        // Pattern 1: @CustomJob materialized Topic("thumb-gen") + SUBSCRIBES_TO + EntryPoint
        let thumb_topic = g
            .get_by_id(&ids::topic_id("thumb-gen"))
            .expect("reflection-proven @CustomJob must materialize thumb-gen topic");
        assert!(g.out_edges(handler_fn).any(|e| {
            e.to == thumb_topic
                && e.kind == RelationshipKind::SubscribesTo
                && matches!(
                    &e.data,
                    EdgeData::Semantic(ev) if ev.line == Some(42) && ev.evidence_kind == Some(EvidenceKind::Subscribe)
                )
        }));
        assert!(
            g.get_by_id(&ids::entrypoint_id("server", "message-consumer", "thumb-gen"))
                .is_some(),
            "message-consumer EntryPoint must be materialized"
        );

        // Pattern 1 negative check: @AuditEvent has no broker sink -> MUST NOT create Topic
        assert!(
            g.get_by_id(&ids::topic_id("UserLoggedIn")).is_none(),
            "non-broker @AuditEvent must NOT materialize a broker Topic"
        );

        // Pattern 2: @InjectQueueToken on QueueWrapper materialized Topic("email-queue") + PUBLISHES_TO
        let email_topic = g
            .get_by_id(&ids::topic_id("email-queue"))
            .expect("DI token forwarding on proven broker wrapper must materialize email-queue");
        assert!(g.out_edges(svc_ctor).any(|e| {
            e.to == email_topic
                && e.kind == RelationshipKind::PublishesTo
                && matches!(
                    &e.data,
                    EdgeData::Semantic(ev) if ev.line == Some(70) && ev.evidence_kind == Some(EvidenceKind::Publish)
                )
        }));

        // Pattern 2 negative check: ConfigService is NOT a broker wrapper -> MUST NOT create Topic
        assert!(
            g.get_by_id(&ids::topic_id("fake-non-broker")).is_none(),
            "DI decorator on non-broker parameter type must NOT materialize a Topic"
        );
    }

    #[test]
    fn suppresses_command_params_dtos_and_non_runtime_projects() {
        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();

        let (dto_ty, _) = g.add_node_or_get(GraphNode::new(
            "sym:lsp:Type:ExecuteCommandParams",
            "ExecuteCommandParams",
            NodeData::Type(TypeProps {
                kind: TypeKind::Class,
                ..Default::default()
            }),
        ));
        let (h_ty, _) = g.add_node_or_get(GraphNode::new(
            "sym:lsp:Type:ExecuteCommandHandler",
            "ExecuteCommandHandler",
            NodeData::Type(TypeProps {
                kind: TypeKind::Class,
                ..Default::default()
            }),
        ));
        let (h_fn, _) = g.add_node_or_get(GraphNode::new(
            "sym:lsp:Fn:Handle",
            "Handle",
            NodeData::Function(FunctionProps {
                kind: FunctionKind::Method,
                ..Default::default()
            }),
        ));
        g.add_edge(h_ty, h_fn, RelationshipKind::HasMethod, EdgeData::None);
        scratch.fn_params.push(FnParamSignal {
            function: h_fn,
            position: 0,
            name: "params".into(),
            data_type: Some("ExecuteCommandParams".into()),
            nature: None,
        });
        let _ = dto_ty;

        let (docs_proj, _) = g.add_node_or_get(GraphNode::new(
            "proj:docs",
            "docs-site",
            NodeData::Project(ce_ontology::ProjectProps {
                role: "Docs".into(),
                ..Default::default()
            }),
        ));
        let (docs_h, _) = g.add_node_or_get(GraphNode::new(
            "sym:docs:Type:SampleOrderHandler",
            "SampleOrderHandler",
            NodeData::Type(TypeProps {
                kind: TypeKind::Class,
                ..Default::default()
            }),
        ));
        g.set_owner(docs_h, None, Some(docs_proj), 0);
        scratch.type_hints.insert(
            docs_h,
            TypeScratchHints {
                base_types: vec!["IRequestHandler<SampleOrderCommand, bool>".into()],
                ..Default::default()
            },
        );

        run_pass(&mut g, &mut scratch);

        assert!(
            g.collect_kind(NodeKind::Message).is_empty(),
            "non-bus ExecuteCommandParams DTO and Docs project must NOT emit Message nodes"
        );
    }
}
