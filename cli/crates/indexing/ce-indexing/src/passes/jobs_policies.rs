//! Stage 5.6d: Authorization `Policy` guards, scheduled `Job`s, and `CloudService` hosting links.

use ce_ontology::{EdgeData, GraphNode, JobProps, NodeData, NodeKind, PolicyProps, RelationshipKind};
use rustc_hash::FxHashMap;

use crate::graph::NodeIdx;
use crate::ids;
use crate::passes::{GraphPass, PassContext, PassStats};

pub struct JobsPoliciesPass;

impl GraphPass for JobsPoliciesPass {
    fn name(&self) -> &'static str {
        "5.6d_jobs_policies"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let mut stats = PassStats::default();
        let sem_struct = ctx.graph.get_by_id(ids::SEMANTIC_STRUCT_ID);

        // Pre-index `Function -> Vec<Endpoint>` and `Type -> Vec<Endpoint>` so auth annotations
        // on controller types or handler methods emit canonical `(Endpoint)-[:GUARDED_BY]->(Policy)`.
        let mut fn_to_endpoints: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
        let mut type_to_endpoints: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
        let mut fn_to_messages: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
        let mut type_to_messages: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
        for msg_idx in ctx.graph.nodes_of_kind(NodeKind::Message) {
            for e in ctx.graph.out_edges(msg_idx) {
                if matches!(
                    e.kind,
                    RelationshipKind::Triggers | RelationshipKind::ImplementedBy
                ) {
                    match ctx.graph.node(e.to).kind() {
                        NodeKind::Function => fn_to_messages.entry(e.to).or_default().push(msg_idx),
                        NodeKind::Type => type_to_messages.entry(e.to).or_default().push(msg_idx),
                        _ => {}
                    }
                }
            }
        }
        for ep_idx in ctx.graph.nodes_of_kind(NodeKind::Endpoint) {
            for e in ctx.graph.out_edges(ep_idx) {
                if matches!(
                    e.kind,
                    RelationshipKind::ExposedBy | RelationshipKind::Triggers
                ) {
                    match ctx.graph.node(e.to).kind() {
                        NodeKind::Function => {
                            fn_to_endpoints.entry(e.to).or_default().push(ep_idx);
                        }
                        NodeKind::Type => {
                            type_to_endpoints.entry(e.to).or_default().push(ep_idx);
                        }
                        _ => {}
                    }
                }
            }
            for e in ctx.graph.in_edges(ep_idx) {
                if e.kind == RelationshipKind::Exposes {
                    match ctx.graph.node(e.from).kind() {
                        NodeKind::Function => {
                            fn_to_endpoints.entry(e.from).or_default().push(ep_idx);
                        }
                        NodeKind::Type => {
                            type_to_endpoints.entry(e.from).or_default().push(ep_idx);
                        }
                        _ => {}
                    }
                }
            }
        }
        for tidx in ctx.graph.nodes_of_kind(NodeKind::Type) {
            for e in ctx.graph.out_edges(tidx) {
                if e.kind == RelationshipKind::HasMethod
                    && let Some(eps) = fn_to_endpoints.get(&e.to)
                {
                    type_to_endpoints.entry(tidx).or_default().extend(eps.iter().copied());
                }
            }
        }

        // 1. Authorization policies & scheduled jobs on `Type` and `Function` declarations.
        for kind in [NodeKind::Type, NodeKind::Function] {
            let indices = ctx.graph.collect_kind(kind);
            for idx in indices {
                let (attrs, lang) = match ctx.graph.data(idx) {
                    NodeData::Type(tp) => (tp.attributes.clone(), tp.language.clone()),
                    NodeData::Function(fp) => (fp.attributes.clone(), fp.language.clone()),
                    _ => continue,
                };
                let src_file = ctx.graph.owner_file(idx);
                let src_proj = ctx.graph.owner_project(idx);
                let src_fp = ctx.graph.node(idx).file_path.clone();
                let profile = ctx
                    .semantics
                    .profile_for_language(lang.as_deref().unwrap_or(""));
                for attr in attrs {
                    let attr_head = attr
                        .trim()
                        .trim_start_matches('@')
                        .split('(')
                        .next()
                        .unwrap_or(&attr)
                        .trim();
                    let short = attr_head.rsplit(['.', ':']).next().unwrap_or(attr_head).trim();
                    let clean = short.strip_suffix("Attribute").unwrap_or(short);
                    let is_anon = is_anonymous_policy_name(clean);
                    if is_anon
                        || profile
                            .auth_annotations
                            .iter()
                            .any(|a| a.eq_ignore_ascii_case(clean))
                    {
                        let pkind = if is_anon {
                            "anonymous"
                        } else {
                            "authorization"
                        };
                        // Scope Policy ID by normalized arguments (e.g. `Roles = "Admin"` vs `Roles = "User"`
                        // vs bare `[Authorize]`) so roles from one controller never leak onto unrelated controllers.
                        let policy_key = match attr.find('(') {
                            Some(pos) => {
                                let args_norm: String = attr[pos..]
                                    .chars()
                                    .filter(|c| !c.is_whitespace())
                                    .collect();
                                if args_norm == "()" || args_norm.is_empty() {
                                    clean.to_owned()
                                } else {
                                    format!("{clean}:{args_norm}")
                                }
                            }
                            None => clean.to_owned(),
                        };
                        let mut pnode = GraphNode::new(
                            ids::policy_id("auth", &policy_key),
                            clean,
                            NodeData::Policy(PolicyProps {
                                kind: pkind.to_owned(),
                                expression: Some(attr.clone()),
                            }),
                        );
                        pnode.file_path = src_fp.clone();
                        let (pidx, inserted) = ctx.graph.add_node_or_get(pnode);
                        if inserted {
                            ctx.graph.set_owner(pidx, src_file, src_proj, 0);
                            stats.nodes_added += 1;
                        }
                        if let Some(ss) = sem_struct
                            && ctx
                                .graph
                                .add_edge(ss, pidx, RelationshipKind::Contains, EdgeData::None)
                                .is_some()
                        {
                            stats.edges_added += 1;
                        }
                        if let Some(fidx) = src_file
                            && ctx
                                .graph
                                .add_edge(pidx, fidx, RelationshipKind::DeclaredIn, EdgeData::None)
                                .is_some()
                        {
                            stats.edges_added += 1;
                        }
                        let policy_rel = if kind == NodeKind::Type {
                            RelationshipKind::ImplementedBy
                        } else {
                            RelationshipKind::EnforcedBy
                        };
                        if ctx
                            .graph
                            .add_edge(pidx, idx, policy_rel, EdgeData::None)
                            .is_some()
                        {
                            stats.edges_added += 1;
                        }
                        let eps = if kind == NodeKind::Type {
                            type_to_endpoints.get(&idx)
                        } else {
                            fn_to_endpoints.get(&idx)
                        };
                        if let Some(ep_list) = eps {
                            let roles = extract_roles_from_expr(clean, &attr);
                            for &ep_idx in ep_list {
                                if ctx
                                    .graph
                                    .add_edge(ep_idx, pidx, RelationshipKind::GuardedBy, EdgeData::None)
                                    .is_some()
                                {
                                    stats.edges_added += 1;
                                }
                                apply_policy_to_endpoint(ctx.graph, ep_idx, is_anon, &roles);
                            }
                        }
                        let msgs = if kind == NodeKind::Type {
                            type_to_messages.get(&idx)
                        } else {
                            fn_to_messages.get(&idx)
                        };
                        if let Some(msg_list) = msgs {
                            for &msg_idx in msg_list {
                                if ctx
                                    .graph
                                    .add_edge(msg_idx, pidx, RelationshipKind::GuardedBy, EdgeData::None)
                                    .is_some()
                                {
                                    stats.edges_added += 1;
                                }
                            }
                        }
                    }

                    let is_test_symbol = matches!(
                        ctx.graph.data(idx),
                        NodeData::Function(fp) if fp.is_test
                    ) || src_file.is_some_and(|f| {
                        matches!(ctx.graph.data(f), NodeData::File(fp) if fp.is_test)
                    }) || src_proj.is_some_and(|p| {
                        matches!(ctx.graph.data(p), NodeData::Project(pp) if pp.is_test)
                    }) || profile.is_test_annotation(&attr);

                    if kind == NodeKind::Function
                        && !is_test_symbol
                        && (profile
                            .job_annotations
                            .iter()
                            .any(|j| j.eq_ignore_ascii_case(clean))
                            || ce_semantics::typed_bridge::is_job_annotation(clean))
                    {
                        let (proj_key, line, fn_name, file_path) = match ctx.graph.data(idx) {
                            NodeData::Function(fp) => (
                                fp.project_name.as_deref().unwrap_or("default").to_owned(),
                                fp.start_line,
                                ctx.graph.node(idx).name.clone(),
                                ctx.graph.node(idx).file_path.clone(),
                            ),
                            _ => continue,
                        };
                        let mut jnode = GraphNode::new(
                            ids::job_id(&proj_key, &fn_name, line),
                            fn_name,
                            NodeData::Job(JobProps {
                                schedule: None,
                                framework: Some(clean.to_owned()),
                                line,
                            }),
                        );
                        jnode.file_path = file_path;
                        let (jidx, inserted) = ctx.graph.add_node_or_get(jnode);
                        if inserted {
                            ctx.graph.set_owner(jidx, src_file, src_proj, 0);
                            stats.nodes_added += 1;
                        }
                        if let Some(ss) = sem_struct
                            && ctx
                                .graph
                                .add_edge(ss, jidx, RelationshipKind::Contains, EdgeData::None)
                                .is_some()
                        {
                            stats.edges_added += 1;
                        }
                        if let Some(fidx) = src_file
                            && ctx
                                .graph
                                .add_edge(jidx, fidx, RelationshipKind::DeclaredIn, EdgeData::None)
                                .is_some()
                        {
                            stats.edges_added += 1;
                        }
                        if ctx
                            .graph
                            .add_edge(jidx, idx, RelationshipKind::Triggers, EdgeData::None)
                            .is_some()
                        {
                            stats.edges_added += 1;
                        }
                    }
                }
                // Background worker base-type jobs (e.g. C# `BackgroundService` / `IHostedService`).
                if kind == NodeKind::Type
                    && let Some(hints) = ctx.scratch.type_hints.get(&idx)
                    && let Some(matched_base) = hints
                        .base_types
                        .iter()
                        .find(|b| ce_semantics::typed_bridge::is_job_base_type(b))
                {
                    let (proj_key, line, ty_name, file_path) = match ctx.graph.data(idx) {
                        NodeData::Type(tp) => (
                            tp.project_name.as_deref().unwrap_or("default").to_owned(),
                            tp.start_line,
                            ctx.graph.node(idx).name.clone(),
                            ctx.graph.node(idx).file_path.clone(),
                        ),
                        _ => continue,
                    };
                    let mut jnode = GraphNode::new(
                        ids::job_id(&proj_key, &ty_name, line),
                        ty_name,
                        NodeData::Job(JobProps {
                            schedule: None,
                            framework: Some(matched_base.clone()),
                            line,
                        }),
                    );
                    jnode.file_path = file_path;
                    let (jidx, inserted) = ctx.graph.add_node_or_get(jnode);
                    if inserted {
                        ctx.graph.set_owner(jidx, src_file, src_proj, 0);
                        stats.nodes_added += 1;
                    }
                    if let Some(ss) = sem_struct
                        && ctx
                            .graph
                            .add_edge(ss, jidx, RelationshipKind::Contains, EdgeData::None)
                            .is_some()
                    {
                        stats.edges_added += 1;
                    }
                    if let Some(fidx) = src_file
                        && ctx
                            .graph
                            .add_edge(jidx, fidx, RelationshipKind::DeclaredIn, EdgeData::None)
                            .is_some()
                    {
                        stats.edges_added += 1;
                    }
                    if ctx
                        .graph
                        .add_edge(jidx, idx, RelationshipKind::ImplementedBy, EdgeData::None)
                        .is_some()
                    {
                        stats.edges_added += 1;
                    }
                }
            }
        }

        // 1b. Propagate `(Type|Function)-[:PROTECTED_BY|GUARDED_BY]->(Policy)` onto owned endpoints,
        //     then propagate `(Endpoint)-[:GUARDED_BY|PROTECTED_BY]->(Policy)` onto `EndpointProps.{required_roles, is_anonymous}`.
        for kind in [NodeKind::Type, NodeKind::Function] {
            for idx in ctx.graph.collect_kind(kind) {
                let attached_policies: Vec<NodeIdx> = ctx
                    .graph
                    .out_edges(idx)
                    .filter(|e| {
                        e.kind == RelationshipKind::GuardedBy
                            && ctx.graph.node(e.to).kind() == NodeKind::Policy
                    })
                    .map(|e| e.to)
                    .collect();
                if attached_policies.is_empty() {
                    continue;
                }
                let eps = if kind == NodeKind::Type {
                    type_to_endpoints.get(&idx)
                } else {
                    fn_to_endpoints.get(&idx)
                };
                if let Some(ep_list) = eps {
                    for &ep_idx in ep_list {
                        for &pidx in &attached_policies {
                            if ctx
                                .graph
                                .add_edge(ep_idx, pidx, RelationshipKind::GuardedBy, EdgeData::None)
                                .is_some()
                            {
                                stats.edges_added += 1;
                            }
                        }
                    }
                }
            }
        }
        // 1c. Propagate `(Policy)-[:ENFORCED_BY]->(HelperFunction)` (e.g. Minimal API
        //     `orders.MapOrdersApiV1().RequireAuthorization()`) onto every `Endpoint` declared
        //     inside that route-mapping helper function's file and line range.
        let policy_enforced_helpers: Vec<(NodeIdx, NodeIdx)> = ctx
            .graph
            .nodes_of_kind(NodeKind::Policy)
            .flat_map(|pidx| {
                ctx.graph
                    .out_edges(pidx)
                    .filter(|e| {
                        e.kind == RelationshipKind::EnforcedBy
                            && ctx.graph.node(e.to).kind() == NodeKind::Function
                    })
                    .map(move |e| (pidx, e.to))
            })
            .collect();
        if !policy_enforced_helpers.is_empty() {
            let mut eps_by_file: FxHashMap<NodeIdx, Vec<(NodeIdx, u32)>> = FxHashMap::default();
            for ep_idx in ctx.graph.nodes_of_kind(NodeKind::Endpoint) {
                if let Some(fidx) = ctx.graph.owner_file(ep_idx) {
                    let line = match ctx.graph.data(ep_idx) {
                        NodeData::Endpoint(ep) => ep.line,
                        _ => 0,
                    };
                    eps_by_file.entry(fidx).or_default().push((ep_idx, line));
                }
            }
            for (pidx, helper_fn) in policy_enforced_helpers {
                let Some(helper_file) = ctx.graph.owner_file(helper_fn) else {
                    continue;
                };
                let (fn_start, fn_end) = match ctx.graph.data(helper_fn) {
                    NodeData::Function(fp) => (fp.start_line, fp.end_line),
                    _ => continue,
                };
                if let Some(file_eps) = eps_by_file.get(&helper_file) {
                    for &(ep_idx, ep_line) in file_eps {
                        let in_span = fn_end == 0
                            || (ep_line >= fn_start && ep_line <= fn_end);
                        if in_span
                            && ctx
                                .graph
                                .add_edge(ep_idx, pidx, RelationshipKind::GuardedBy, EdgeData::None)
                                .is_some()
                        {
                            stats.edges_added += 1;
                        }
                    }
                }
            }
        }
        for ep_idx in ctx.graph.collect_kind(NodeKind::Endpoint) {
            let policies: Vec<(String, String, Option<String>)> = ctx
                .graph
                .out_edges(ep_idx)
                .filter(|e| e.kind == RelationshipKind::GuardedBy)
                .filter_map(|e| match ctx.graph.data(e.to) {
                    NodeData::Policy(pp) => Some((
                        ctx.graph.node(e.to).name.clone(),
                        pp.kind.clone(),
                        pp.expression.clone(),
                    )),
                    _ => None,
                })
                .collect();
            for (pname, pkind, pexpr) in policies {
                let is_anon = pkind.eq_ignore_ascii_case("anonymous")
                    || is_anonymous_policy_name(&pname);
                let roles = if pkind.eq_ignore_ascii_case("role") {
                    pexpr
                        .as_deref()
                        .filter(|s| !s.contains('('))
                        .unwrap_or(&pname)
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect()
                } else {
                    pexpr
                        .as_deref()
                        .map(|ex| extract_roles_from_expr(&pname, ex))
                        .unwrap_or_default()
                };
                apply_policy_to_endpoint(ctx.graph, ep_idx, is_anon, &roles);
            }
        }
        link_policies_to_enforcing_guards(ctx.graph, &mut stats);

        // 2. Connect projects to owned `CloudService` / `Container` / `CloudResource` hosting nodes.
        for cidx in ctx.graph.collect_kind(NodeKind::CloudService) {
            if let Some(pidx) = ctx.graph.owner_project(cidx)
                && ctx
                    .graph
                    .add_edge(pidx, cidx, RelationshipKind::HostedIn, EdgeData::None)
                    .is_some()
            {
                stats.edges_added += 1;
            }
        }
        for cidx in ctx.graph.collect_kind(NodeKind::Container) {
            if let Some(pidx) = ctx.graph.owner_project(cidx)
                && ctx
                    .graph
                    .add_edge(pidx, cidx, RelationshipKind::HostedIn, EdgeData::None)
                    .is_some()
            {
                stats.edges_added += 1;
            }
        }
        for ridx in ctx.graph.collect_kind(NodeKind::CloudResource) {
            if let Some(pidx) = ctx.graph.owner_project(ridx)
                && ctx
                    .graph
                    .add_edge(pidx, ridx, RelationshipKind::DependsOn, EdgeData::None)
                    .is_some()
            {
                stats.edges_added += 1;
            }
        }

        prune_test_only_jobs(ctx.graph, &mut stats);
        stats
    }
}

fn is_test_or_docs_job_node(graph: &crate::graph::WorkGraph, idx: NodeIdx) -> bool {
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
        || graph
            .owner_project(idx)
            .is_some_and(|p| matches!(graph.data(p), NodeData::Project(pp) if pp.is_test))
}

fn prune_test_only_jobs(graph: &mut crate::graph::WorkGraph, stats: &mut PassStats) {
    let jobs = graph.collect_kind(NodeKind::Job);
    for jidx in jobs {
        let handlers: Vec<NodeIdx> = graph
            .out_edges(jidx)
            .filter(|e| {
                matches!(
                    e.kind,
                    RelationshipKind::Triggers | RelationshipKind::ImplementedBy
                ) && graph.is_alive(e.to)
            })
            .map(|e| e.to)
            .collect();
        let all_test = if !handlers.is_empty() {
            handlers.iter().all(|&h| is_test_or_docs_job_node(graph, h))
        } else {
            is_test_or_docs_job_node(graph, jidx)
        };
        if all_test && graph.tombstone_node(jidx) {
            stats.nodes_pruned += 1;
        }
    }
}

fn link_policies_to_enforcing_guards(graph: &mut crate::graph::WorkGraph, stats: &mut PassStats) {
    let mut types_by_name: FxHashMap<String, Vec<NodeIdx>> = FxHashMap::default();
    for tidx in graph.collect_kind(NodeKind::Type) {
        let low = graph.node(tidx).name.trim().to_ascii_lowercase();
        if !low.is_empty() {
            types_by_name.entry(low).or_default().push(tidx);
        }
    }
    let mut fns_by_name: FxHashMap<String, Vec<NodeIdx>> = FxHashMap::default();
    for fidx in graph.collect_kind(NodeKind::Function) {
        let low = graph.node(fidx).name.trim().to_ascii_lowercase();
        if !low.is_empty() {
            fns_by_name.entry(low).or_default().push(fidx);
        }
    }

    let mut edges_to_add: Vec<(NodeIdx, NodeIdx)> = Vec::new();
    for pidx in graph.collect_kind(NodeKind::Policy) {
        let pname = graph.node(pidx).name.trim().to_ascii_lowercase();
        if pname.is_empty() || is_anonymous_policy_name(&pname) || pname == "authorize" {
            continue;
        }
        if let Some(type_indices) = types_by_name.get(&pname) {
            for &tidx in type_indices {
                for e in graph.out_edges(tidx) {
                    if matches!(
                        e.kind,
                        RelationshipKind::HasMethod
                            | RelationshipKind::Declares
                            | RelationshipKind::Contains
                    ) && graph.node(e.to).kind() == NodeKind::Function
                    {
                        edges_to_add.push((pidx, e.to));
                    }
                }
            }
        } else if let Some(fn_indices) = fns_by_name.get(&pname) {
            for &fidx in fn_indices {
                edges_to_add.push((pidx, fidx));
            }
        }
    }
    for (pidx, fidx) in edges_to_add {
        if graph
            .add_edge(pidx, fidx, RelationshipKind::EnforcedBy, EdgeData::None)
            .is_some()
        {
            stats.edges_added += 1;
        }
    }
}

fn is_anonymous_policy_name(name: &str) -> bool {
    ce_semantics::lexicon::is_anonymous_policy_token(name)
}

fn extract_roles_from_expr(policy_name: &str, expr: &str) -> Vec<String> {
    let mut roles = Vec::new();
    let Some((_, after_open)) = expr.split_once('(') else {
        return roles;
    };
    let inner = after_open.rsplit_once(')').map(|(a, _)| a).unwrap_or(after_open);
    let _ = policy_name;
    let bytes = inner.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let q = bytes[i];
        if q == b'"' || q == b'\'' {
            let start = i + 1;
            if let Some(rel_end) = inner[start..].find(q as char) {
                let lit = &inner[start..start + rel_end];
                for part in lit.split(',') {
                    let r = part.trim();
                    if !r.is_empty() && !r.contains('(') && !roles.iter().any(|x| x == r) {
                        roles.push(r.to_owned());
                    }
                }
                i = start + rel_end + 1;
                continue;
            }
        }
        i += 1;
    }
    roles
}

fn apply_policy_to_endpoint(
    graph: &mut crate::graph::WorkGraph,
    ep_idx: NodeIdx,
    is_anon: bool,
    roles: &[String],
) {
    let NodeData::Endpoint(ep) = graph.data_mut(ep_idx) else {
        return;
    };
    if is_anon {
        ep.is_anonymous = true;
    }
    if !roles.is_empty() {
        let mut merged: Vec<String> = ep
            .required_roles
            .as_deref()
            .unwrap_or("")
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        for r in roles {
            if !merged.iter().any(|x| x == r) {
                merged.push(r.clone());
            }
        }
        if !merged.is_empty() {
            ep.required_roles = Some(merged.join(","));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::WorkGraph;
    use crate::graph::scratch::AnalysisScratch;
    use crate::passes::GraphPass;
    use crate::semantics::SemanticsRegistry;
    use ce_ontology::{EndpointProps, FunctionKind, FunctionProps, TypeKind, TypeProps};
    use ce_parser_sdk::ParserRegistry;

    #[test]
    fn authorize_attributes_with_different_roles_produce_distinct_policies() {
        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();

        let make_ctrl = |g: &mut WorkGraph, name: &str, attr: &str, route: &str| {
            let (tidx, _) = g.add_node_or_get(GraphNode::new(
                format!("sym:{name}.cs:Type:{name}"),
                name,
                NodeData::Type(TypeProps {
                    kind: TypeKind::Class,
                    language: Some("csharp".to_owned()),
                    attributes: vec![attr.to_owned()],
                    ..Default::default()
                }),
            ));
            let (fidx, _) = g.add_node_or_get(GraphNode::new(
                format!("sym:{name}.cs:Function:{name}.Get"),
                "Get",
                NodeData::Function(FunctionProps {
                    kind: FunctionKind::Method,
                    language: Some("csharp".to_owned()),
                    ..Default::default()
                }),
            ));
            let (epidx, _) = g.add_node_or_get(GraphNode::new(
                format!("ep:api:GET:{route}"),
                format!("GET {route}"),
                NodeData::Endpoint(EndpointProps {
                    http_method: ce_ontology::EndpointVerb::Get,
                    route: route.to_owned(),
                    ..Default::default()
                }),
            ));
            g.add_edge(tidx, fidx, RelationshipKind::HasMethod, EdgeData::None);
            g.add_edge(epidx, fidx, RelationshipKind::ExposedBy, EdgeData::None);
            epidx
        };

        let ep_admin = make_ctrl(&mut g, "AdminCtrl", "Authorize(Roles = \"Admin\")", "/admin");
        let ep_user = make_ctrl(&mut g, "UserCtrl", "Authorize(Roles = \"User\")", "/user");
        let ep_bare = make_ctrl(&mut g, "BareCtrl", "Authorize", "/bare");

        let parsers = ParserRegistry::new();
        let semantics = SemanticsRegistry::with_all_platforms();
        let opts = crate::IndexOptions::new(".", ".ce/graph.db");
        let mut ctx = PassContext {
            graph: &mut g,
            scratch: &mut scratch,
            parsers: &parsers,
            semantics: &semantics,
            options: &opts,
        };
        JobsPoliciesPass.run(&mut ctx);

        let policies = g.collect_kind(NodeKind::Policy);
        assert_eq!(policies.len(), 3, "each distinct Authorize expression must get its own Policy node");

        let policy_for = |ep: NodeIdx| -> Vec<String> {
            g.out_edges(ep)
                .filter(|e| e.kind == RelationshipKind::GuardedBy)
                .map(|e| g.node(e.to).id.clone())
                .collect()
        };
        let p_admin = policy_for(ep_admin);
        let p_user = policy_for(ep_user);
        let p_bare = policy_for(ep_bare);
        assert_eq!(p_admin.len(), 1);
        assert_eq!(p_user.len(), 1);
        assert_eq!(p_bare.len(), 1);
        assert_ne!(p_admin, p_user);
        assert_ne!(p_admin, p_bare);
        assert_ne!(p_user, p_bare);
    }
}
