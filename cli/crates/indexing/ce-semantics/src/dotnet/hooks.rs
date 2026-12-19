//! Strictly bounded UAST-only `.NET` semantic hooks (`ce-semantics/src/dotnet/hooks.rs`).
//!
//! Operates exclusively on `&UastArena` and `&mut UastExtractOutput` — zero `tree-sitter`.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::{NodeId, NodePayload, NodeRange, SyntaxModifiers, UastArena};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;

use crate::{
    ExtractedEdge, ExtractedNode, SemanticFileContext, UastExtractOutput, UnresolvedRef, ids,
    normalize_http_route, promote_file_calls_to_module_init,
};

/// C# UAST-only hook: `DbContext` marker, `using` tag, `static Main` entrypoint, top-level
/// statements (`Program.cs`) `EntryPoint` + module-init promotion, ASP.NET `[Authorize]` policies,
/// Minimal API `MapGroup` route composition, and EF Core Fluent API `ToTable(...)`.
pub fn apply_csharp_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let file_id = ctx.file_id();
    let project_key = ctx.project_name.unwrap_or("default");

    let db_ctx_type_ids: FxHashSet<&str> = out
        .semantics
        .base_types
        .iter()
        .filter(|bt| matches!(bt.base_simple, "DbContext" | "IdentityDbContext"))
        .map(|bt| bt.type_id.as_str())
        .collect();
    if !db_ctx_type_ids.is_empty() {
        for node in &mut out.parsed.nodes {
            if node.kind == NodeKind::Type && db_ctx_type_ids.contains(node.id.as_str()) {
                node.set_prop("is_db_context", true);
            }
        }
    }

    let mut same_file_interfaces: FxHashSet<String> = FxHashSet::default();
    let mut same_file_interface_ids: FxHashSet<String> = FxHashSet::default();
    for node in &out.parsed.nodes {
        if node.kind == NodeKind::Type
            && node.prop("type_kind").and_then(|v| v.as_str()) == Some("interface")
        {
            same_file_interfaces.insert(node.name.clone());
            same_file_interface_ids.insert(node.id.clone());
        }
    }
    for uref in &mut out.parsed.unresolved_refs {
        if uref.kind == RelationshipKind::InheritsFrom
            && !same_file_interface_ids.contains(&uref.from_id)
            && (same_file_interfaces.contains(uref.target_name.as_str())
                || is_csharp_interface_name(&uref.target_name))
        {
            uref.kind = RelationshipKind::Implements;
        }
    }

    for uref in &mut out.parsed.unresolved_refs {
        if uref.from_id == file_id
            && uref.kind == RelationshipKind::DependsOn
            && !uref.properties.iter().any(|(k, _)| k == "import_kind")
        {
            uref.properties
                .push(("import_kind".to_owned(), serde_json::json!("using")));
        }
    }

    if !out.is_test {
        let mut main_methods: Vec<(String, u32, u32)> = out
            .parsed
            .nodes
            .iter()
            .filter(|n| {
                n.kind == NodeKind::Function
                    && n.name == "Main"
                    && n.prop("member_kind").and_then(|v| v.as_str()) == Some("method")
                    && n.prop("is_static").and_then(|v| v.as_bool()) == Some(true)
                    && n.prop("is_test").and_then(|v| v.as_bool()) != Some(true)
            })
            .map(|n| {
                let sl = n
                    .prop("start_line")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(1) as u32;
                let el = n
                    .prop("end_line")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(sl as u64) as u32;
                (n.id.clone(), sl, el)
            })
            .collect();
        if main_methods.is_empty() {
            // Typed bridge (`apply_uast_hook_typed`) leaves L3 `Function` nodes out of `out.parsed`;
            // discover `static Main` directly from the live UAST and `out.semantics.methods`.
            let src = ctx.source;
            let mut method_id_by_line: FxHashMap<u32, String> = FxHashMap::default();
            for m in &out.semantics.methods {
                if m.method_name == "Main" && !m.method_id.is_empty() {
                    method_id_by_line.insert(m.line, m.method_id.clone());
                }
            }
            arena.walk_preorder_pruning(root, |id| {
                let Some(node) = arena.get(id) else {
                    return false;
                };
                if let NodePayload::TypeDeclaration {
                    name: tname_slice,
                    members,
                    ..
                } = &node.payload
                {
                    let tname = arena.slice_trimmed(*tname_slice, src);
                    visit_type_members(arena, *members, &mut |mid| {
                        if let Some(mn) = arena.get(mid)
                            && let NodePayload::FunctionDeclaration {
                                name, modifiers, ..
                            } = &mn.payload
                            && arena.slice_trimmed(*name, src) == "Main"
                            && modifiers.contains(SyntaxModifiers::STATIC)
                        {
                            let (sl, el) = mn.span.line_range_1based();
                            let fn_id = method_id_by_line.get(&sl).cloned().unwrap_or_else(|| {
                                if tname.is_empty() {
                                    ids::function_id(ctx.file_path, "Main")
                                } else {
                                    ids::function_id(ctx.file_path, &format!("{tname}.Main"))
                                }
                            });
                            main_methods.push((fn_id, sl, el));
                        }
                    });
                }
                true
            });
        }
        let ep_proj_key = ctx.project_name.or(ctx.project_id).unwrap_or("default");
        let mut emitted_main_eps: FxHashSet<String> = FxHashSet::default();
        for (fn_id, sl, el) in main_methods {
            let ep_id = ids::entrypoint_id(ep_proj_key, "main-method", "Main");
            if emitted_main_eps.insert(ep_id.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::EntryPoint, "Main")
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language("csharp")
                        .with_line_range(sl, el)
                        .with_prop("entrypoint_kind", "main-method"),
                );
                out.parsed.add_edge(ExtractedEdge::new(
                    &file_id,
                    &ep_id,
                    RelationshipKind::HasEntrypoint,
                ));
            }
            out.parsed.add_edge(ExtractedEdge::new(
                &ep_id,
                &fn_id,
                RelationshipKind::ImplementedBy,
            ));
        }
    }

    if !out.is_test
        && let Some(gline) = out.first_top_level_stmt_line
    {
        let fname = ctx.file_name();
        let ep_id = ids::entrypoint_id(project_key, "top-level", fname);
        out.parsed.add_node(
            ExtractedNode::new(&ep_id, NodeKind::EntryPoint, fname)
                .with_path(ctx.file_path)
                .with_file_path(ctx.file_path)
                .with_language("csharp")
                .with_line_range(gline, gline)
                .with_prop("entrypoint_kind", "top-level"),
        );
        out.parsed.add_edge(ExtractedEdge::new(
            &file_id,
            &ep_id,
            RelationshipKind::HasEntrypoint,
        ));
        promote_file_calls_to_module_init(
            &mut out.parsed,
            ctx.file_path,
            &file_id,
            "csharp",
            out.is_test,
            true,
        );
    }

    if !out.is_test {
        let mut seen_nodes: FxHashSet<String> =
            out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
        apply_csharp_authorize_policies(arena, root, ctx, &file_id, out, &mut seen_nodes);
        apply_csharp_minimal_api_map_groups(
            arena,
            root,
            ctx,
            project_key,
            &file_id,
            out,
            &mut seen_nodes,
        );
        apply_csharp_interpolated_routes(
            arena,
            root,
            ctx,
            project_key,
            &file_id,
            out,
            &mut seen_nodes,
        );
        apply_csharp_ef_core_to_table(arena, root, ctx, &file_id, out, &mut seen_nodes);
        apply_csharp_ef_core_entity_tables_and_fks(arena, root, ctx, &file_id, out, &mut seen_nodes);
        apply_csharp_ef_core_dbcontext_calls(arena, root, ctx, out, &mut seen_nodes);
        apply_csharp_grpc_endpoints_and_clients(
            arena,
            root,
            ctx,
            project_key,
            &file_id,
            out,
            &mut seen_nodes,
        );
        apply_csharp_hotchocolate_graphql(
            arena,
            root,
            ctx,
            project_key,
            &file_id,
            out,
            &mut seen_nodes,
        );
        apply_csharp_aspnetcore_payloads_and_security(
            arena,
            root,
            ctx,
            project_key,
            &file_id,
            out,
            &mut seen_nodes,
        );
        apply_csharp_dapper_sql_calls(arena, root, ctx, &file_id, out, &mut seen_nodes);
        apply_csharp_cqrs_handlers(arena, root, ctx, &file_id, out, &mut seen_nodes);
        apply_csharp_authorize_post_stamp(out);
    }
    apply_csharp_test_framework(arena, root, ctx, out);
    super::enhancements::apply_csharp_uast_enhancements(arena, root, ctx, out);
}

fn is_csharp_interface_name(raw: &str) -> bool {
    let before = raw.split('<').next().unwrap_or(raw).trim();
    let simple = before.rsplit(['.', ':']).next().unwrap_or(before).trim();
    let b = simple.as_bytes();
    b.len() >= 2 && b[0] == b'I' && b[1].is_ascii_uppercase()
}

/// Captures `[Authorize(Policy = "...")]`, `[Authorize(Roles = "...")]`, `[Authorize("...")]`,
/// and bare `[Authorize]` on C# types and methods -> `Policy` node + `ProtectedBy` edge.
fn apply_csharp_authorize_policies<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    file_id: &str,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
) {
    let src = ctx.source;

    let mut type_ids: FxHashMap<&str, String> = FxHashMap::default();
    let mut fn_ids: FxHashMap<(&str, u32), String> = FxHashMap::default();
    for n in &out.parsed.nodes {
        match n.kind {
            NodeKind::Type => {
                type_ids.insert(n.name.as_str(), n.id.clone());
            }
            NodeKind::Function => {
                let sl = n.prop("start_line").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                fn_ids.insert((n.name.as_str(), sl), n.id.clone());
            }
            _ => {}
        }
    }

    let mut pending: Vec<(String, String, &'static str, Option<String>, u32)> = Vec::new();
    let mut stack: Vec<(NodeId, Option<String>)> = vec![(root, None)];
    while let Some((id, owner_type)) = stack.pop() {
        let Some(node) = arena.get(id) else {
            continue;
        };
        let mut next_owner = owner_type.clone();
        let target_anns = match &node.payload {
            NodePayload::TypeDeclaration {
                name, annotations, ..
            } => {
                let tname = arena.slice_trimmed(*name, src);
                if !tname.is_empty() {
                    next_owner = Some(tname.to_owned());
                }
                if !annotations.is_empty() && !tname.is_empty() {
                    let tid = type_ids
                        .get(tname)
                        .cloned()
                        .unwrap_or_else(|| ids::type_id(ctx.file_path, tname));
                    Some((tid, *annotations))
                } else {
                    None
                }
            }
            NodePayload::FunctionDeclaration {
                name, annotations, ..
            } if !annotations.is_empty() => {
                let fname = arena.slice_trimmed(*name, src);
                if fname.is_empty() {
                    None
                } else {
                    let (sl, _) = node.span.start_pos_1based();
                    let qualified = match owner_type.as_deref() {
                        Some(ot) => format!("{ot}.{fname}"),
                        None => fname.to_owned(),
                    };
                    let fid = fn_ids
                        .get(&(fname, sl))
                        .or_else(|| fn_ids.get(&(qualified.as_str(), sl)))
                        .cloned()
                        .unwrap_or_else(|| ids::function_id(ctx.file_path, &qualified));
                    Some((fid, *annotations))
                }
            }
            _ => None,
        };
        if let Some((target_id, annotations)) = target_anns {
            for &ann_id in arena.children_of(annotations) {
                let Some(ann) = arena.get(ann_id) else {
                    continue;
                };
                let NodePayload::Annotation { name, arguments } = &ann.payload else {
                    continue;
                };
                let raw_name = arena.slice_trimmed(*name, src);
                let short = raw_name.rsplit('.').next().unwrap_or(raw_name).trim();
                if matches!(short, "AllowAnonymous" | "AllowAnonymousAttribute") {
                    let (line, _) = ann.span.start_pos_1based();
                    pending.push((
                        target_id.clone(),
                        "AllowAnonymous".to_owned(),
                        "anonymous",
                        Some("AllowAnonymous".to_owned()),
                        line.max(1),
                    ));
                    continue;
                }
                if !matches!(short, "Authorize" | "AuthorizeAttribute") {
                    continue;
                }
                let (line, _) = ann.span.start_pos_1based();
                let line = line.max(1);
                let mut emitted_any = false;

                for &arg_id in arena.children_of(*arguments) {
                    let Some((arg_key, arg_val)) =
                        extract_csharp_named_or_pos_string(arena, arg_id, src)
                    else {
                        continue;
                    };
                    match arg_key.to_ascii_lowercase().as_str() {
                        "roles" => {
                            for role in arg_val.split(',').map(str::trim).filter(|r| !r.is_empty())
                            {
                                pending.push((
                                    target_id.clone(),
                                    role.to_owned(),
                                    "role",
                                    Some(role.to_owned()),
                                    line,
                                ));
                                emitted_any = true;
                            }
                        }
                        "policy" | "" => {
                            let p = arg_val.trim();
                            if !p.is_empty() {
                                pending.push((
                                    target_id.clone(),
                                    p.to_owned(),
                                    "policy",
                                    Some(p.to_owned()),
                                    line,
                                ));
                                emitted_any = true;
                            }
                        }
                        _ => {}
                    }
                }

                if !emitted_any {
                    pending.push((
                        target_id.clone(),
                        "Authorize".to_owned(),
                        "authenticated",
                        None,
                        line,
                    ));
                }
            }
        }
        let mut kids = Vec::new();
        arena.visit_direct_children(id, |c| kids.push(c));
        for c in kids.into_iter().rev() {
            stack.push((c, next_owner.clone()));
        }
    }

    for (target_id, policy_name, policy_kind, expr_opt, line) in pending {
        emit_csharp_policy(
            out,
            seen_nodes,
            ctx.file_path,
            file_id,
            &target_id,
            &policy_name,
            policy_kind,
            expr_opt.as_deref(),
            line,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_csharp_policy(
    out: &mut UastExtractOutput<'_>,
    seen_nodes: &mut FxHashSet<String>,
    file_path: &str,
    file_id: &str,
    protected_target_id: &str,
    policy_name: &str,
    policy_kind: &str,
    expression: Option<&str>,
    line: u32,
) {
    let pol_id = ids::symbol_id(file_path, NodeKind::Policy, policy_name);
    if seen_nodes.insert(pol_id.clone()) {
        let mut node = ExtractedNode::new(&pol_id, NodeKind::Policy, policy_name)
            .with_path(file_path)
            .with_file_path(file_path)
            .with_language("csharp")
            .with_line_range(line, line)
            .with_prop("policy_kind", json!(policy_kind));
        if let Some(expr) = expression {
            if policy_kind == "role" {
                node = node.with_prop("roles", json!(expr));
            } else {
                node = node.with_prop("expression", json!(expr));
            }
        }
        out.parsed.add_node(node);
        out.parsed
            .add_edge(ExtractedEdge::new(file_id, &pol_id, RelationshipKind::Contains));
    }
    out.parsed.add_edge(ExtractedEdge::new(
        protected_target_id,
        &pol_id,
        RelationshipKind::GuardedBy,
    ));
}

fn extract_csharp_named_or_pos_string(
    arena: &UastArena,
    arg_id: NodeId,
    src: &str,
) -> Option<(String, String)> {
    let node = arena.get(arg_id)?;
    let (explicit_name, expr_opt) = match &node.payload {
        NodePayload::Argument { name, expression } => {
            (arena.slice_trimmed(*name, src).trim(), *expression)
        }
        _ => ("", Some(arg_id)),
    };

    if !explicit_name.is_empty() {
        let val = expr_opt.and_then(|eid| extract_csharp_string_literal(arena, eid, src))?;
        return Some((explicit_name.to_owned(), val));
    }

    if let Some(eid) = expr_opt
        && let Some(en) = arena.get(eid)
    {
        if let NodePayload::AssignmentExpression {
            left: Some(l),
            right: Some(r),
            ..
        } = &en.payload
        {
            let lhs = arena
                .get(*l)
                .map(|n| n.span.slice().as_trimmed(src))
                .unwrap_or("");
            if let Some(val) = extract_csharp_string_literal(arena, *r, src) {
                return Some((lhs.to_owned(), val));
            }
        }
        if let Some(val) = extract_csharp_string_literal(arena, eid, src) {
            return Some((String::new(), val));
        }
    }

    // Fallback for `Policy = "AdminOnly"` / `Roles = "Admin,Manager"` lowered inside `SyntaxList`.
    let raw = node.span.slice().as_trimmed(src);
    if let Some((lhs, rhs)) = raw.split_once('=') {
        let val = unquote_csharp(rhs.trim());
        if !val.is_empty() {
            return Some((lhs.trim().to_owned(), val.to_owned()));
        }
    }
    None
}

/// Captures Minimal API `MapGroup("/prefix")` route prefix composition (including nested groups
/// and chained `app.MapGroup("/api/v1").MapGet("/orders", ...)`), plus chained
/// `.RequireAuthorization("Policy")` -> `Policy` + `ProtectedBy`.
fn apply_csharp_minimal_api_map_groups<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    project_key: &str,
    file_id: &str,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
) {
    let src = ctx.source;

    // 1. Collect `var g = <parent>.MapGroup("/prefix")` variable definitions.
    struct RawGroupBinding {
        parent_var: Option<String>,
        segments: Vec<String>,
        policies: Vec<String>,
    }
    let mut raw_groups: FxHashMap<String, RawGroupBinding> = FxHashMap::default();

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::VariableDeclaration {
            name,
            initializer: Some(init_id),
            ..
        } = &node.payload
        {
            let var_name = arena.slice_trimmed(*name, src);
            if !var_name.is_empty() {
                let (parent_var, segments, policies) =
                    extract_map_group_chain_from_expr(arena, *init_id, src);
                if !segments.is_empty() || !policies.is_empty() {
                    raw_groups.insert(
                        var_name.to_owned(),
                        RawGroupBinding {
                            parent_var,
                            segments,
                            policies,
                        },
                    );
                }
            }
        }
        true
    });

    // Resolve transitive group prefixes & inherited policies (`var api = app.MapGroup("/api"); var v1 = api.MapGroup("/v1");`).
    let mut resolved_groups: FxHashMap<String, (String, Vec<String>)> = FxHashMap::default();
    for var in raw_groups.keys() {
        let mut all_segs: Vec<String> = Vec::new();
        let mut all_pols: Vec<String> = Vec::new();
        let mut visited: FxHashSet<&str> = FxHashSet::default();
        let mut curr = Some(var.as_str());
        let mut chain_segs: Vec<&[String]> = Vec::new();
        while let Some(v) = curr {
            if !visited.insert(v) || visited.len() > 8 {
                break;
            }
            if let Some(binding) = raw_groups.get(v) {
                chain_segs.push(&binding.segments);
                all_pols.extend(binding.policies.iter().cloned());
                curr = binding.parent_var.as_deref();
            } else {
                break;
            }
        }
        for segs in chain_segs.into_iter().rev() {
            all_segs.extend(segs.iter().cloned());
        }
        if !all_segs.is_empty() {
            let mut prefix = String::new();
            for seg in &all_segs {
                prefix = normalize_http_route(&prefix, seg);
            }
            resolved_groups.insert(var.clone(), (prefix, all_pols));
        }
    }

    // 2. Collect chained `.RequireAuthorization("Policy")` attached to Minimal API endpoint calls
    //    OR chained on route-group helper methods (e.g. `orders.MapOrdersApiV1().RequireAuthorization()`).
    let mut call_auth_policies: FxHashMap<NodeId, Vec<(String, u32)>> = FxHashMap::default();
    let mut helper_auth_policies: Vec<(String, String, u32)> = Vec::new();
    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::CallExpression {
            callee,
            method,
            arguments,
            ..
        } = &node.payload
            && arena.slice_trimmed(*method, src) == "RequireAuthorization"
        {
            let (line, _) = node.span.start_pos_1based();
            let line = line.max(1);
            let mut pols = Vec::new();
            for &aid in arena.children_of(*arguments) {
                if let Some((_, val)) = extract_csharp_named_or_pos_string(arena, aid, src)
                    && !val.is_empty()
                {
                    pols.push((val, line));
                }
            }
            if pols.is_empty() {
                pols.push(("RequireAuthorization".to_owned(), line));
            }
            if let Some(target_call) = find_inner_map_endpoint_call(arena, *callee, src) {
                call_auth_policies
                    .entry(target_call)
                    .or_default()
                    .extend(pols);
            } else if let Some(helper_name) = find_inner_map_helper_name(arena, *callee, src) {
                for (pol_name, pline) in pols {
                    helper_auth_policies.push((helper_name.to_owned(), pol_name, pline));
                }
            }
        }
        true
    });

    for (helper_name, pol_name, pline) in helper_auth_policies {
        let pol_id = ids::symbol_id(ctx.file_path, NodeKind::Policy, &pol_name);
        if seen_nodes.insert(pol_id.clone()) {
            out.parsed.add_node(
                ExtractedNode::new(&pol_id, NodeKind::Policy, pol_name.as_str())
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("csharp")
                    .with_line_range(pline, pline)
                    .with_prop("policy_kind", json!("policy"))
                    .with_prop("expression", json!(pol_name)),
            );
            out.parsed
                .add_edge(ExtractedEdge::new(file_id, &pol_id, RelationshipKind::Contains));
        }
        out.parsed.add_unresolved(
            UnresolvedRef::new(&pol_id, &helper_name, RelationshipKind::EnforcedBy)
                .with_line(pline),
        );
    }

    // 3. Emit composed `Endpoint`s for grouped Minimal API calls and suppress duplicate unprefixed CallSites.
    let mut composed_sites: FxHashSet<(u32, String)> = FxHashSet::default();
    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let NodePayload::CallExpression {
            callee,
            receiver,
            method,
            arguments,
            ..
        } = &node.payload
        else {
            return true;
        };
        let method_name = arena.slice_trimmed(*method, src);
        let Some((http_method, protocol)) = map_minimal_api_verb(method_name) else {
            return true;
        };

        let (line, _) = node.span.start_pos_1based();
        let line = line.max(1);

        // Determine prefix from either direct chaining (`app.MapGroup("/api/v1").MapGet(...)`)
        // or a group variable (`g.MapGet(...)`).
        let mut group_prefix: Option<String> = None;
        let mut inherited_policies: Vec<String> = Vec::new();

        if let Some(callee_id) = *callee
            && let Some(cn) = arena.get(callee_id)
            && let NodePayload::MemberAccessExpression {
                object: Some(obj_id),
                ..
            } = &cn.payload
        {
            let (base_var, chain_segs, chain_pols) =
                extract_map_group_chain_from_expr(arena, *obj_id, src);
            inherited_policies.extend(chain_pols);
            let mut combined = String::new();
            if let Some(ref bv) = base_var
                && let Some((bp, bpols)) = resolved_groups.get(bv)
            {
                combined = bp.clone();
                inherited_policies.extend(bpols.iter().cloned());
            }
            for seg in &chain_segs {
                combined = normalize_http_route(&combined, seg);
            }
            if !combined.is_empty() {
                group_prefix = Some(combined);
            }
        }

        if group_prefix.is_none() {
            let recv_txt = arena.slice_trimmed(*receiver, src).trim();
            if let Some((gp, gpols)) = resolved_groups.get(recv_txt) {
                group_prefix = Some(gp.clone());
                inherited_policies.extend(gpols.iter().cloned());
            }
        }

        let Some(raw_route) = first_csharp_route_arg(arena, *arguments, src) else {
            return true;
        };

        let chained_pols = call_auth_policies.get(&id);
        let prefix = group_prefix.unwrap_or_default();
        if prefix.is_empty() && raw_route.is_empty() {
            return true;
        }
        let recv_txt = arena.slice_trimmed(*receiver, src).trim();
        let looks_like_app = !prefix.is_empty()
            || chained_pols.is_some()
            || matches!(
                recv_txt.to_ascii_lowercase().as_str(),
                "app" | "endpoints" | "builder" | "route" | "routes" | "group"
            )
            || out.imports.iter().any(|i| i.starts_with("Microsoft.AspNetCore"));
        if !looks_like_app {
            return true;
        }

        let full_route = normalize_http_route(&prefix, &raw_route);
        let ep_id = ids::endpoint_id(project_key, http_method, &full_route);
        if seen_nodes.insert(ep_id.clone()) {
            out.parsed.add_node(
                ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{http_method}:{full_route}"))
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("csharp")
                    .with_line_range(line, line)
                    .with_prop("http_method", json!(http_method))
                    .with_prop("protocol", json!(protocol))
                    .with_prop("route", json!(full_route))
                    .with_prop("framework", json!("aspnet_minimal_api")),
            );
        }
        out.parsed
            .add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));

        // Capture handler method reference (2nd arg when identifier or `Type.Method`).
        if let Some(&handler_arg_id) = arena.children_of(*arguments).get(1)
            && let Some((qual, hname)) = extract_csharp_handler_ref(arena, handler_arg_id, src)
        {
            let mut uref =
                UnresolvedRef::new(&ep_id, &hname, RelationshipKind::Triggers).with_line(line);
            if let Some(q) = qual {
                uref = uref.with_qualifier(q);
            }
            out.parsed.add_unresolved(uref);
        }

        // Attach group-level and endpoint-level `.RequireAuthorization(...)` policies.
        for pol_name in &inherited_policies {
            emit_csharp_policy(
                out,
                seen_nodes,
                ctx.file_path,
                file_id,
                &ep_id,
                pol_name,
                "policy",
                Some(pol_name),
                line,
            );
        }
        if let Some(pols) = chained_pols {
            for (pol_name, pline) in pols {
                emit_csharp_policy(
                    out,
                    seen_nodes,
                    ctx.file_path,
                    file_id,
                    &ep_id,
                    pol_name,
                    "policy",
                    Some(pol_name),
                    *pline,
                );
            }
        }

        composed_sites.insert((line, method_name.to_owned()));
        true
    });

    if !composed_sites.is_empty() {
        out.semantics
            .calls
            .retain(|c| !composed_sites.contains(&(c.line, c.method.to_owned())));
    }
}

fn map_minimal_api_verb(method: &str) -> Option<(&'static str, &'static str)> {
    match method {
        "MapGet" => Some(("GET", "REST")),
        "MapPost" => Some(("POST", "REST")),
        "MapPut" => Some(("PUT", "REST")),
        "MapDelete" => Some(("DELETE", "REST")),
        "MapPatch" => Some(("PATCH", "REST")),
        "MapMethods" => Some(("ANY", "REST")),
        "MapHub" => Some(("WS", "WS")),
        _ => None,
    }
}

fn extract_map_group_chain_from_expr(
    arena: &UastArena,
    mut expr_id: NodeId,
    src: &str,
) -> (Option<String>, Vec<String>, Vec<String>) {
    let mut rev_segments: Vec<String> = Vec::new();
    let mut policies: Vec<String> = Vec::new();
    let mut base_var: Option<String> = None;

    for _ in 0..16 {
        let Some(node) = arena.get(expr_id) else {
            break;
        };
        match &node.payload {
            NodePayload::CallExpression {
                callee,
                receiver,
                method,
                arguments,
                ..
            } => {
                let m = arena.slice_trimmed(*method, src);
                if m == "MapGroup"
                    && let Some(seg) = first_csharp_string_arg(arena, *arguments, src)
                {
                    rev_segments.push(seg);
                } else if m == "RequireAuthorization" {
                    let mut added = false;
                    for &aid in arena.children_of(*arguments) {
                        if let Some((_, val)) = extract_csharp_named_or_pos_string(arena, aid, src)
                            && !val.is_empty()
                        {
                            policies.push(val);
                            added = true;
                        }
                    }
                    if !added {
                        policies.push("RequireAuthorization".to_owned());
                    }
                }
                if let Some(cid) = *callee
                    && let Some(cn) = arena.get(cid)
                    && let NodePayload::MemberAccessExpression {
                        object: Some(obj_id),
                        ..
                    } = &cn.payload
                {
                    expr_id = *obj_id;
                    continue;
                }
                let r = arena.slice_trimmed(*receiver, src).trim();
                if !r.is_empty() && !r.contains(['(', '.']) {
                    base_var = Some(r.to_owned());
                }
                break;
            }
            NodePayload::IdentifierExpression { name, .. } => {
                let v = arena.slice_trimmed(*name, src).trim();
                if !v.is_empty() {
                    base_var = Some(v.to_owned());
                }
                break;
            }
            NodePayload::ParenthesizedExpression {
                expression: Some(inner),
            } => {
                expr_id = *inner;
            }
            NodePayload::SyntaxList { items, .. } => {
                if let Some(&first) = arena.children_of(*items).first() {
                    expr_id = first;
                } else {
                    break;
                }
            }
            _ => {
                let raw = node.span.slice().as_trimmed(src);
                if !raw.is_empty() && raw.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    base_var = Some(raw.to_owned());
                }
                break;
            }
        }
    }

    rev_segments.reverse();
    (base_var, rev_segments, policies)
}

fn find_inner_map_endpoint_call(
    arena: &UastArena,
    callee: Option<NodeId>,
    src: &str,
) -> Option<NodeId> {
    let mut cur_callee = callee?;
    for _ in 0..8 {
        let cn = arena.get(cur_callee)?;
        let NodePayload::MemberAccessExpression {
            object: Some(obj_id),
            ..
        } = &cn.payload
        else {
            return None;
        };
        let on = arena.get(*obj_id)?;
        if let NodePayload::CallExpression {
            callee: inner_callee,
            method,
            ..
        } = &on.payload
        {
            let m = arena.slice_trimmed(*method, src);
            if map_minimal_api_verb(m).is_some() {
                return Some(*obj_id);
            }
            cur_callee = (*inner_callee)?;
        } else {
            return None;
        }
    }
    None
}

fn find_inner_map_helper_name<'a>(
    arena: &'a UastArena,
    callee: Option<NodeId>,
    src: &'a str,
) -> Option<&'a str> {
    let mut cur_callee = callee?;
    for _ in 0..8 {
        let cn = arena.get(cur_callee)?;
        let NodePayload::MemberAccessExpression {
            object: Some(obj_id),
            ..
        } = &cn.payload
        else {
            return None;
        };
        let on = arena.get(*obj_id)?;
        if let NodePayload::CallExpression {
            callee: inner_callee,
            method,
            ..
        } = &on.payload
        {
            let m = arena.slice_trimmed(*method, src);
            if m.starts_with("Map")
                && m != "MapGroup"
                && map_minimal_api_verb(m).is_none()
            {
                return Some(m);
            }
            cur_callee = (*inner_callee)?;
        } else {
            return None;
        }
    }
    None
}

fn extract_csharp_handler_ref(
    arena: &UastArena,
    arg_id: NodeId,
    src: &str,
) -> Option<(Option<String>, String)> {
    let an = arena.get(arg_id)?;
    let eid = match &an.payload {
        NodePayload::Argument {
            expression: Some(e),
            ..
        } => *e,
        _ => arg_id,
    };
    let en = arena.get(eid)?;
    match &en.payload {
        NodePayload::IdentifierExpression { name, .. } => {
            let n = arena.slice_trimmed(*name, src).trim();
            if !n.is_empty() {
                Some((None, n.to_owned()))
            } else {
                None
            }
        }
        NodePayload::MemberAccessExpression { .. } => {
            let raw = en.span.slice().as_trimmed(src);
            if let Some((q, m)) = raw.rsplit_once('.')
                && !m.is_empty()
                && m.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                return Some((Some(q.trim().to_owned()), m.to_owned()));
            }
            None
        }
        _ => None,
    }
}

/// Captures EF Core Fluent API `ToTable("...")` (and optional schema) inside `OnModelCreating`
/// and `IEntityTypeConfiguration<T>` -> `Table` node + `PersistedIn` edge.
fn apply_csharp_ef_core_to_table<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    file_id: &str,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
) {
    let src = ctx.source;

    // Index same-file Type nodes by name so `PersistedIn` connects directly to the entity Type
    // when declared in the same file.
    let mut same_file_types: FxHashMap<String, String> = FxHashMap::default();
    for n in &out.parsed.nodes {
        if n.kind == NodeKind::Type {
            same_file_types.insert(n.name.clone(), n.id.clone());
        }
    }
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id)
            && let NodePayload::TypeDeclaration { name, .. } = &n.payload
        {
            let tname = arena.slice_trimmed(*name, src);
            if !tname.is_empty() {
                same_file_types
                    .entry(tname.to_owned())
                    .or_insert_with(|| ids::type_id(ctx.file_path, tname));
            }
        }
        true
    });

    let mut entity_vars: FxHashMap<String, String> = FxHashMap::default();
    walk_ef_core_to_table(
        arena,
        root,
        src,
        ctx.file_path,
        file_id,
        None,
        None,
        None,
        &same_file_types,
        &mut entity_vars,
        out,
        seen_nodes,
    );
}

#[allow(clippy::too_many_arguments)]
fn walk_ef_core_to_table(
    arena: &UastArena,
    node_id: NodeId,
    src: &str,
    file_path: &str,
    file_id: &str,
    owner_type_id: Option<&str>,
    config_entity: Option<&str>,
    lambda_entity: Option<&str>,
    same_file_types: &FxHashMap<String, String>,
    entity_vars: &mut FxHashMap<String, String>,
    out: &mut UastExtractOutput<'_>,
    seen_nodes: &mut FxHashSet<String>,
) {
    let Some(node) = arena.get(node_id) else {
        return;
    };

    let mut next_owner_id: Option<String> = None;
    let mut next_config_entity: Option<String> = None;
    let mut next_lambda_entity: Option<String> = None;

    match &node.payload {
        NodePayload::TypeDeclaration {
            name, base_types, ..
        } => {
            let tname = arena.slice_trimmed(*name, src);
            if !tname.is_empty() {
                next_owner_id = Some(
                    same_file_types
                        .get(tname)
                        .cloned()
                        .unwrap_or_else(|| ids::type_id(file_path, tname)),
                );
            }
            for &bid in arena.children_of(*base_types) {
                if let Some(bn) = arena.get(bid)
                    && let NodePayload::BaseTypeClause { type_ref, .. } = &bn.payload
                    && let Some(trn) = arena.get(*type_ref)
                {
                    let base_txt = trn.span.slice().as_trimmed(src);
                    if let Some(ent) = extract_generic_arg_for(base_txt, "IEntityTypeConfiguration")
                    {
                        next_config_entity = Some(ent);
                        break;
                    }
                }
            }
        }
        NodePayload::FunctionDeclaration { parameters, .. } => {
            if config_entity.is_none() {
                for &pid in arena.children_of(*parameters) {
                    if let Some(pn) = arena.get(pid)
                        && let NodePayload::ParameterDeclaration {
                            type_ref: Some(tr_id),
                            ..
                        } = &pn.payload
                        && let Some(trn) = arena.get(*tr_id)
                    {
                        let ptype = trn.span.slice().as_trimmed(src);
                        if let Some(ent) = extract_generic_arg_for(ptype, "EntityTypeBuilder") {
                            next_config_entity = Some(ent);
                            break;
                        }
                    }
                }
            }
        }
        NodePayload::VariableDeclaration {
            name,
            initializer: Some(init_id),
            ..
        } => {
            let vname = arena.slice_trimmed(*name, src);
            if !vname.is_empty()
                && let Some(ent) = extract_ef_entity_type_from_expr(arena, *init_id, src)
            {
                entity_vars.insert(vname.to_owned(), ent);
            }
        }
        NodePayload::CallExpression {
            callee,
            receiver,
            method,
            arguments,
            ..
        } => {
            let m = arena.slice_trimmed(*method, src);
            if m == "HasDefaultSchema"
                && let Some(schema) = first_csharp_string_arg(arena, *arguments, src)
                && is_valid_ef_schema_name(&schema)
            {
                let (line, _) = node.span.start_pos_1based();
                let line = line.max(1);
                let schema_id = format!("ws:schema:{}", schema.to_ascii_lowercase());
                if seen_nodes.insert(schema_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&schema_id, NodeKind::DbSchema, &schema)
                            .with_path(file_path)
                            .with_file_path(file_path)
                            .with_language("csharp")
                            .with_line_range(line, line)
                            .with_prop("schema_name", json!(schema)),
                    );
                }
                let owner = owner_type_id.unwrap_or(file_id);
                out.parsed.add_edge(ExtractedEdge::new(
                    owner,
                    &schema_id,
                    RelationshipKind::UsesDb,
                ));
                out.parsed.add_edge(ExtractedEdge::new(
                    &schema_id,
                    file_id,
                    RelationshipKind::DeclaredIn,
                ));
            } else if m == "Entity"
                && let Some(ent) = extract_ef_entity_type_from_call(arena, node_id, src)
            {
                next_lambda_entity = Some(ent);
            } else if m == "ToTable" {
                let (table_opt, schema_opt) = extract_to_table_args(arena, *arguments, src);
                if let Some(table_name) = table_opt {
                    let entity_type = callee
                        .and_then(|cid| {
                            if let NodePayload::MemberAccessExpression {
                                object: Some(obj_id),
                                ..
                            } = &arena.get(cid)?.payload
                            {
                                extract_ef_entity_type_from_expr(arena, *obj_id, src)
                            } else {
                                None
                            }
                        })
                        .or_else(|| {
                            let recv = arena.slice_trimmed(*receiver, src).trim();
                            entity_vars.get(recv).cloned()
                        })
                        .or_else(|| lambda_entity.map(str::to_owned))
                        .or_else(|| config_entity.map(str::to_owned));

                    let (line, _) = node.span.start_pos_1based();
                    let line = line.max(1);
                    let tid = ids::table_id_with_schema(schema_opt.as_deref(), &table_name);
                    if seen_nodes.insert(tid.clone()) {
                        let mut tbl_node = ExtractedNode::new(&tid, NodeKind::Table, &table_name)
                            .with_path(file_path)
                            .with_file_path(file_path)
                            .with_language("csharp")
                            .with_line_range(line, line)
                            .with_prop("orm", json!("ef-core"));
                        if let Some(ref sch) = schema_opt {
                            tbl_node = tbl_node.with_prop("schema", json!(sch));
                        }
                        if let Some(ref ent) = entity_type {
                            tbl_node = tbl_node.with_prop("entity_type", json!(ent));
                        }
                        out.parsed.add_node(tbl_node);
                    }

                    let persisted_from = entity_type
                        .as_deref()
                        .and_then(|ent| same_file_types.get(ent).map(String::as_str))
                        .or(owner_type_id)
                        .unwrap_or(file_id);
                    out.parsed.add_edge(ExtractedEdge::new(
                        persisted_from,
                        &tid,
                        RelationshipKind::PersistedIn,
                    ));

                    if let Some(ref ent) = entity_type {
                        let from_ctx = owner_type_id.unwrap_or(file_id);
                        out.parsed.add_unresolved(
                            UnresolvedRef::new(from_ctx, ent, RelationshipKind::UsesType)
                                .with_line(line),
                        );
                    }
                }
            }
        }
        _ => {}
    }

    let eff_owner = next_owner_id.as_deref().or(owner_type_id);
    let eff_config = next_config_entity.as_deref().or(config_entity);
    let eff_lambda = next_lambda_entity.as_deref().or(lambda_entity);

    let mut kids = Vec::new();
    arena.visit_direct_children(node_id, |c| kids.push(c));
    for c in kids {
        walk_ef_core_to_table(
            arena,
            c,
            src,
            file_path,
            file_id,
            eff_owner,
            eff_config,
            eff_lambda,
            same_file_types,
            entity_vars,
            out,
            seen_nodes,
        );
    }
}

fn extract_ef_entity_type_from_expr(
    arena: &UastArena,
    mut expr_id: NodeId,
    src: &str,
) -> Option<String> {
    for _ in 0..10 {
        let node = arena.get(expr_id)?;
        match &node.payload {
            NodePayload::CallExpression { callee, method, .. } => {
                if arena.slice_trimmed(*method, src) == "Entity"
                    && let Some(ent) = extract_ef_entity_type_from_call(arena, expr_id, src)
                {
                    return Some(ent);
                }
                if let Some(cid) = *callee
                    && let Some(cn) = arena.get(cid)
                    && let NodePayload::MemberAccessExpression {
                        object: Some(obj_id),
                        ..
                    } = &cn.payload
                {
                    expr_id = *obj_id;
                    continue;
                }
                return None;
            }
            NodePayload::ParenthesizedExpression {
                expression: Some(inner),
            } => {
                expr_id = *inner;
            }
            NodePayload::SyntaxList { items, .. } => {
                if let Some(&first) = arena.children_of(*items).first() {
                    expr_id = first;
                } else {
                    return None;
                }
            }
            _ => return None,
        }
    }
    None
}

fn extract_ef_entity_type_from_call(
    arena: &UastArena,
    call_id: NodeId,
    src: &str,
) -> Option<String> {
    let call_node = arena.get(call_id)?;
    let raw = call_node.span.slice().as_trimmed(src);
    if let Some(ent) = extract_generic_arg_for(raw, "Entity") {
        return Some(ent);
    }
    // Also support non-generic `modelBuilder.Entity(typeof(Order))`
    if let Some(idx) = raw.find("typeof(") {
        let after = &raw[idx + 7..];
        if let Some(end) = after.find(')') {
            let t = after[..end].trim();
            let simple = t.rsplit('.').next().unwrap_or(t).trim();
            if !simple.is_empty() {
                return Some(simple.to_owned());
            }
        }
    }
    None
}

fn extract_generic_arg_for(raw: &str, wrapper: &str) -> Option<String> {
    let idx = raw.find(wrapper)?;
    let after = &raw[idx + wrapper.len()..];
    let after_trimmed = after.trim_start();
    if !after_trimmed.starts_with('<') {
        return None;
    }
    let inner = &after_trimmed[1..];
    let mut depth = 1usize;
    let mut end_idx = None;
    for (i, ch) in inner.char_indices() {
        match ch {
            '<' => depth += 1,
            '>' => {
                depth -= 1;
                if depth == 0 {
                    end_idx = Some(i);
                    break;
                }
            }
            ',' if depth == 1 => {
                end_idx = Some(i);
                break;
            }
            _ => {}
        }
    }
    let arg = inner[..end_idx?].trim();
    let simple = arg.rsplit('.').next().unwrap_or(arg).trim();
    if !simple.is_empty() && simple.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        Some(simple.to_owned())
    } else {
        None
    }
}

fn extract_to_table_args(
    arena: &UastArena,
    args: NodeRange,
    src: &str,
) -> (Option<String>, Option<String>) {
    let mut table_name: Option<String> = None;
    let mut schema: Option<String> = None;

    for (idx, &aid) in arena.children_of(args).iter().enumerate() {
        let Some(an) = arena.get(aid) else {
            continue;
        };
        let (kname, expr_opt) = match &an.payload {
            NodePayload::Argument { name, expression } => {
                (arena.slice_trimmed(*name, src).trim(), *expression)
            }
            _ => ("", Some(aid)),
        };

        if kname.eq_ignore_ascii_case("schema") {
            if let Some(eid) = expr_opt
                && let Some(s) = extract_csharp_string_literal(arena, eid, src)
                && !s.is_empty()
            {
                schema = Some(s);
            }
            continue;
        }

        if idx == 0 && (kname.is_empty() || kname.eq_ignore_ascii_case("name")) {
            if let Some(eid) = expr_opt {
                if let Some(s) = extract_csharp_string_literal(arena, eid, src)
                    && !s.is_empty()
                {
                    table_name = Some(s);
                } else if let Some(en) = arena.get(eid) {
                    let raw = en.span.slice().as_trimmed(src);
                    if let Some(inner) = raw
                        .strip_prefix("nameof(")
                        .and_then(|r| r.strip_suffix(')'))
                    {
                        let leaf = inner.rsplit('.').next().unwrap_or(inner).trim();
                        if !leaf.is_empty() {
                            table_name = Some(leaf.to_owned());
                        }
                    }
                }
            }
        } else if idx == 1
            && kname.is_empty()
            && let Some(eid) = expr_opt
            && let Some(s) = extract_csharp_string_literal(arena, eid, src)
            && !s.is_empty()
        {
            schema = Some(s);
        }
    }

    (table_name, schema)
}

fn first_csharp_route_arg(arena: &UastArena, args: NodeRange, src: &str) -> Option<String> {
    if let Some(s) = first_csharp_string_arg(arena, args, src) {
        return Some(s);
    }
    let &first_aid = arena.children_of(args).first()?;
    let an = arena.get(first_aid)?;
    let eid = match &an.payload {
        NodePayload::Argument {
            expression: Some(e),
            ..
        } => *e,
        _ => first_aid,
    };
    let raw = arena.get(eid)?.span.slice().as_trimmed(src);
    if matches!(raw, "\"\"" | "@\"\"" | "$\"\"" | "string.Empty" | "String.Empty") {
        Some(String::new())
    } else {
        None
    }
}

fn first_csharp_string_arg(arena: &UastArena, args: NodeRange, src: &str) -> Option<String> {
    for &aid in arena.children_of(args) {
        let Some(an) = arena.get(aid) else {
            continue;
        };
        let eid = match &an.payload {
            NodePayload::Argument {
                expression: Some(e),
                ..
            } => *e,
            _ => aid,
        };
        if let Some(s) = extract_csharp_string_literal(arena, eid, src) {
            return Some(s);
        }
    }
    None
}

fn extract_csharp_string_literal(arena: &UastArena, id: NodeId, src: &str) -> Option<String> {
    let node = arena.get(id)?;
    match &node.payload {
        NodePayload::LiteralExpression { value, .. } => {
            let raw = arena.slice_trimmed(*value, src);
            let cleaned = unquote_csharp(raw);
            if !cleaned.is_empty() {
                return Some(cleaned.to_owned());
            }
        }
        NodePayload::SyntaxList { items, .. } => {
            for &cid in arena.children_of(*items) {
                if let Some(s) = extract_csharp_string_literal(arena, cid, src) {
                    return Some(s);
                }
            }
        }
        _ => {}
    }
    None
}

fn unquote_csharp(raw: &str) -> &str {
    let s = raw.trim();
    let s = s
        .strip_prefix("@\"")
        .or_else(|| s.strip_prefix("$\""))
        .or_else(|| s.strip_prefix("$@\""))
        .or_else(|| s.strip_prefix("@$\""))
        .map(|r| r.strip_suffix('"').unwrap_or(r))
        .unwrap_or_else(|| s.trim_matches('"'));
    s.trim()
}

fn apply_csharp_interpolated_routes<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    project_key: &str,
    file_id: &str,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
) {
    use crate::uast_extractor::arg_collector::UastValueEnv;

    let src = ctx.source;
    let file_env = UastValueEnv::build(arena, root, src);

    let mut candidate_calls: FxHashMap<(u32, String), String> = FxHashMap::default();
    for c in &out.semantics.calls {
        if map_minimal_api_verb(c.method).is_none() {
            continue;
        }
        let recv_low = c.receiver.to_ascii_lowercase();
        if !matches!(
            recv_low.as_str(),
            r if r.contains("app")
                || r.contains("builder")
                || r.contains("route")
                || r.contains("group")
                || r.contains("endpoints")
        ) {
            continue;
        }
        let _already_valid = c
            .args
            .first()
            .and_then(|a| a.string_value.as_deref())
            .is_some_and(|s| {
                (s.starts_with('/') || s.starts_with('*'))
                    && !s.contains("{{")
                    && !s.contains("}}")
            });
        candidate_calls.insert((c.line, c.method.to_owned()), c.enclosing_id.clone());
    }
    if candidate_calls.is_empty() {
        return;
    }

    let mut resolved_sites: FxHashSet<(u32, String)> = FxHashSet::default();
    walk_csharp_interpolated_routes(
        arena,
        root,
        src,
        ctx.file_path,
        project_key,
        file_id,
        &file_env,
        &candidate_calls,
        out,
        seen_nodes,
        &mut resolved_sites,
    );

    if !resolved_sites.is_empty() {
        out.semantics
            .calls
            .retain(|c| !resolved_sites.contains(&(c.line, c.method.to_owned())));
    }
}

#[allow(clippy::too_many_arguments)]
fn walk_csharp_interpolated_routes(
    arena: &UastArena,
    node_id: NodeId,
    src: &str,
    file_path: &str,
    project_key: &str,
    file_id: &str,
    env: &crate::uast_extractor::arg_collector::UastValueEnv,
    candidate_calls: &FxHashMap<(u32, String), String>,
    out: &mut UastExtractOutput<'_>,
    seen_nodes: &mut FxHashSet<String>,
    resolved_sites: &mut FxHashSet<(u32, String)>,
) {
    let Some(node) = arena.get(node_id) else {
        return;
    };
    let scoped_env;
    let active_env = match &node.payload {
        NodePayload::FunctionDeclaration { body: Some(b), .. }
        | NodePayload::LambdaExpression { body: Some(b), .. } => {
            scoped_env = env.with_function_body(arena, *b, src);
            &scoped_env
        }
        _ => env,
    };

    if let NodePayload::CallExpression {
        method, arguments, ..
    } = &node.payload
    {
        let meth = arena.slice_trimmed(*method, src);
        let (line, _) = node.span.start_pos_1based();
        let line = line.max(1);
        if let Some((http_method, protocol)) = map_minimal_api_verb(meth)
            && let Some(enclosing_id) = candidate_calls.get(&(line, meth.to_owned()))
            && let Some(&arg0) = arena.children_of(*arguments).first()
        {
            let expr_id = match arena.get(arg0).map(|n| &n.payload) {
                Some(NodePayload::Argument {
                    expression: Some(e),
                    ..
                }) => *e,
                _ => arg0,
            };
            if let Some(raw_route) = active_env.resolve_string(arena, expr_id, src) {
                let unescaped = raw_route.replace("{{", "{").replace("}}", "}");
                if (unescaped.starts_with('/') || unescaped.starts_with('*'))
                    && !unescaped.contains("http://")
                    && !unescaped.contains("https://")
                {
                    let norm = normalize_http_route("", &unescaped);
                    let ep_id = ids::endpoint_id(project_key, http_method, &norm);
                    if seen_nodes.insert(ep_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(
                                &ep_id,
                                NodeKind::Endpoint,
                                format!("{http_method}:{norm}"),
                            )
                            .with_path(file_path)
                            .with_file_path(file_path)
                            .with_language("csharp")
                            .with_line_range(line, line)
                            .with_prop("http_method", json!(http_method))
                            .with_prop("protocol", json!(protocol))
                            .with_prop("route", json!(norm))
                            .with_prop("framework", json!("aspnet_minimal_api")),
                        );
                    }
                    let owner = if enclosing_id.is_empty() {
                        file_id
                    } else {
                        enclosing_id.as_str()
                    };
                    out.parsed.add_edge(ExtractedEdge::new(
                        owner,
                        &ep_id,
                        RelationshipKind::Exposes,
                    ));
                    if let Some(&handler_arg_id) = arena.children_of(*arguments).get(1)
                        && let Some((qual, hname)) =
                            extract_csharp_handler_ref(arena, handler_arg_id, src)
                    {
                        let mut uref = UnresolvedRef::new(
                            &ep_id,
                            &hname,
                            RelationshipKind::Triggers,
                        )
                        .with_line(line);
                        if let Some(q) = qual {
                            uref = uref.with_qualifier(q);
                        }
                        out.parsed.add_unresolved(uref);
                    }
                    resolved_sites.insert((line, meth.to_owned()));
                }
            }
        }
    }

    let mut kids = Vec::new();
    arena.visit_direct_children(node_id, |c| kids.push(c));
    for c in kids {
        walk_csharp_interpolated_routes(
            arena,
            c,
            src,
            file_path,
            project_key,
            file_id,
            active_env,
            candidate_calls,
            out,
            seen_nodes,
            resolved_sites,
        );
    }
}

struct FnScopeTypes {
    start_line: u32,
    end_line: u32,
    params: FxHashMap<String, String>,
    locals: FxHashMap<String, String>,
}

fn apply_csharp_ef_core_dbcontext_calls<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
) {
    if out.semantics.calls.is_empty() {
        return;
    }
    let src = ctx.source;
    let ef_core_active = out
        .imports
        .iter()
        .chain(ctx.project_packages.iter())
        .any(|p| {
            p.eq_ignore_ascii_case("Microsoft.EntityFrameworkCore")
                || p.starts_with("Microsoft.EntityFrameworkCore.")
                || p.eq_ignore_ascii_case("System.Data.Entity")
                || p.eq_ignore_ascii_case("EntityFramework")
        });

    let mut member_types: FxHashMap<&str, &str> = FxHashMap::default();
    let mut same_file_dbsets: FxHashMap<String, String> = FxHashMap::default();
    for m in &out.semantics.member_types {
        if !m.member_name.is_empty() && !m.type_raw.is_empty() {
            member_types.insert(m.member_name, m.type_raw);
            if let Some(ent) = extract_ef_collection_entity_type(m.type_raw, &["DbSet", "IDbSet"])
                && !ent.is_empty()
            {
                same_file_dbsets
                    .entry(ent)
                    .or_insert_with(|| m.member_name.to_owned());
            }
        }
    }

    let mut fn_scopes: Vec<FnScopeTypes> = Vec::new();
    let mut call_generic_entities: FxHashMap<(u32, String), String> = FxHashMap::default();
    collect_ef_fn_scopes_and_generics(arena, root, src, &mut fn_scopes, &mut call_generic_entities);

    for call in &out.semantics.calls {
        let recv_trimmed = call
            .receiver
            .trim()
            .strip_prefix("this.")
            .unwrap_or(call.receiver.trim())
            .trim();
        if recv_trimmed.is_empty() || recv_trimmed.contains('.') {
            continue;
        }
        let is_write = matches!(
            call.method,
            "Add"
                | "AddAsync"
                | "AddRange"
                | "AddRangeAsync"
                | "Update"
                | "UpdateRange"
                | "Remove"
                | "RemoveRange"
        );
        let is_read = !is_write && matches!(call.method, "Find" | "FindAsync");
        if !is_write && !is_read {
            continue;
        }

        let scope = fn_scopes
            .iter()
            .filter(|s| call.line >= s.start_line && call.line <= s.end_line)
            .min_by_key(|s| s.end_line.saturating_sub(s.start_line));

        let recv_type: Option<&str> = scope
            .and_then(|s| s.locals.get(recv_trimmed).or_else(|| s.params.get(recv_trimmed)))
            .map(String::as_str)
            .or_else(|| member_types.get(recv_trimmed).copied());

        let is_db_ctx_recv = match recv_type {
            Some(ty) => {
                let before_gen = ty.split('<').next().unwrap_or(ty).trim();
                let short = before_gen.rsplit(['.', ':']).next().unwrap_or(before_gen).trim();
                short.ends_with("DbContext")
                    || short.ends_with("DataContext")
                    || short == "IdentityDbContext"
                    || (ef_core_active
                        && short.ends_with("Context")
                        && !matches!(
                            short,
                            "HttpContext"
                                | "ConsumeContext"
                                | "ControllerContext"
                                | "ActionContext"
                                | "ValidationContext"
                                | "TestContext"
                                | "AuthorizationHandlerContext"
                        ))
            }
            None => ef_core_active && is_ef_context_var_name(recv_trimmed),
        };
        if !is_db_ctx_recv {
            continue;
        }

        let entity_type = call_generic_entities
            .get(&(call.line, call.method.to_owned()))
            .cloned()
            .or_else(|| {
                let raw_arg0 = call.args.first()?.raw.trim();
                resolve_ef_arg_entity_type(raw_arg0, scope, &member_types)
            });
        let Some(entity_type) = entity_type else {
            continue;
        };

        if ef_core_active {
            let db_id = ids::database_id("EF Core", "EF Core");
            if seen_nodes.insert(db_id.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&db_id, NodeKind::Database, "EF Core")
                        .with_prop("engine", json!("EF Core"))
                        .with_prop("extension", json!("ef-core")),
                );
            }
            out.parsed.add_edge(ExtractedEdge::new(
                &call.enclosing_id,
                &db_id,
                RelationshipKind::UsesDb,
            ));
        }

        let q_name = format!("EF Core: {recv_trimmed}.{}:{}", call.method, call.line);
        let q_id = ids::query_id(ctx.file_path, &q_name);
        let op = if is_write { "WRITE" } else { "READ" };
        if seen_nodes.insert(q_id.clone()) {
            out.parsed.add_node(
                ExtractedNode::new(&q_id, NodeKind::Query, &q_name)
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_prop("engine", json!("EF Core"))
                    .with_prop("operation", json!(op))
                    .with_prop("method", json!(call.method))
                    .with_prop("start_line", json!(call.line)),
            );
        }
        out.parsed.add_edge(ExtractedEdge::new(
            &call.enclosing_id,
            &q_id,
            RelationshipKind::QueriesDb,
        ));
        out.parsed.add_unresolved(
            UnresolvedRef::new(&q_id, &entity_type, RelationshipKind::UsesType)
                .with_line(call.line),
        );

        if let Some(tbl_name) = same_file_dbsets.get(&entity_type) {
            let tbl_id = ids::table_id(tbl_name);
            if seen_nodes.insert(tbl_id.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&tbl_id, NodeKind::Table, tbl_name)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path),
                );
            }
            let rel = if is_write {
                RelationshipKind::WritesTo
            } else {
                RelationshipKind::ReadsFrom
            };
            out.parsed
                .add_edge(ExtractedEdge::new(&call.enclosing_id, &tbl_id, rel));
            out.parsed
                .add_edge(ExtractedEdge::new(&q_id, &tbl_id, rel));
        }
    }
}

fn collect_ef_fn_scopes_and_generics(
    arena: &UastArena,
    node_id: NodeId,
    src: &str,
    scopes: &mut Vec<FnScopeTypes>,
    generics: &mut FxHashMap<(u32, String), String>,
) {
    let Some(node) = arena.get(node_id) else {
        return;
    };
    match &node.payload {
        NodePayload::FunctionDeclaration {
            parameters, body, ..
        } => {
            let (sl, el) = node.span.line_range_1based();
            let mut params = FxHashMap::default();
            for &pid in arena.children_of(*parameters) {
                if let Some(pn) = arena.get(pid)
                    && let NodePayload::ParameterDeclaration {
                        name,
                        type_ref: Some(tr_id),
                        ..
                    } = &pn.payload
                    && let Some(trn) = arena.get(*tr_id)
                {
                    let pname = arena.slice_trimmed(*name, src);
                    let ptype = trn.span.slice().as_trimmed(src);
                    if !pname.is_empty() && !ptype.is_empty() {
                        params.insert(pname.to_owned(), ptype.to_owned());
                    }
                }
            }
            let mut locals = FxHashMap::default();
            if let Some(b) = *body {
                collect_ef_local_vars(arena, b, src, &mut locals);
            }
            scopes.push(FnScopeTypes {
                start_line: sl,
                end_line: el,
                params,
                locals,
            });
        }
        NodePayload::CallExpression { callee, method, .. } => {
            let meth = arena.slice_trimmed(*method, src);
            if !meth.is_empty()
                && let Some(cid) = *callee
                && let Some(cn) = arena.get(cid)
            {
                let raw_callee = cn.span.slice().as_trimmed(src);
                if let Some(ent) = extract_generic_arg_for(raw_callee, meth)
                    && is_valid_ef_entity_name(&ent)
                {
                    let (line, _) = node.span.start_pos_1based();
                    generics.insert((line.max(1), meth.to_owned()), ent);
                }
            }
        }
        _ => {}
    }

    let mut kids = Vec::new();
    arena.visit_direct_children(node_id, |c| kids.push(c));
    for c in kids {
        collect_ef_fn_scopes_and_generics(arena, c, src, scopes, generics);
    }
}

fn collect_ef_local_vars(
    arena: &UastArena,
    node_id: NodeId,
    src: &str,
    locals: &mut FxHashMap<String, String>,
) {
    let Some(node) = arena.get(node_id) else {
        return;
    };
    match &node.payload {
        NodePayload::TypeDeclaration { .. } | NodePayload::FunctionDeclaration { .. } => return,
        NodePayload::VariableDeclaration {
            name,
            type_ref,
            initializer,
            ..
        } => {
            let vname = arena.slice_trimmed(*name, src);
            if !vname.is_empty() {
                let declared = type_ref
                    .and_then(|tr| arena.get(tr))
                    .map(|trn| trn.span.slice().as_trimmed(src))
                    .filter(|t| !t.is_empty() && *t != "var");
                if let Some(ty) = declared {
                    locals.insert(vname.to_owned(), ty.to_owned());
                } else if let Some(init_id) = initializer
                    && let Some(init_n) = arena.get(*init_id)
                    && let NodePayload::CallExpression {
                        kind: ce_uast::CallSyntaxKind::Constructor,
                        method,
                        ..
                    } = &init_n.payload
                {
                    let m = arena.slice_trimmed(*method, src);
                    if !m.is_empty() {
                        locals.insert(vname.to_owned(), m.to_owned());
                    }
                }
            }
        }
        _ => {}
    }
    let mut kids = Vec::new();
    arena.visit_direct_children(node_id, |c| kids.push(c));
    for c in kids {
        collect_ef_local_vars(arena, c, src, locals);
    }
}

fn is_ef_context_var_name(ident: &str) -> bool {
    let trimmed = ident.trim_start_matches('_').to_ascii_lowercase();
    matches!(
        trimmed.as_str(),
        "db" | "dbcontext" | "datacontext" | "efcontext" | "context"
    ) || trimmed.ends_with("dbcontext")
        || trimmed.ends_with("datacontext")
}

fn resolve_ef_arg_entity_type(
    raw_arg0: &str,
    scope: Option<&FnScopeTypes>,
    member_types: &FxHashMap<&str, &str>,
) -> Option<String> {
    if raw_arg0.is_empty() {
        return None;
    }
    if let Some(rest) = raw_arg0.strip_prefix("new ") {
        let ty = rest.split(['(', '<', '{', ' ']).next()?.trim();
        let simple = ty.rsplit(['.', ':']).next().unwrap_or(ty).trim();
        return is_valid_ef_entity_name(simple).then(|| simple.to_owned());
    }
    let ident = raw_arg0
        .strip_prefix("this.")
        .unwrap_or(raw_arg0)
        .trim();
    if !ident.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    let raw_type = scope
        .and_then(|s| s.locals.get(ident).or_else(|| s.params.get(ident)))
        .map(String::as_str)
        .or_else(|| member_types.get(ident).copied())?;
    unwrap_ef_entity_type(raw_type)
}

fn unwrap_ef_entity_type(raw_type: &str) -> Option<String> {
    let t = raw_type.trim().trim_end_matches('?').trim();
    if let Some(base) = t.strip_suffix("[]") {
        let simple = base.trim().rsplit(['.', ':']).next().unwrap_or(base).trim();
        return is_valid_ef_entity_name(simple).then(|| simple.to_owned());
    }
    if let Some(inner) = extract_ef_collection_entity_type(
        t,
        &[
            "List",
            "IList",
            "ICollection",
            "IEnumerable",
            "IReadOnlyList",
            "IReadOnlyCollection",
            "HashSet",
            "ISet",
            "DbSet",
            "IDbSet",
        ],
    ) {
        return is_valid_ef_entity_name(&inner).then_some(inner);
    }
    let before_gen = t.split('<').next().unwrap_or(t).trim();
    let simple = before_gen.rsplit(['.', ':']).next().unwrap_or(before_gen).trim();
    is_valid_ef_entity_name(simple).then(|| simple.to_owned())
}

fn extract_ef_collection_entity_type(raw_type: &str, wrappers: &[&str]) -> Option<String> {
    let lt = raw_type.find('<')?;
    let gt = raw_type.rfind('>')?;
    if gt <= lt + 1 {
        return None;
    }
    let outer = raw_type[..lt]
        .trim()
        .rsplit(['.', ':'])
        .next()
        .unwrap_or("")
        .trim();
    if !wrappers.contains(&outer) {
        return None;
    }
    let inner = raw_type[lt + 1..gt].split(',').next()?.trim().trim_end_matches('?').trim();
    let before_gen = inner.split('<').next().unwrap_or(inner).trim();
    let simple = before_gen.rsplit(['.', ':']).next().unwrap_or(before_gen).trim();
    (!simple.is_empty()).then(|| simple.to_owned())
}

fn is_valid_ef_entity_name(name: &str) -> bool {
    !name.is_empty()
        && crate::typed_bridge::is_non_primitive_type(name)
        && !matches!(
            name,
            "Guid"
                | "DateTime"
                | "DateTimeOffset"
                | "DateOnly"
                | "TimeOnly"
                | "TimeSpan"
                | "CancellationToken"
                | "Task"
                | "ValueTask"
                | "Exception"
                | "Type"
                | "Object"
        )
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_valid_ef_schema_name(schema: &str) -> bool {
    let s = schema.trim();
    if s.is_empty() || s.len() > 64 {
        return false;
    }
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return false;
    }
    let low = s.to_ascii_lowercase();
    if low.ends_with("schema") || low.ends_with("schemaname") {
        return false;
    }
    !matches!(
        low.as_str(),
        "table"
            | "select"
            | "from"
            | "where"
            | "create"
            | "drop"
            | "insert"
            | "update"
            | "delete"
            | "schema"
            | "database"
            | "default"
            | "null"
            | "true"
            | "false"
            | "index"
            | "view"
            | "order"
            | "group"
            | "user"
            | "key"
    )
}

fn apply_csharp_ef_core_entity_tables_and_fks<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    _file_id: &str,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
) {
    let src = ctx.source;
    #[derive(Clone)]
    struct EntityTableMeta {
        class_name: String,
        type_id: String,
        table_id: String,
        nav_targets: Vec<String>,
    }

    let mut type_ids_by_name: FxHashMap<String, String> = FxHashMap::default();
    for n in &out.parsed.nodes {
        if n.kind == NodeKind::Type {
            type_ids_by_name.insert(n.name.clone(), n.id.clone());
        }
    }

    let mut entities: Vec<EntityTableMeta> = Vec::new();
    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let NodePayload::TypeDeclaration {
            name,
            annotations,
            members,
            ..
        } = &node.payload
        else {
            return true;
        };
        let class_name = arena.slice_trimmed(*name, src);
        if class_name.is_empty() {
            return true;
        }
        let mut table_name: Option<String> = None;
        let mut schema_name: Option<String> = None;
        for &aid in arena.children_of(*annotations) {
            let Some(an) = arena.get(aid) else {
                continue;
            };
            let NodePayload::Annotation {
                name: aname,
                arguments,
            } = &an.payload
            else {
                continue;
            };
            let raw_an = arena.slice_trimmed(*aname, src);
            let short = raw_an.rsplit('.').next().unwrap_or(raw_an).trim();
            if matches!(short, "Table" | "TableAttribute") {
                for &arg_id in arena.children_of(*arguments) {
                    if let Some((k, v)) = extract_csharp_named_or_pos_string(arena, arg_id, src) {
                        if k.is_empty() && table_name.is_none() {
                            table_name = Some(v);
                        } else if k.eq_ignore_ascii_case("Schema") {
                            schema_name = Some(v);
                        } else if k.eq_ignore_ascii_case("Name") {
                            table_name = Some(v);
                        }
                    }
                }
            }
        }
        let Some(tbl_name) = table_name.filter(|s| !s.is_empty()) else {
            return true;
        };
        let type_id = type_ids_by_name
            .get(class_name)
            .cloned()
            .unwrap_or_else(|| ids::type_id(ctx.file_path, class_name));
        let (line, _) = node.span.start_pos_1based();
        let line = line.max(1);
        let tid = ids::table_id_with_schema(schema_name.as_deref(), &tbl_name);
        let mut nav_targets: Vec<String> = Vec::new();
        let mut columns_meta: Vec<serde_json::Value> = Vec::new();

        visit_type_members(arena, *members, &mut |mid| {
            let Some(mn) = arena.get(mid) else {
                return;
            };
            let NodePayload::MemberDeclaration {
                name: mname,
                type_ref,
                annotations: manns,
                ..
            } = &mn.payload
            else {
                return;
            };
            let prop_name = arena.slice_trimmed(*mname, src);
            if prop_name.is_empty() {
                return;
            }
            let raw_ty = type_ref
                .and_then(|tr| arena.get(tr))
                .map(|trn| trn.span.slice().as_trimmed(src))
                .unwrap_or("");
            let clean_ty = raw_ty
                .trim_end_matches('?')
                .split('<')
                .next()
                .unwrap_or(raw_ty)
                .rsplit(['.', ':'])
                .next()
                .unwrap_or("")
                .trim();
            let mut is_pk = prop_name.eq_ignore_ascii_case("Id");
            for &paid in arena.children_of(*manns) {
                if let Some(pa) = arena.get(paid)
                    && let NodePayload::Annotation { name: pan, .. } = &pa.payload
                {
                    let pas = arena.slice_trimmed(*pan, src);
                    let ps = pas.rsplit('.').next().unwrap_or(pas).trim();
                    if matches!(ps, "Key" | "KeyAttribute") {
                        is_pk = true;
                    }
                }
            }
            if is_valid_ef_entity_name(clean_ty) {
                nav_targets.push(clean_ty.to_owned());
            } else {
                columns_meta.push(json!({
                    "name": prop_name,
                    "type": raw_ty,
                    "is_pk": is_pk,
                    "is_fk": prop_name.ends_with("Id") && prop_name.len() > 2,
                }));
            }
        });

        if seen_nodes.insert(tid.clone()) {
            let mut tbl_node = ExtractedNode::new(&tid, NodeKind::Table, &tbl_name)
                .with_path(ctx.file_path)
                .with_file_path(ctx.file_path)
                .with_language("csharp")
                .with_line_range(line, line)
                .with_prop("orm", json!("ef-core"))
                .with_prop("entity_type", json!(class_name))
                .with_prop("columns", json!(columns_meta));
            if let Some(ref sch) = schema_name {
                tbl_node = tbl_node.with_prop("schema", json!(sch));
            }
            out.parsed.add_node(tbl_node);
        }
        out.parsed.add_edge(ExtractedEdge::new(
            &type_id,
            &tid,
            RelationshipKind::PersistedIn,
        ));
        entities.push(EntityTableMeta {
            class_name: class_name.to_owned(),
            type_id,
            table_id: tid,
            nav_targets,
        });
        true
    });

    let by_class: FxHashMap<String, String> = entities
        .iter()
        .map(|e| (e.class_name.clone(), e.table_id.clone()))
        .collect();
    for ent in &entities {
        let _ = &ent.type_id;
        for target in &ent.nav_targets {
            if let Some(parent_tid) = by_class.get(target)
                && parent_tid != &ent.table_id
            {
                out.parsed.add_edge(
                    ExtractedEdge::new(&ent.table_id, parent_tid, RelationshipKind::References)
                        .with_prop("operation", json!("references")),
                );
            }
        }
    }
}

fn apply_csharp_grpc_endpoints_and_clients<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    project_key: &str,
    _file_id: &str,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
) {
    let src = ctx.source;
    let has_grpc_import = out.imports.iter().any(|i| i.starts_with("Grpc"));

    let mut fn_id_by_name_line: FxHashMap<(String, u32), String> = FxHashMap::default();
    let mut type_id_by_name: FxHashMap<String, String> = FxHashMap::default();
    for n in &out.parsed.nodes {
        match n.kind {
            NodeKind::Function => {
                if let Some(sl) = n.prop("start_line").and_then(|v| v.as_u64()) {
                    fn_id_by_name_line.insert((n.name.clone(), sl as u32), n.id.clone());
                }
            }
            NodeKind::Type => {
                type_id_by_name.insert(n.name.clone(), n.id.clone());
            }
            _ => {}
        }
    }

    // Collect `using Alias = Ns.Basket.BasketClient;` type aliases from source lines.
    let mut type_aliases: FxHashMap<String, String> = FxHashMap::default();
    for line in src.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("using ")
            && let Some((alias, target)) = rest.trim_end_matches(';').split_once('=')
        {
            let a = alias.trim();
            let tgt = target.trim();
            if !a.is_empty() && !tgt.is_empty() {
                type_aliases.insert(a.to_owned(), tgt.to_owned());
            }
        }
    }

    let mut client_var_services: FxHashMap<String, String> = FxHashMap::default();
    let mut factory_fn_services: FxHashMap<String, String> = FxHashMap::default();
    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        match &node.payload {
            NodePayload::TypeDeclaration {
                name,
                base_types,
                members,
                ..
            } => {
                let tname = arena.slice_trimmed(*name, src);
                let tid = type_id_by_name
                    .get(tname)
                    .cloned()
                    .unwrap_or_else(|| ids::type_id(ctx.file_path, tname));
                let mut is_grpc_server = false;
                for &bid in arena.children_of(*base_types) {
                    if let Some(bn) = arena.get(bid)
                        && let NodePayload::BaseTypeClause { type_ref, .. } = &bn.payload
                        && let Some(trn) = arena.get(*type_ref)
                    {
                        let base_raw = trn.span.slice().as_trimmed(src);
                        let simple = base_raw
                            .split('<')
                            .next()
                            .unwrap_or(base_raw)
                            .rsplit('.')
                            .next()
                            .unwrap_or(base_raw)
                            .trim();
                        if simple.ends_with("Base")
                            && !matches!(
                                simple,
                                "ControllerBase"
                                    | "ComponentBase"
                                    | "PageModelBase"
                                    | "RazorComponentBase"
                                    | "BackgroundService"
                                    | "DbContext"
                                    | "EntityBase"
                                    | "CommandBase"
                                    | "QueryBase"
                            )
                            && (has_grpc_import || base_raw.contains('.'))
                        {
                            is_grpc_server = true;
                        }
                    }
                }
                visit_type_members(arena, *members, &mut |mid| {
                    let Some(mn) = arena.get(mid) else {
                        return;
                    };
                    match &mn.payload {
                        NodePayload::MemberDeclaration {
                            name: mname,
                            type_ref: Some(tr),
                            ..
                        } => {
                            if let Some(trn) = arena.get(*tr) {
                                let m_str = arena.slice_trimmed(*mname, src);
                                if !m_str.is_empty() {
                                    let raw_ty = trn.span.slice().as_trimmed(src);
                                    let resolved = type_aliases
                                        .get(raw_ty)
                                        .map(String::as_str)
                                        .unwrap_or(raw_ty);
                                    if let Some(svc) =
                                        grpc_client_service_name(resolved, has_grpc_import)
                                    {
                                        client_var_services.insert(m_str.to_owned(), svc);
                                    }
                                }
                            }
                        }
                        NodePayload::FunctionDeclaration {
                            name: mname,
                            modifiers,
                            parameters: mparams,
                            return_type,
                            ..
                        } => {
                            let fn_name = arena.slice_trimmed(*mname, src);
                            if !fn_name.is_empty()
                                && let Some(rt) = return_type
                                && let Some(trn) = arena.get(*rt)
                            {
                                let rty = trn.span.slice().as_trimmed(src);
                                let resolved =
                                    type_aliases.get(rty).map(String::as_str).unwrap_or(rty);
                                if let Some(svc) =
                                    grpc_client_service_name(resolved, has_grpc_import)
                                {
                                    factory_fn_services.insert(fn_name.to_owned(), svc);
                                }
                            }
                            if !is_grpc_server
                                || tname.is_empty()
                                || modifiers.contains(ce_uast::SyntaxModifiers::PRIVATE)
                            {
                                return;
                            }
                            let (fl, _) = mn.span.start_pos_1based();
                            let fl = fl.max(1);
                            let qualified = format!("{tname}.{fn_name}");
                            let fn_id = fn_id_by_name_line
                                .get(&(fn_name.to_owned(), fl))
                                .or_else(|| fn_id_by_name_line.get(&(qualified.clone(), fl)))
                                .cloned()
                                .unwrap_or_else(|| ids::function_id(ctx.file_path, &qualified));
                            let has_ctx = arena.children_of(*mparams).iter().any(|&pid| {
                                arena.get(pid).is_some_and(|p| {
                                    p.span.slice().as_trimmed(src).contains("ServerCallContext")
                                })
                            });
                            if has_ctx || modifiers.contains(ce_uast::SyntaxModifiers::OVERRIDE) {
                                let req_type = extract_first_payload_param(arena, *mparams, src);
                                let resp_type = return_type
                                    .and_then(|tr| arena.get(tr))
                                    .and_then(|trn| {
                                        unwrap_async_return_type(trn.span.slice().as_trimmed(src))
                                    });
                                let route = format!("/{tname}/{fn_name}");
                                let ep_id = ids::endpoint_id(project_key, "RPC", &route);
                                if seen_nodes.insert(ep_id.clone()) {
                                    let mut ep = ExtractedNode::new(
                                        &ep_id,
                                        NodeKind::Endpoint,
                                        format!("RPC:{route}"),
                                    )
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("csharp")
                                    .with_line_range(fl, fl)
                                    .with_prop("http_method", json!("RPC"))
                                    .with_prop("protocol", json!("gRPC"))
                                    .with_prop("route", json!(route))
                                    .with_prop("framework", json!("grpc"))
                                    .with_prop("operation_type", json!("Unary"));
                                    if let Some(ref rq) = req_type {
                                        ep = ep.with_prop("request_type", json!(rq));
                                    }
                                    if let Some(ref rs) = resp_type {
                                        ep = ep.with_prop("response_type", json!(rs));
                                    }
                                    out.parsed.add_node(ep);
                                }
                                out.parsed.add_edge(ExtractedEdge::new(
                                    &tid,
                                    &ep_id,
                                    RelationshipKind::Exposes,
                                ));
                                out.parsed.add_edge(ExtractedEdge::new(
                                    &ep_id,
                                    &fn_id,
                                    RelationshipKind::Triggers,
                                ));
                            }
                        }
                        _ => {}
                    }
                });
            }
            NodePayload::ParameterDeclaration {
                name,
                type_ref: Some(tr),
                ..
            } => {
                if let Some(trn) = arena.get(*tr) {
                    let pn = arena.slice_trimmed(*name, src);
                    if !pn.is_empty() {
                        let raw_ty = trn.span.slice().as_trimmed(src);
                        let resolved = type_aliases.get(raw_ty).map(String::as_str).unwrap_or(raw_ty);
                        if let Some(svc) = grpc_client_service_name(resolved, has_grpc_import) {
                            client_var_services.insert(pn.to_owned(), svc);
                        }
                    }
                }
            }
            NodePayload::VariableDeclaration {
                name,
                initializer: Some(init_id),
                ..
            } => {
                let vn = arena.slice_trimmed(*name, src);
                if !vn.is_empty() {
                    let raw_init = arena
                        .get(*init_id)
                        .map(|n| n.span.slice().as_trimmed(src))
                        .unwrap_or("");
                    if let Some(rest) = raw_init.strip_prefix("new ") {
                        let ty = rest.split(['(', '<', '{', ' ']).next().unwrap_or("").trim();
                        let resolved = type_aliases.get(ty).map(String::as_str).unwrap_or(ty);
                        if let Some(svc) = grpc_client_service_name(resolved, has_grpc_import) {
                            client_var_services.insert(vn.to_owned(), svc);
                        }
                    }
                }
            }
            _ => {}
        }
        true
    });

    for m in &out.semantics.member_types {
        if m.member_name.trim().is_empty() {
            continue;
        }
        let resolved = type_aliases
            .get(m.type_raw)
            .map(String::as_str)
            .unwrap_or(m.type_raw);
        if let Some(svc) = grpc_client_service_name(resolved, has_grpc_import) {
            client_var_services.insert(m.member_name.to_owned(), svc);
        }
    }

    if !client_var_services.is_empty() || !factory_fn_services.is_empty() {
        for c in &out.semantics.calls {
            let recv = c
                .receiver
                .trim()
                .strip_prefix("this.")
                .unwrap_or(c.receiver.trim())
                .trim();
            if recv.is_empty() {
                continue;
            }
            let svc_opt = client_var_services.get(recv).or_else(|| {
                let meth_call = recv.trim_end_matches("()").trim();
                factory_fn_services.get(meth_call)
            });
            if let Some(svc) = svc_opt {
                let rpc_method = c.method.strip_suffix("Async").unwrap_or(c.method);
                let target = format!("grpc://{svc}/{rpc_method}");
                let es_id = ids::external_service_id("grpc", &format!("{svc}/{rpc_method}"));
                if seen_nodes.insert(es_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&es_id, NodeKind::ExternalService, svc)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_prop("target", json!(target))
                            .with_prop("service_name", json!(svc))
                            .with_prop("protocol", json!("gRPC"))
                            .with_prop("http_method", json!("RPC"))
                            .with_prop("target_kind", json!("concrete"))
                            .with_prop("line", json!(c.line)),
                    );
                }
                out.parsed.add_edge(
                    ExtractedEdge::new(&c.enclosing_id, &es_id, RelationshipKind::ServiceCall)
                        .with_prop("line", json!(c.line)),
                );
            }
        }
    }
}

fn grpc_client_service_name(raw_type: &str, has_grpc_import: bool) -> Option<String> {
    let before_gen = raw_type.split('<').next().unwrap_or(raw_type).trim();
    let simple = before_gen.rsplit('.').next().unwrap_or(before_gen).trim();
    // Generated C# gRPC clients are concrete classes inheriting `ClientBase<T>`, never `I*Client`
    // interfaces, and must carry positive gRPC evidence (file imports `Grpc.*`, `Grpc*Client`
    // prefix, or protoc's nested `ServiceName.ServiceNameClient` type layout).
    if is_csharp_interface_name(simple) {
        return None;
    }
    let stripped = simple.strip_suffix("Client")?;
    let is_nested_proto_client = before_gen
        .rsplit_once('.')
        .is_some_and(|(qual, _)| qual.rsplit('.').next().is_some_and(|outer| outer == stripped));
    if !has_grpc_import && !simple.starts_with("Grpc") && !is_nested_proto_client {
        return None;
    }
    let svc = stripped
        .strip_prefix("Grpc")
        .unwrap_or(stripped)
        .trim();
    if svc.is_empty() || matches!(svc, "Http" | "Web" | "Rest" | "SignalR") {
        None
    } else {
        Some(svc.to_ascii_lowercase())
    }
}

fn apply_csharp_hotchocolate_graphql<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    project_key: &str,
    _file_id: &str,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
) {
    let src = ctx.source;
    let has_hc = out
        .imports
        .iter()
        .any(|i| i.starts_with("HotChocolate") || i == "HotChocolate");

    let mut fn_id_by_name_line: FxHashMap<(String, u32), String> = FxHashMap::default();
    let mut type_id_by_name: FxHashMap<String, String> = FxHashMap::default();
    for n in &out.parsed.nodes {
        match n.kind {
            NodeKind::Function => {
                if let Some(sl) = n.prop("start_line").and_then(|v| v.as_u64()) {
                    fn_id_by_name_line.insert((n.name.clone(), sl as u32), n.id.clone());
                }
            }
            NodeKind::Type => {
                type_id_by_name.insert(n.name.clone(), n.id.clone());
            }
            _ => {}
        }
    }

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let NodePayload::TypeDeclaration {
            name,
            annotations,
            members,
            ..
        } = &node.payload
        else {
            return true;
        };
        let tname = arena.slice_trimmed(*name, src);
        let tid = type_id_by_name
            .get(tname)
            .cloned()
            .unwrap_or_else(|| ids::type_id(ctx.file_path, tname));

        let mut class_op: Option<&'static str> = None;
        for &aid in arena.children_of(*annotations) {
            if let Some(an) = arena.get(aid)
                && let NodePayload::Annotation {
                    name: aname,
                    arguments,
                } = &an.payload
            {
                let raw = arena.slice_trimmed(*aname, src);
                let short = raw.rsplit('.').next().unwrap_or(raw).trim();
                if matches!(short, "ExtendObjectType" | "ObjectType" | "QueryType" | "MutationType" | "SubscriptionType")
                {
                    let arg_s = first_csharp_string_arg(arena, *arguments, src)
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    if arg_s.contains("mutation") || short.starts_with("Mutation") {
                        class_op = Some("Mutation");
                    } else if arg_s.contains("subscription") || short.starts_with("Subscription") {
                        class_op = Some("Subscription");
                    } else if arg_s.contains("query") || short.starts_with("Query") {
                        class_op = Some("Query");
                    }
                }
            }
        }

        visit_type_members(arena, *members, &mut |mid| {
            let Some(mn) = arena.get(mid) else {
                return;
            };
            let NodePayload::FunctionDeclaration {
                name: mname,
                modifiers,
                annotations: manns,
                parameters,
                return_type,
                ..
            } = &mn.payload
            else {
                return;
            };
            if modifiers.contains(ce_uast::SyntaxModifiers::PRIVATE) {
                return;
            }
            let mut method_op: Option<&'static str> = None;
            for &aid in arena.children_of(*manns) {
                if let Some(an) = arena.get(aid)
                    && let NodePayload::Annotation { name: aname, .. } = &an.payload
                {
                    let raw = arena.slice_trimmed(*aname, src);
                    let short = raw.rsplit('.').next().unwrap_or(raw).trim();
                    match short {
                        "Mutation" | "MutationAttribute" => method_op = Some("Mutation"),
                        "Query" | "QueryAttribute" => method_op = Some("Query"),
                        "Subscription" | "SubscriptionAttribute" => method_op = Some("Subscription"),
                        _ => {}
                    }
                }
            }
            let op_type = method_op.or(if has_hc { class_op } else { None });
            let Some(op_type) = op_type else {
                return;
            };
            let verb = match op_type {
                "Mutation" => "MUTATION",
                "Subscription" => "SUBSCRIPTION",
                _ => "QUERY",
            };
            let fn_name = arena.slice_trimmed(*mname, src);
            let (fl, _) = mn.span.start_pos_1based();
            let fl = fl.max(1);
            let qualified = format!("{tname}.{fn_name}");
            let fn_id = fn_id_by_name_line
                .get(&(fn_name.to_owned(), fl))
                .or_else(|| fn_id_by_name_line.get(&(qualified.clone(), fl)))
                .cloned()
                .unwrap_or_else(|| ids::function_id(ctx.file_path, &qualified));

            let req_type = extract_first_payload_param(arena, *parameters, src);
            let resp_type = return_type
                .and_then(|tr| arena.get(tr))
                .and_then(|trn| unwrap_async_return_type(trn.span.slice().as_trimmed(src)));

            let route = format!("/{fn_name}");
            let ep_id = ids::endpoint_id(project_key, verb, &route);
            if seen_nodes.insert(ep_id.clone()) {
                let mut ep = ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{verb}:{fn_name}"))
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("csharp")
                    .with_line_range(fl, fl)
                    .with_prop("http_method", json!(verb))
                    .with_prop("protocol", json!("GraphQL"))
                    .with_prop("route", json!(route))
                    .with_prop("framework", json!("hotchocolate"))
                    .with_prop("operation_type", json!(op_type));
                if let Some(ref rq) = req_type {
                    ep = ep.with_prop("request_type", json!(rq));
                }
                if let Some(ref rs) = resp_type {
                    ep = ep.with_prop("response_type", json!(rs));
                }
                out.parsed.add_node(ep);
            }
            out.parsed
                .add_edge(ExtractedEdge::new(&tid, &ep_id, RelationshipKind::Exposes));
            out.parsed
                .add_edge(ExtractedEdge::new(&ep_id, &fn_id, RelationshipKind::Triggers));
        });
        true
    });
}

fn visit_type_members(arena: &UastArena, members: NodeRange, f: &mut impl FnMut(NodeId)) {
    for &mid in arena.children_of(members) {
        if let Some(node) = arena.get(mid)
            && let NodePayload::SyntaxList { items, .. } = &node.payload
        {
            visit_type_members(arena, *items, f);
        } else {
            f(mid);
        }
    }
}

fn extract_first_payload_param(
    arena: &UastArena,
    parameters: NodeRange,
    src: &str,
) -> Option<String> {
    for &pid in arena.children_of(parameters) {
        let Some(pn) = arena.get(pid) else {
            continue;
        };
        let NodePayload::ParameterDeclaration {
            type_ref: Some(tr), ..
        } = &pn.payload
        else {
            continue;
        };
        let Some(trn) = arena.get(*tr) else {
            continue;
        };
        let raw_t = trn.span.slice().as_trimmed(src);
        let simple = raw_t
            .split('<')
            .next()
            .unwrap_or(raw_t)
            .rsplit('.')
            .next()
            .unwrap_or(raw_t)
            .trim_end_matches('?')
            .trim();
        if !matches!(
            simple,
            "" | "CancellationToken"
                | "HttpContext"
                | "ServerCallContext"
                | "string"
                | "int"
                | "long"
                | "bool"
                | "Guid"
                | "double"
                | "decimal"
                | "object"
        ) && !is_csharp_interface_name(simple)
        {
            return Some(simple.to_owned());
        }
    }
    None
}

fn apply_csharp_aspnetcore_payloads_and_security<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    project_key: &str,
    _file_id: &str,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
) {
    let src = ctx.source;
    let mut type_id_by_name: FxHashMap<String, String> = FxHashMap::default();
    for n in &out.parsed.nodes {
        if n.kind == NodeKind::Type {
            type_id_by_name.insert(n.name.clone(), n.id.clone());
        }
    }

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let NodePayload::TypeDeclaration {
            name,
            annotations,
            members,
            ..
        } = &node.payload
        else {
            return true;
        };
        let tname = arena.slice_trimmed(*name, src);
        let tid = type_id_by_name
            .get(tname)
            .cloned()
            .unwrap_or_else(|| ids::type_id(ctx.file_path, tname));

        let mut class_prefix: Option<String> = None;
        let mut class_roles: Vec<String> = Vec::new();
        let mut class_anon = false;
        for &aid in arena.children_of(*annotations) {
            if let Some(an) = arena.get(aid)
                && let NodePayload::Annotation {
                    name: aname,
                    arguments,
                } = &an.payload
            {
                let raw = arena.slice_trimmed(*aname, src);
                let short = raw.rsplit('.').next().unwrap_or(raw).trim();
                if matches!(short, "Route" | "RoutePrefix" | "RouteAttribute")
                    && let Some(p) = first_csharp_string_arg(arena, *arguments, src)
                {
                    let ctrl = tname.strip_suffix("Controller").unwrap_or(tname);
                    let resolved = p.replace("[controller]", ctrl);
                    class_prefix = Some(resolved);
                } else if matches!(short, "AllowAnonymous" | "AllowAnonymousAttribute") {
                    class_anon = true;
                } else if matches!(short, "Authorize" | "AuthorizeAttribute") {
                    for &arg_id in arena.children_of(*arguments) {
                        if let Some((k, v)) = extract_csharp_named_or_pos_string(arena, arg_id, src)
                            && k.eq_ignore_ascii_case("roles")
                        {
                            for r in v.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                                if !class_roles.iter().any(|x| x == r) {
                                    class_roles.push(r.to_owned());
                                }
                            }
                        }
                    }
                }
            }
        }

        visit_type_members(arena, *members, &mut |mid| {
            let Some(mn) = arena.get(mid) else {
                return;
            };
            let NodePayload::FunctionDeclaration {
                name: mname,
                annotations: manns,
                parameters,
                return_type,
                ..
            } = &mn.payload
            else {
                return;
            };
            let fn_name = arena.slice_trimmed(*mname, src);
            let (fl, _) = mn.span.start_pos_1based();
            let fl = fl.max(1);
            let mut m_roles = class_roles.clone();
            let mut m_anon = class_anon;
            let mut m_verbs: Vec<(&'static str, String)> = Vec::new();
            let mut m_route: Option<String> = None;

            for &aid in arena.children_of(*manns) {
                let Some(an) = arena.get(aid) else {
                    continue;
                };
                let NodePayload::Annotation {
                    name: aname,
                    arguments,
                } = &an.payload
                else {
                    continue;
                };
                let raw = arena.slice_trimmed(*aname, src);
                let short = raw.rsplit('.').next().unwrap_or(raw).trim();
                let verb = match short {
                    "HttpGet" | "HttpGetAttribute" => Some("GET"),
                    "HttpPost" | "HttpPostAttribute" => Some("POST"),
                    "HttpPut" | "HttpPutAttribute" => Some("PUT"),
                    "HttpDelete" | "HttpDeleteAttribute" => Some("DELETE"),
                    "HttpPatch" | "HttpPatchAttribute" => Some("PATCH"),
                    _ => None,
                };
                if let Some(v) = verb {
                    let sub = first_csharp_string_arg(arena, *arguments, src).unwrap_or_default();
                    m_verbs.push((v, sub));
                } else if matches!(short, "Route" | "RouteAttribute") {
                    m_route = first_csharp_string_arg(arena, *arguments, src);
                } else if matches!(short, "AllowAnonymous" | "AllowAnonymousAttribute") {
                    m_anon = true;
                } else if matches!(short, "Authorize" | "AuthorizeAttribute") {
                    for &arg_id in arena.children_of(*arguments) {
                        if let Some((k, v)) = extract_csharp_named_or_pos_string(arena, arg_id, src)
                            && k.eq_ignore_ascii_case("roles")
                        {
                            for r in v.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                                if !m_roles.iter().any(|x| x == r) {
                                    m_roles.push(r.to_owned());
                                }
                            }
                        }
                    }
                }
            }
            if m_verbs.is_empty() {
                return;
            }
            let req_type = extract_first_payload_param(arena, *parameters, src);
            let resp_type = return_type
                .and_then(|tr| arena.get(tr))
                .and_then(|trn| unwrap_async_return_type(trn.span.slice().as_trimmed(src)));
            if req_type.is_none() && resp_type.is_none() && m_roles.is_empty() && !m_anon {
                return;
            }
            for (http_method, sub) in m_verbs {
                let effective_sub = if !sub.is_empty() {
                    sub
                } else {
                    m_route.clone().unwrap_or_default()
                };
                let full_route = if effective_sub.starts_with('/') {
                    effective_sub
                } else if let Some(stripped) = effective_sub.strip_prefix("~/") {
                    format!("/{stripped}")
                } else {
                    let p = class_prefix.as_deref().unwrap_or("");
                    normalize_http_route(p, &effective_sub)
                };
                let full_route = full_route.replace("[action]", fn_name);
                let ep_id = ids::endpoint_id(project_key, http_method, &full_route);
                if seen_nodes.insert(ep_id.clone()) {
                    let mut ep = ExtractedNode::new(
                        &ep_id,
                        NodeKind::Endpoint,
                        format!("{http_method}:{full_route}"),
                    )
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("csharp")
                    .with_line_range(fl, fl)
                    .with_prop("http_method", json!(http_method))
                    .with_prop("protocol", json!("REST"))
                    .with_prop("route", json!(full_route))
                    .with_prop("framework", json!("aspnet_controller"));
                    if let Some(ref rq) = req_type {
                        ep = ep.with_prop("request_type", json!(rq));
                    }
                    if let Some(ref rs) = resp_type {
                        ep = ep.with_prop("response_type", json!(rs));
                    }
                    if m_anon {
                        ep = ep.with_prop("is_anonymous", json!(true));
                    }
                    if !m_roles.is_empty() {
                        ep = ep.with_prop("required_roles", json!(m_roles.join(",")));
                    }
                    out.parsed.add_node(ep);
                }
                out.parsed
                    .add_edge(ExtractedEdge::new(&tid, &ep_id, RelationshipKind::Exposes));
            }
        });
        true
    });
}

fn unwrap_async_return_type(raw: &str) -> Option<String> {
    let mut t = raw.trim().to_owned();
    loop {
        let mut unwrapped = None;
        for wrapper in ["Task", "ValueTask", "ActionResult", "IActionResult"] {
            if let Some(inner) = extract_generic_arg_for(&t, wrapper) {
                unwrapped = Some(inner);
                break;
            }
        }
        if let Some(inner) = unwrapped {
            t = inner.trim_end_matches('?').trim().to_owned();
        } else {
            break;
        }
    }
    let trimmed = t.trim_end_matches('?').trim();
    if matches!(
        trimmed,
        "" | "void" | "Task" | "ValueTask" | "IActionResult" | "ActionResult" | "IResult"
    ) {
        None
    } else {
        Some(trimmed.rsplit('.').next().unwrap_or(trimmed).to_owned())
    }
}

fn apply_csharp_dapper_sql_calls<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    _file_id: &str,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
) {
    if out.semantics.calls.is_empty() {
        return;
    }
    let src = ctx.source;
    let mut sql_vars: FxHashMap<String, String> = FxHashMap::default();
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::VariableDeclaration {
                    name,
                    initializer: Some(init_id),
                    ..
                }
                | NodePayload::MemberDeclaration {
                    name,
                    initializer: Some(init_id),
                    ..
                } => {
                    let vn = arena.slice_trimmed(*name, src);
                    if !vn.is_empty()
                        && let Some(val) = extract_csharp_string_literal(arena, *init_id, src)
                    {
                        sql_vars.insert(vn.to_owned(), val);
                    }
                }
                _ => {}
            }
        }
        true
    });

    for c in &out.semantics.calls {
        let is_write_meth = matches!(c.method, "Execute" | "ExecuteAsync");
        let is_read_meth = matches!(
            c.method,
            "Query"
                | "QueryAsync"
                | "QuerySingle"
                | "QuerySingleAsync"
                | "QuerySingleOrDefaultAsync"
                | "QueryFirstAsync"
                | "QueryFirstOrDefaultAsync"
                | "ExecuteScalar"
                | "ExecuteScalarAsync"
        );
        if !is_write_meth && !is_read_meth {
            continue;
        }
        let Some(arg0) = c.args.first() else {
            continue;
        };
        let sql_str = arg0
            .string_value
            .as_deref()
            .or_else(|| sql_vars.get(arg0.raw.trim()).map(String::as_str));
        let Some(sql) = sql_str.filter(|s| crate::sql::looks_like_sql(s)) else {
            continue;
        };
        for op in crate::sql::extract_sql_table_ops(sql) {
            let tid = ids::table_id(&op.table_name);
            if seen_nodes.insert(tid.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&tid, NodeKind::Table, &op.table_name)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language("csharp")
                        .with_line_range(c.line.max(1), c.line.max(1))
                        .with_prop("orm", json!("dapper")),
                );
            }
            out.parsed
                .add_edge(ExtractedEdge::new(&c.enclosing_id, &tid, op.rel_kind));
        }
    }
}

fn apply_csharp_cqrs_handlers<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    _file_id: &str,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
) {
    let src = ctx.source;
    let mut fn_id_by_name_line: FxHashMap<(String, u32), String> = FxHashMap::default();
    let mut type_id_by_name: FxHashMap<String, String> = FxHashMap::default();
    for m in &out.semantics.methods {
        if !m.method_name.is_empty() && !m.method_id.is_empty() {
            fn_id_by_name_line.insert((m.method_name.to_owned(), m.line), m.method_id.clone());
            if !m.owner_type_name.is_empty() && !m.owner_id.is_empty() {
                type_id_by_name
                    .entry(m.owner_type_name.clone())
                    .or_insert_with(|| m.owner_id.clone());
            }
        }
    }
    for bt in &out.semantics.base_types {
        if !bt.type_name.is_empty() && !bt.type_id.is_empty() {
            type_id_by_name
                .entry(bt.type_name.to_owned())
                .or_insert_with(|| bt.type_id.clone());
        }
    }
    for n in &out.parsed.nodes {
        match n.kind {
            NodeKind::Function => {
                if let Some(sl) = n.prop("start_line").and_then(|v| v.as_u64()) {
                    fn_id_by_name_line
                        .entry((n.name.clone(), sl as u32))
                        .or_insert_with(|| n.id.clone());
                }
            }
            NodeKind::Type => {
                type_id_by_name
                    .entry(n.name.clone())
                    .or_insert_with(|| n.id.clone());
            }
            _ => {}
        }
    }

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let NodePayload::TypeDeclaration {
            kind,
            name,
            base_types,
            members,
            ..
        } = &node.payload
        else {
            return true;
        };
        if matches!(kind, ce_uast::TypeSyntaxKind::Interface) {
            return true;
        }
        let tname = arena.slice_trimmed(*name, src);
        let tid = type_id_by_name
            .get(tname)
            .cloned()
            .unwrap_or_else(|| ids::type_id(ctx.file_path, tname));

        let mut is_query_handler = false;
        let mut is_cmd_handler = false;
        let mut msg_name: Option<String> = None;

        for &bid in arena.children_of(*base_types) {
            if let Some(bn) = arena.get(bid)
                && let NodePayload::BaseTypeClause { type_ref, .. } = &bn.payload
                && let Some(trn) = arena.get(*type_ref)
            {
                let base_raw = trn.span.slice().as_trimmed(src);
                if let Some(q) = extract_generic_arg_for(base_raw, "IQueryHandler") {
                    is_query_handler = true;
                    msg_name = Some(q);
                } else if let Some(c) = extract_generic_arg_for(base_raw, "ICommandHandler") {
                    is_cmd_handler = true;
                    msg_name = Some(c);
                } else if let Some(r) = extract_generic_arg_for(base_raw, "IRequestHandler") {
                    if r.ends_with("Query") {
                        is_query_handler = true;
                    } else if r.ends_with("Command") {
                        is_cmd_handler = true;
                    }
                    msg_name = Some(r);
                }
            }
        }
        if !is_query_handler && !is_cmd_handler {
            if tname.ends_with("QueryHandler") {
                is_query_handler = true;
            } else if tname.ends_with("CommandHandler") {
                is_cmd_handler = true;
            }
        }
        if !is_query_handler && !is_cmd_handler {
            return true;
        }

        let mut handle_fn_ids: Vec<String> = Vec::new();
        visit_type_members(arena, *members, &mut |mid| {
            if let Some(mn) = arena.get(mid)
                && let NodePayload::FunctionDeclaration {
                    name: mn_name,
                    parameters,
                    ..
                } = &mn.payload
            {
                let mname = arena.slice_trimmed(*mn_name, src);
                if matches!(mname, "Handle" | "HandleAsync") {
                    let (fl, _) = mn.span.start_pos_1based();
                    let qualified = format!("{tname}.{mname}");
                    let fn_id = fn_id_by_name_line
                        .get(&(mname.to_owned(), fl.max(1)))
                        .or_else(|| fn_id_by_name_line.get(&(qualified.clone(), fl.max(1))))
                        .cloned()
                        .unwrap_or_else(|| ids::function_id(ctx.file_path, &qualified));
                    handle_fn_ids.push(fn_id);
                    if msg_name.is_none()
                        && let Some(&pid) = arena.children_of(*parameters).first()
                        && let Some(pn) = arena.get(pid)
                        && let NodePayload::ParameterDeclaration {
                            type_ref: Some(tr), ..
                        } = &pn.payload
                        && let Some(trn) = arena.get(*tr)
                    {
                        let raw_p = trn.span.slice().as_trimmed(src);
                        let clean = raw_p
                            .split('<')
                            .next()
                            .unwrap_or(raw_p)
                            .rsplit('.')
                            .next()
                            .unwrap_or(raw_p)
                            .trim();
                        if !clean.is_empty() && clean != "CancellationToken" {
                            msg_name = Some(clean.to_owned());
                        }
                    }
                }
            }
        });

        let Some(mname) = msg_name.filter(|s| {
            let b = s.as_bytes();
            b.len() > 1
                && b[0].is_ascii_uppercase()
                && !(b[0] == b'T' && b[1].is_ascii_uppercase())
        }) else {
            return true;
        };
        let (role, rel) = if is_query_handler {
            ("query", RelationshipKind::HandlesQuery)
        } else {
            ("command", RelationshipKind::HandlesCommand)
        };
        let msg_id = ids::message_id(role, &mname);
        if seen_nodes.insert(msg_id.clone()) {
            out.parsed.add_node(
                ExtractedNode::new(&msg_id, NodeKind::Message, &mname)
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_prop("role", json!(role))
                    .with_prop("type_name", json!(mname)),
            );
        }
        out.parsed.add_edge(ExtractedEdge::new(&tid, &msg_id, rel));
        for fid in handle_fn_ids {
            out.parsed.add_edge(ExtractedEdge::new(&fid, &msg_id, rel));
        }
        true
    });
}

fn apply_csharp_authorize_post_stamp(out: &mut UastExtractOutput<'_>) {
    let mut fn_roles: FxHashMap<String, Vec<String>> = FxHashMap::default();
    let mut fn_anon: FxHashSet<String> = FxHashSet::default();
    let mut pol_info: FxHashMap<String, (Option<String>, bool)> = FxHashMap::default();

    for n in &out.parsed.nodes {
        if n.kind == NodeKind::Policy {
            let pkind = n.prop("policy_kind").and_then(|v| v.as_str()).unwrap_or("");
            if pkind == "anonymous" || n.name.eq_ignore_ascii_case("AllowAnonymous") {
                pol_info.insert(n.id.clone(), (None, true));
            } else if pkind == "role" {
                let role = n.prop("roles").and_then(|v| v.as_str()).unwrap_or(&n.name);
                pol_info.insert(n.id.clone(), (Some(role.to_owned()), false));
            }
        }
    }
    for e in &out.parsed.edges {
        if e.kind == RelationshipKind::GuardedBy
            && let Some((role_opt, is_anon)) = pol_info.get(&e.to_id)
        {
            if *is_anon {
                fn_anon.insert(e.from_id.clone());
            }
            if let Some(r) = role_opt {
                fn_roles.entry(e.from_id.clone()).or_default().push(r.clone());
            }
        }
    }
    let mut ep_targets: FxHashMap<String, Vec<String>> = FxHashMap::default();
    for e in &out.parsed.edges {
        if e.kind == RelationshipKind::Triggers {
            ep_targets.entry(e.from_id.clone()).or_default().push(e.to_id.clone());
        } else if e.kind == RelationshipKind::Exposes {
            ep_targets.entry(e.to_id.clone()).or_default().push(e.from_id.clone());
        }
    }
    for n in &mut out.parsed.nodes {
        if n.kind != NodeKind::Endpoint {
            continue;
        }
        if let Some(targets) = ep_targets.get(&n.id) {
            let mut roles: Vec<String> = Vec::new();
            let mut anon = false;
            for t in targets {
                if fn_anon.contains(t) {
                    anon = true;
                }
                if let Some(rs) = fn_roles.get(t) {
                    for r in rs {
                        if !roles.contains(r) {
                            roles.push(r.clone());
                        }
                    }
                }
            }
            if anon {
                n.set_prop("is_anonymous", json!(true));
            }
            if !roles.is_empty() {
                n.set_prop("required_roles", json!(roles.join(",")));
            }
        }
    }
}

fn apply_csharp_test_framework<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let mut fw_by_fn_name_line: FxHashMap<(String, u32), &'static str> = FxHashMap::default();
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id)
            && let NodePayload::FunctionDeclaration {
                name, annotations, ..
            } = &n.payload
        {
            let fn_name = arena.slice_trimmed(*name, src);
            let (sl, _) = n.span.start_pos_1based();
            for &aid in arena.children_of(*annotations) {
                if let Some(an) = arena.get(aid)
                    && let NodePayload::Annotation { name: aname, .. } = &an.payload
                {
                    let raw = arena.slice_trimmed(*aname, src);
                    let short = raw.rsplit('.').next().unwrap_or(raw).trim();
                    let fw = match short {
                        "Fact" | "FactAttribute" | "Theory" | "TheoryAttribute" => Some("xunit"),
                        "Test"
                        | "TestAttribute"
                        | "TestCase"
                        | "TestCaseAttribute"
                        | "TestCaseSource" => Some("nunit"),
                        "TestMethod" | "TestMethodAttribute" | "DataTestMethod" => Some("mstest"),
                        _ => None,
                    };
                    if let Some(f) = fw {
                        fw_by_fn_name_line.insert((fn_name.to_owned(), sl.max(1)), f);
                        break;
                    }
                }
            }
        }
        true
    });
    if fw_by_fn_name_line.is_empty() {
        return;
    }
    for n in &mut out.parsed.nodes {
        if n.kind == NodeKind::Function
            && let Some(sl) = n.prop("start_line").and_then(|v| v.as_u64())
            && let Some(fw) = fw_by_fn_name_line.get(&(n.name.clone(), sl as u32))
        {
            n.set_prop("test_framework", json!(*fw));
        }
    }
}

/// Razor UAST-only hook: component `Type`, `@page` `Endpoint`, `@inject`/`@model`/`@inherits`,
/// and `UiElement` `Renders`.
pub fn apply_razor_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let project_name = ctx.project_name.unwrap_or(ctx.file_path);
    let comp_name = component_name_from_path(ctx.file_path);
    let type_id = ids::type_id(ctx.file_path, &comp_name);

    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();
    let mut seen_refs: FxHashSet<(String, RelationshipKind)> = out
        .parsed
        .unresolved_refs
        .iter()
        .map(|r| (r.target_name.clone(), r.kind))
        .collect();

    if seen_nodes.insert(type_id.clone()) {
        out.parsed.add_node(
            ExtractedNode::new(&type_id, NodeKind::Type, &comp_name)
                .with_path(ctx.file_path)
                .with_file_path(ctx.file_path)
                .with_language("razor")
                .with_symbol(&comp_name)
                .with_line_range(1, src.lines().count().max(1) as u32)
                .with_prop("type_kind", json!("component")),
        );
    }
    if seen_edges.insert((file_id.clone(), type_id.clone(), RelationshipKind::Contains)) {
        out.parsed
            .add_edge(ExtractedEdge::new(&file_id, &type_id, RelationshipKind::Contains));
    }

    let member_fn_ids: FxHashSet<String> = out
        .parsed
        .nodes
        .iter()
        .filter(|n| matches!(n.kind, NodeKind::Function | NodeKind::Member))
        .map(|n| n.id.clone())
        .collect();
    for e in &mut out.parsed.edges {
        if e.from_id == file_id
            && e.kind == RelationshipKind::Contains
            && member_fn_ids.contains(&e.to_id)
        {
            e.from_id = type_id.clone();
        }
    }

    let Some(doc) = arena.get(root) else {
        return;
    };
    let NodePayload::Document { children } = &doc.payload else {
        return;
    };
    for &cid in arena.children_of(*children) {
        let Some(node) = arena.get(cid) else {
            continue;
        };
        let (line_no, _) = node.span.start_pos_1based();
        match &node.payload {
            NodePayload::Annotation { name, arguments } => {
                let directive = arena.slice_trimmed(*name, src);
                match directive {
                    "@page" => {
                        if let Some(&arg_id) = arena.children_of(*arguments).first()
                            && let Some(arg_n) = arena.get(arg_id)
                        {
                            let raw = arg_n.span.slice().as_trimmed(src).trim_matches('"');
                            if !raw.is_empty() {
                                let norm = normalize_http_route("", raw);
                                let ep_id = ids::endpoint_id(project_name, "GET", &norm);
                                if seen_nodes.insert(ep_id.clone()) {
                                    out.parsed.add_node(
                                        ExtractedNode::new(
                                            &ep_id,
                                            NodeKind::Endpoint,
                                            format!("GET {norm}"),
                                        )
                                        .with_path(ctx.file_path)
                                        .with_file_path(ctx.file_path)
                                        .with_language("razor")
                                        .with_line_range(line_no, line_no)
                                        .with_prop("http_method", json!("GET"))
                                        .with_prop("route", json!(norm)),
                                    );
                                }
                                if seen_edges.insert((
                                    type_id.clone(),
                                    ep_id.clone(),
                                    RelationshipKind::Exposes,
                                )) {
                                    out.parsed.add_edge(ExtractedEdge::new(
                                        &type_id,
                                        &ep_id,
                                        RelationshipKind::Exposes,
                                    ));
                                }
                            }
                        }
                    }
                    "@inject" | "@model" => {
                        if let Some(&arg_id) = arena.children_of(*arguments).first()
                            && let Some(arg_n) = arena.get(arg_id)
                        {
                            let target = arg_n.span.slice().as_trimmed(src);
                            if !target.is_empty()
                                && seen_refs.insert((target.to_owned(), RelationshipKind::DependsOn))
                            {
                                out.parsed.add_unresolved(
                                    UnresolvedRef::new(
                                        &type_id,
                                        target,
                                        RelationshipKind::DependsOn,
                                    )
                                    .with_line(line_no),
                                );
                            }
                        }
                    }
                    "aspnet:webservice" | "aspnet:servicehost" | "aspnet:handler" => {
                        let target_cls = arena
                            .children_of(*arguments)
                            .first()
                            .and_then(|&aid| arena.get(aid))
                            .map(|an| an.span.slice().as_trimmed(src).trim_matches('"'))
                            .unwrap_or("");
                        let fname = ctx.file_name();
                        let route = format!("/{fname}");
                        let (proto, method, fw) = if directive == "aspnet:handler" {
                            ("REST", "ANY", "aspnet_ashx")
                        } else {
                            ("SOAP", "SOAP", "aspnet_soap")
                        };
                        let ep_id = ids::endpoint_id(project_name, method, &route);
                        if seen_nodes.insert(ep_id.clone()) {
                            out.parsed.add_node(
                                ExtractedNode::new(
                                    &ep_id,
                                    NodeKind::Endpoint,
                                    format!("{method}:{route}"),
                                )
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("razor")
                                .with_line_range(line_no, line_no)
                                .with_prop("http_method", json!(method))
                                .with_prop("protocol", json!(proto))
                                .with_prop("route", json!(route))
                                .with_prop("framework", json!(fw)),
                            );
                        }
                        if seen_edges.insert((
                            file_id.clone(),
                            ep_id.clone(),
                            RelationshipKind::Exposes,
                        )) {
                            out.parsed.add_edge(ExtractedEdge::new(
                                &file_id,
                                &ep_id,
                                RelationshipKind::Exposes,
                            ));
                        }
                        if !target_cls.is_empty() {
                            let simple = target_cls.rsplit('.').next().unwrap_or(target_cls);
                            if seen_refs.insert((simple.to_owned(), RelationshipKind::Triggers)) {
                                out.parsed.add_unresolved(
                                    UnresolvedRef::new(&ep_id, simple, RelationshipKind::Triggers)
                                        .with_line(line_no),
                                );
                            }
                        }
                    }
                    "aspnet:application" => {
                        let target_cls = arena
                            .children_of(*arguments)
                            .first()
                            .and_then(|&aid| arena.get(aid))
                            .map(|an| an.span.slice().as_trimmed(src).trim_matches('"'))
                            .unwrap_or("Global");
                        let ep_id = ids::entrypoint_id(project_name, "aspnet-global", target_cls);
                        if seen_nodes.insert(ep_id.clone()) {
                            out.parsed.add_node(
                                ExtractedNode::new(&ep_id, NodeKind::EntryPoint, target_cls)
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("razor")
                                    .with_line_range(line_no, line_no)
                                    .with_prop("entrypoint_kind", "aspnet-application"),
                            );
                        }
                        if seen_edges.insert((
                            file_id.clone(),
                            ep_id.clone(),
                            RelationshipKind::HasEntrypoint,
                        )) {
                            out.parsed.add_edge(ExtractedEdge::new(
                                &file_id,
                                &ep_id,
                                RelationshipKind::HasEntrypoint,
                            ));
                        }
                        let simple = target_cls.rsplit('.').next().unwrap_or(target_cls);
                        if !simple.is_empty()
                            && seen_refs.insert((simple.to_owned(), RelationshipKind::ImplementedBy))
                        {
                            out.parsed.add_unresolved(
                                UnresolvedRef::new(
                                    &ep_id,
                                    simple,
                                    RelationshipKind::ImplementedBy,
                                )
                                .with_line(line_no),
                            );
                        }
                    }
                    _ => {}
                }
            }
            NodePayload::BaseTypeClause { type_ref, .. } => {
                if let Some(tn) = arena.get(*type_ref) {
                    let base = tn.span.slice().as_trimmed(src);
                    if !base.is_empty()
                        && seen_refs.insert((base.to_owned(), RelationshipKind::InheritsFrom))
                    {
                        out.parsed.add_unresolved(
                            UnresolvedRef::new(&type_id, base, RelationshipKind::InheritsFrom)
                                .with_line(line_no),
                        );
                    }
                }
            }
            NodePayload::UiElement { tag_name, .. } => {
                let tag = arena.slice_trimmed(*tag_name, src);
                if !tag.is_empty()
                    && seen_refs.insert((tag.to_owned(), RelationshipKind::Renders))
                {
                    out.parsed.add_unresolved(
                        UnresolvedRef::new(&type_id, tag, RelationshipKind::Renders)
                            .with_line(line_no),
                    );
                }
            }
            _ => {}
        }
    }
}

/// XAML UAST-only hook: `x:Class` view `Type`, `x:DataType`, custom controls (`Renders`),
/// and event/command bindings (`Calls`).
pub fn apply_xaml_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();

    let mut x_class: Option<&'a str> = None;
    let mut kv_entries: Vec<(&'a str, &'a str, u32)> = Vec::new();
    let mut rendered_tags: Vec<(&'a str, u32)> = Vec::new();

    if let Some(doc) = arena.get(root)
        && let NodePayload::Document { children } = &doc.payload
    {
        for &cid in arena.children_of(*children) {
            let Some(node) = arena.get(cid) else {
                continue;
            };
            let (line_no, _) = node.span.start_pos_1based();
            match &node.payload {
                NodePayload::UiElement {
                    tag_name,
                    attributes,
                    ..
                } => {
                    let tag = tag_name.as_trimmed(src);
                    if let Some((prefix, local)) = tag.split_once(':')
                        && !matches!(prefix, "x" | "d" | "mc")
                        && local.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                    {
                        rendered_tags.push((local, line_no));
                    }
                    for &aid in arena.children_of(*attributes) {
                        collect_xaml_kv(arena, aid, src, &mut x_class, &mut kv_entries);
                    }
                }
                NodePayload::KeyValueExpression { .. } => {
                    collect_xaml_kv(arena, cid, src, &mut x_class, &mut kv_entries);
                }
                _ => {}
            }
        }
    }

    let view_name = x_class
        .map(|c| c.rsplit('.').next().unwrap_or(c).to_owned())
        .unwrap_or_else(|| component_name_from_path(ctx.file_path));
    let qualified = x_class.unwrap_or(view_name.as_str());
    let type_id = ids::type_id(ctx.file_path, qualified);

    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();
    let mut seen_refs: FxHashSet<(String, RelationshipKind)> = out
        .parsed
        .unresolved_refs
        .iter()
        .map(|r| (r.target_name.clone(), r.kind))
        .collect();

    if seen_nodes.insert(type_id.clone()) {
        out.parsed.add_node(
            ExtractedNode::new(&type_id, NodeKind::Type, &view_name)
                .with_path(ctx.file_path)
                .with_file_path(ctx.file_path)
                .with_language("xaml")
                .with_symbol(qualified)
                .with_line_range(1, src.lines().count().max(1) as u32)
                .with_prop("type_kind", json!("xaml_view")),
        );
    }
    if seen_edges.insert((file_id.clone(), type_id.clone(), RelationshipKind::Contains)) {
        out.parsed
            .add_edge(ExtractedEdge::new(&file_id, &type_id, RelationshipKind::Contains));
    }

    if let Some(cls) = x_class
        && seen_refs.insert((cls.to_owned(), RelationshipKind::DependsOn))
    {
        out.parsed.add_unresolved(
            UnresolvedRef::new(&type_id, cls, RelationshipKind::DependsOn).with_line(1),
        );
    }

    for (key, val, line_no) in kv_entries {
        match key {
            "x:DataType" => {
                let vm = val.rsplit(':').next().unwrap_or(val).trim();
                if !vm.is_empty() && seen_refs.insert((vm.to_owned(), RelationshipKind::DependsOn))
                {
                    out.parsed.add_unresolved(
                        UnresolvedRef::new(&type_id, vm, RelationshipKind::DependsOn)
                            .with_line(line_no),
                    );
                }
            }
            "Click" | "Loaded" | "Tapped" | "SelectionChanged" | "TextChanged" => {
                if !val.starts_with('{')
                    && seen_refs.insert((val.to_owned(), RelationshipKind::Calls))
                {
                    out.parsed.add_unresolved(
                        UnresolvedRef::new(&type_id, val, RelationshipKind::Calls)
                            .with_line(line_no),
                    );
                }
            }
            "Command" => {
                if let Some(pos) = val.find("Binding ") {
                    let target = val[pos + "Binding ".len()..]
                        .split([',', '}', ' '])
                        .next()
                        .unwrap_or("")
                        .trim();
                    if !target.is_empty()
                        && seen_refs.insert((target.to_owned(), RelationshipKind::Calls))
                    {
                        out.parsed.add_unresolved(
                            UnresolvedRef::new(&type_id, target, RelationshipKind::Calls)
                                .with_line(line_no),
                        );
                    }
                }
            }
            _ => {}
        }
    }

    for (local, line_no) in rendered_tags {
        if seen_refs.insert((local.to_owned(), RelationshipKind::Renders)) {
            out.parsed.add_unresolved(
                UnresolvedRef::new(&type_id, local, RelationshipKind::Renders).with_line(line_no),
            );
        }
    }
}

/// Azure Bicep UAST-only hook: emits `Cloud("Azure")`, promotes `bicep:resource` declarations
/// to `CloudResource` (+ Azure `Database` / `Topic` stores), and promotes `bicep:module`
/// declarations to `Module` + `DependsOn` unresolved refs.
pub fn apply_bicep_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let mut emitted_azure_cloud = false;
    let cloud_id = ids::symbol_id(ctx.file_path, NodeKind::Cloud, "Azure");

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::TypeDeclaration {
            name, annotations, ..
        } = &node.payload
        {
            let rname = arena.slice_trimmed(*name, src);
            let (sl, el) = node.span.line_range_1based();
            for &aid in arena.children_of(*annotations) {
                let Some(an) = arena.get(aid) else {
                    continue;
                };
                let NodePayload::Annotation {
                    name: aname,
                    arguments,
                } = &an.payload
                else {
                    continue;
                };
                let ann_name = arena.slice_trimmed(*aname, src);
                let arg_str = arena
                    .children_of(*arguments)
                    .first()
                    .and_then(|&tid| arena.get(tid))
                    .map(|tn| tn.span.slice().as_trimmed(src).trim_matches(['\'', '"']))
                    .unwrap_or("");

                if ann_name == "bicep:resource" {
                    if !emitted_azure_cloud {
                        emitted_azure_cloud = true;
                        out.parsed.add_node(
                            ExtractedNode::new(&cloud_id, NodeKind::Cloud, "Azure")
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("bicep")
                                .with_line_range(1, 1),
                        );
                        out.parsed.add_edge(ExtractedEdge::new(
                            &file_id,
                            &cloud_id,
                            RelationshipKind::Contains,
                        ));
                    }

                    let classif =
                        crate::infra::terraform::catalog::classify_azure_arm_resource(arg_str);
                    let res_id = ids::symbol_id(ctx.file_path, NodeKind::CloudResource, rname);
                    out.parsed.add_node(
                        ExtractedNode::new(&res_id, NodeKind::CloudResource, rname)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("bicep")
                            .with_line_range(sl, el)
                            .with_prop("provider", "azure")
                            .with_prop("resource_role", classif.resource_role)
                            .with_prop("resource_type", arg_str),
                    );
                    out.parsed.add_edge(ExtractedEdge::new(
                        &file_id,
                        &res_id,
                        RelationshipKind::Contains,
                    ));

                    use crate::infra::terraform::catalog::InfraCategory;
                    match classif.category {
                        InfraCategory::Database => {
                            let db_id = ids::database_id(
                                classif.db_system.unwrap_or("azure"),
                                rname,
                            );
                            let mut n = ExtractedNode::new(&db_id, NodeKind::Database, rname)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("bicep")
                                .with_line_range(sl, el)
                                .with_prop("provider", "azure")
                                .with_prop("resource_type", arg_str);
                            if let Some(eng) = classif.db_system {
                                n = n.with_prop("engine", eng);
                            }
                            out.parsed.add_node(n);
                            out.parsed.add_edge(ExtractedEdge::new(
                                &res_id,
                                &db_id,
                                RelationshipKind::Contains,
                            ));
                        }
                        InfraCategory::DataSet => {
                            let ds_id = ids::symbol_id(ctx.file_path, NodeKind::DataSet, rname);
                            out.parsed.add_node(
                                ExtractedNode::new(&ds_id, NodeKind::DataSet, rname)
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("bicep")
                                    .with_line_range(sl, el)
                                    .with_prop("provider", "azure")
                                    .with_prop("resource_type", arg_str),
                            );
                            out.parsed.add_edge(ExtractedEdge::new(
                                &res_id,
                                &ds_id,
                                RelationshipKind::Contains,
                            ));
                        }
                        InfraCategory::Table => {
                            let tbl_id = ids::table_id(rname);
                            out.parsed.add_node(
                                ExtractedNode::new(&tbl_id, NodeKind::Table, rname)
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("bicep")
                                    .with_line_range(sl, el)
                                    .with_prop("provider", "azure")
                                    .with_prop("resource_type", arg_str),
                            );
                            out.parsed.add_edge(ExtractedEdge::new(
                                &res_id,
                                &tbl_id,
                                RelationshipKind::Contains,
                            ));
                        }
                        InfraCategory::Topic => {
                            let topic_id = ids::topic_id(
                                classif.broker_engine.unwrap_or("azure"),
                                rname,
                            );
                            out.parsed.add_node(
                                ExtractedNode::new(&topic_id, NodeKind::Topic, rname)
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("bicep")
                                    .with_line_range(sl, el)
                                    .with_prop("provider", "azure")
                                    .with_prop("resource_type", arg_str),
                            );
                            out.parsed.add_edge(ExtractedEdge::new(
                                &res_id,
                                &topic_id,
                                RelationshipKind::Contains,
                            ));
                        }
                        InfraCategory::Endpoint => {
                            let ep_id = ids::symbol_id(ctx.file_path, NodeKind::Endpoint, rname);
                            out.parsed.add_node(
                                ExtractedNode::new(&ep_id, NodeKind::Endpoint, rname)
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("bicep")
                                    .with_line_range(sl, el)
                                    .with_prop("provider", "azure")
                                    .with_prop("resource_type", arg_str),
                            );
                            out.parsed.add_edge(ExtractedEdge::new(
                                &res_id,
                                &ep_id,
                                RelationshipKind::Exposes,
                            ));
                        }
                        InfraCategory::Job => {
                            let job_id = ids::symbol_id(ctx.file_path, NodeKind::Job, rname);
                            out.parsed.add_node(
                                ExtractedNode::new(&job_id, NodeKind::Job, rname)
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("bicep")
                                    .with_line_range(sl, el)
                                    .with_prop("provider", "azure")
                                    .with_prop("resource_type", arg_str),
                            );
                            out.parsed.add_edge(ExtractedEdge::new(
                                &res_id,
                                &job_id,
                                RelationshipKind::Contains,
                            ));
                        }
                        InfraCategory::Policy => {
                            let pol_id = ids::symbol_id(ctx.file_path, NodeKind::Policy, rname);
                            out.parsed.add_node(
                                ExtractedNode::new(&pol_id, NodeKind::Policy, rname)
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("bicep")
                                    .with_line_range(sl, el)
                                    .with_prop("provider", "azure")
                                    .with_prop("resource_type", arg_str),
                            );
                            out.parsed.add_edge(ExtractedEdge::new(
                                &res_id,
                                &pol_id,
                                RelationshipKind::Contains,
                            ));
                        }
                        InfraCategory::CloudResource => {}
                    }
                } else if ann_name == "bicep:module" {
                    let mod_id = ids::symbol_id(ctx.file_path, NodeKind::Module, rname);
                    out.parsed.add_node(
                        ExtractedNode::new(&mod_id, NodeKind::Module, rname)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("bicep")
                            .with_line_range(sl, el)
                            .with_prop("source", arg_str),
                    );
                    out.parsed.add_edge(ExtractedEdge::new(
                        &file_id,
                        &mod_id,
                        RelationshipKind::Contains,
                    ));
                    if !arg_str.is_empty() {
                        out.parsed.add_unresolved(
                            UnresolvedRef::new(&mod_id, arg_str, RelationshipKind::DependsOn)
                                .with_line(sl),
                        );
                    }
                }
            }
        }
        true
    });
}

/// VB.NET UAST-only hook: extracts `<HttpGet/HttpPost/...>` attributes as `Endpoint` nodes
/// and outbound `http(s)://` URL literals as `ExternalService` nodes.
pub fn apply_vbnet_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let project_name = ctx.project_name.unwrap_or("default");
    let is_designer_file = ctx.file_path.to_ascii_lowercase().ends_with(".designer.vb");
    let has_http_client_ctx = !is_designer_file
        && (out.imports.iter().any(|i| {
            let low = i.to_ascii_lowercase();
            low.starts_with("system.net") || low.starts_with("restsharp") || low.starts_with("flurl")
        }) || src.contains("HttpClient")
            || src.contains("WebClient")
            || src.contains("WebRequest")
            || src.contains("RestClient"));

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let (line_no, _) = node.span.start_pos_1based();
        match &node.payload {
            NodePayload::Annotation { name, arguments } => {
                let aname = arena.slice_trimmed(*name, src);
                let verb = match aname.to_ascii_lowercase().as_str() {
                    "httpget" | "httpgetattribute" => Some("GET"),
                    "httppost" | "httppostattribute" => Some("POST"),
                    "httpput" | "httpputattribute" => Some("PUT"),
                    "httpdelete" | "httpdeleteattribute" => Some("DELETE"),
                    "httppatch" | "httppatchattribute" => Some("PATCH"),
                    _ => None,
                };
                if let Some(http_verb) = verb
                    && let Some(route) = find_first_string_in_range(arena, *arguments, src)
                {
                    let norm = normalize_http_route("", route);
                    let ep_id = ids::endpoint_id(project_name, http_verb, &norm);
                    out.parsed.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{http_verb} {norm}"))
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("vbnet")
                            .with_line_range(line_no, line_no)
                            .with_prop("http_method", http_verb)
                            .with_prop("route", norm.as_str()),
                    );
                    out.parsed.add_edge(ExtractedEdge::new(
                        &file_id,
                        &ep_id,
                        RelationshipKind::Exposes,
                    ));
                }
            }
            NodePayload::LiteralExpression { value, .. } if has_http_client_ctx => {
                let v = arena.slice_trimmed(*value, src).trim_matches('"');
                if let Some(uri) = crate::uri::parse_uri(v)
                    && uri.is_remote_rpc_endpoint()
                {
                    let svc = match uri.port {
                        Some(p) => format!("{}:{p}", uri.host),
                        None => uri.host.to_owned(),
                    };
                    crate::emit_external_service_call(
                        &mut out.parsed,
                        ctx.file_path,
                        &file_id,
                        &svc,
                        "HTTP",
                        v,
                        line_no,
                    );
                }
            }
            _ => {}
        }
        true
    });
}

/// F# UAST-only hook: extracts `[<EntryPoint>]` functions, Giraffe/Saturn `route` endpoints,
/// and outbound `http(s)://` URL literals.
pub fn apply_fsharp_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let project_name = ctx.project_name.unwrap_or("default");

    let mut pending_entry_point = false;

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let (line_no, _) = node.span.start_pos_1based();
        match &node.payload {
            NodePayload::Annotation { name, .. } => {
                if arena
                    .slice_trimmed(*name, src)
                    .eq_ignore_ascii_case("EntryPoint")
                {
                    pending_entry_point = true;
                }
            }
            NodePayload::FunctionDeclaration {
                name, annotations, ..
            } => {
                let fname = arena.slice_trimmed(*name, src);
                let is_entry = pending_entry_point
                    || arena.children_of(*annotations).iter().any(|&aid| {
                        arena.get(aid).is_some_and(|an| {
                            if let NodePayload::Annotation { name: aname, .. } = &an.payload {
                                arena
                                    .slice_trimmed(*aname, src)
                                    .eq_ignore_ascii_case("EntryPoint")
                            } else {
                                false
                            }
                        })
                    });
                if is_entry && !fname.is_empty() {
                    pending_entry_point = false;
                    let ep_id = ids::symbol_id(ctx.file_path, NodeKind::EntryPoint, fname);
                    out.parsed.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::EntryPoint, fname)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("fsharp")
                            .with_line_range(line_no, line_no),
                    );
                    out.parsed.add_edge(ExtractedEdge::new(
                        &file_id,
                        &ep_id,
                        RelationshipKind::Contains,
                    ));
                }
            }
            NodePayload::CallExpression {
                method, arguments, ..
            } => {
                let m = arena.slice_trimmed(*method, src);
                let verb = match m {
                    "route" | "routef" | "routeCi" | "subRoute" => Some("ANY"),
                    "GET" | "get" => Some("GET"),
                    "POST" | "post" => Some("POST"),
                    "PUT" | "put" => Some("PUT"),
                    "DELETE" | "delete" => Some("DELETE"),
                    _ => None,
                };
                if let Some(http_verb) = verb
                    && let Some(route) = find_first_string_in_range(arena, *arguments, src)
                    && route.starts_with('/')
                {
                    let norm = normalize_http_route("", route);
                    let ep_id = ids::endpoint_id(project_name, http_verb, &norm);
                    out.parsed.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{http_verb} {norm}"))
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("fsharp")
                            .with_line_range(line_no, line_no)
                            .with_prop("http_method", http_verb)
                            .with_prop("route", norm.as_str()),
                    );
                    out.parsed.add_edge(ExtractedEdge::new(
                        &file_id,
                        &ep_id,
                        RelationshipKind::Exposes,
                    ));
                }
            }
            NodePayload::LiteralExpression { value, .. } => {
                let v = arena.slice_trimmed(*value, src).trim_matches('"');
                if let Some(uri) = crate::uri::parse_uri(v)
                    && uri.is_remote_rpc_endpoint()
                {
                    let svc = match uri.port {
                        Some(p) => format!("{}:{p}", uri.host),
                        None => uri.host.to_owned(),
                    };
                    crate::emit_external_service_call(
                        &mut out.parsed,
                        ctx.file_path,
                        &file_id,
                        &svc,
                        "HTTP",
                        v,
                        line_no,
                    );
                }
            }
            _ => {}
        }
        true
    });
}

fn find_first_string_in_range<'a>(
    arena: &'a UastArena,
    range: ce_uast::NodeRange,
    src: &'a str,
) -> Option<&'a str> {
    let mut found = None;
    for &cid in arena.children_of(range) {
        arena.walk_preorder_pruning(cid, |id| {
            if found.is_some() {
                return false;
            }
            if let Some(n) = arena.get(id)
                && let NodePayload::LiteralExpression { value, .. } = &n.payload
            {
                let v = arena.slice_trimmed(*value, src).trim_matches(['"', '\'']);
                if !v.is_empty() {
                    found = Some(v);
                    return false;
                }
            }
            true
        });
        if found.is_some() {
            break;
        }
    }
    found
}

fn collect_xaml_kv<'a>(
    arena: &UastArena,
    id: NodeId,
    src: &'a str,
    x_class: &mut Option<&'a str>,
    out: &mut Vec<(&'a str, &'a str, u32)>,
) {
    let Some(node) = arena.get(id) else {
        return;
    };
    let NodePayload::KeyValueExpression { key, value } = &node.payload else {
        return;
    };
    let k = key.as_trimmed(src);
    let Some(val_id) = value else {
        return;
    };
    let Some(val_node) = arena.get(*val_id) else {
        return;
    };
    let v = val_node.span.slice().as_trimmed(src);
    if v.is_empty() {
        return;
    }
    let (line_no, _) = node.span.start_pos_1based();
    if k == "x:Class" && x_class.is_none() {
        *x_class = Some(v);
    }
    out.push((k, v, line_no));
}

fn component_name_from_path(rel_path: &str) -> String {
    let fname = rel_path.rsplit(['/', '\\']).next().unwrap_or(rel_path);
    fname.split('.').next().unwrap_or(fname).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ce_uast::{
        CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, LiteralSyntaxKind,
        ParameterPassingMode, SourceSlice, SyntaxModifiers, TextSpan, TypeRefKind, TypeSyntaxKind,
    };

    fn span_for(src: &str, needle: &str, line0: u32) -> TextSpan {
        let start = src.find(needle).expect("needle in src") as u32;
        TextSpan {
            start_byte: start,
            end_byte: start + needle.len() as u32,
            start_line: line0,
            start_col: 0,
            end_line: line0,
            end_col: needle.len() as u32,
        }
    }

    fn slice_for(src: &str, needle: &str) -> SourceSlice {
        let start = src.find(needle).expect("needle in src");
        SourceSlice::new(start, start + needle.len())
    }

    #[test]
    fn captures_aspnet_authorize_policy_and_roles() {
        let src = concat!(
            "[Authorize(Policy = \"AdminOnly\")]\n",
            "public class OrdersController {\n",
            "    [Authorize(Roles = \"Manager,Auditor\")]\n",
            "    public void DeleteOrder() {}\n",
            "}\n",
        );

        let mut arena = UastArena::with_capacity(32);

        let pol_lit = arena.alloc(
            span_for(src, "\"AdminOnly\"", 0),
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: slice_for(src, "\"AdminOnly\""),
            },
        );
        let pol_arg = arena.alloc(
            span_for(src, "Policy = \"AdminOnly\"", 0),
            NodePayload::Argument {
                name: slice_for(src, "Policy"),
                expression: Some(pol_lit),
            },
        );
        let pol_args = arena.push_children(&[pol_arg]);
        let cls_auth = arena.alloc(
            span_for(src, "Authorize(Policy = \"AdminOnly\")", 0),
            NodePayload::Annotation {
                name: slice_for(src, "Authorize"),
                arguments: pol_args,
            },
        );

        let role_lit = arena.alloc(
            span_for(src, "\"Manager,Auditor\"", 2),
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: slice_for(src, "\"Manager,Auditor\""),
            },
        );
        let role_arg = arena.alloc(
            span_for(src, "Roles = \"Manager,Auditor\"", 2),
            NodePayload::Argument {
                name: slice_for(src, "Roles"),
                expression: Some(role_lit),
            },
        );
        let role_args = arena.push_children(&[role_arg]);
        let meth_auth = arena.alloc(
            span_for(src, "Authorize(Roles = \"Manager,Auditor\")", 2),
            NodePayload::Annotation {
                name: slice_for(src, "Authorize"),
                arguments: role_args,
            },
        );

        let meth_anns = arena.push_children(&[meth_auth]);
        let delete_fn = arena.alloc(
            span_for(src, "public void DeleteOrder() {}", 3),
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Method,
                name: slice_for(src, "DeleteOrder"),
                receiver_type: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations: meth_anns,
                parameters: NodeRange::EMPTY,
                return_type: None,
                body: None,
            },
        );

        let cls_anns = arena.push_children(&[cls_auth]);
        let cls_members = arena.push_children(&[delete_fn]);
        let cls = arena.alloc(
            span_for(src, "public class OrdersController", 1),
            NodePayload::TypeDeclaration {
                kind: TypeSyntaxKind::Class,
                name: slice_for(src, "OrdersController"),
                modifiers: SyntaxModifiers::PUBLIC,
                annotations: cls_anns,
                base_types: NodeRange::EMPTY,
                members: cls_members,
            },
        );
        let kids = arena.push_children(&[cls]);
        let root = arena.alloc(TextSpan::EMPTY, NodePayload::Document { children: kids });

        let ctx = SemanticFileContext::new("Controllers/OrdersController.cs", src);
        let mut out = UastExtractOutput {
            parsed: crate::ParsedFile::new("Controllers/OrdersController.cs", "csharp"),
            imports: Vec::new(),
            semantics: crate::FileSemantics::default(),
            is_test: false,
            file_namespace: None,
            first_top_level_stmt_line: None,
        };

        apply_csharp_uast_semantics(&arena, root, &ctx, &mut out);

        let policies: Vec<&str> = out
            .parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Policy)
            .map(|n| n.name.as_str())
            .collect();
        assert!(policies.contains(&"AdminOnly"), "policies={policies:?}");
        assert!(policies.contains(&"Manager"), "policies={policies:?}");
        assert!(policies.contains(&"Auditor"), "policies={policies:?}");
        assert_eq!(
            out.parsed
                .edges
                .iter()
                .filter(|e| e.kind == RelationshipKind::GuardedBy)
                .count(),
            3
        );
    }

    #[test]
    fn composes_minimal_api_map_group_routes_and_nested_groups() {
        let src = concat!(
            "var g = app.MapGroup(\"/api/v1\");\n",
            "g.MapGet(\"/orders\", GetOrders);\n",
        );
        let mut arena = UastArena::with_capacity(24);

        let g_lit = arena.alloc(
            span_for(src, "\"/api/v1\"", 0),
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: slice_for(src, "\"/api/v1\""),
            },
        );
        let g_arg = arena.alloc(
            span_for(src, "\"/api/v1\"", 0),
            NodePayload::Argument {
                name: SourceSlice::EMPTY,
                expression: Some(g_lit),
            },
        );
        let g_args = arena.push_children(&[g_arg]);
        let app_ident = arena.alloc(
            span_for(src, "app", 0),
            NodePayload::IdentifierExpression {
                name: slice_for(src, "app"),
                role: ce_uast::IdentifierRole::Symbol,
            },
        );
        let g_callee = arena.alloc(
            span_for(src, "app.MapGroup", 0),
            NodePayload::MemberAccessExpression {
                object: Some(app_ident),
                member: slice_for(src, "MapGroup"),
            },
        );
        let g_call = arena.alloc(
            span_for(src, "app.MapGroup(\"/api/v1\")", 0),
            NodePayload::CallExpression {
                kind: CallSyntaxKind::Method,
                semantics: CallValueSemantics::None,
                callee: Some(g_callee),
                receiver: slice_for(src, "app"),
                method: slice_for(src, "MapGroup"),
                arguments: g_args,
            },
        );
        let g_var = arena.alloc(
            span_for(src, "var g = app.MapGroup(\"/api/v1\");", 0),
            NodePayload::VariableDeclaration {
                name: slice_for(src, "g"),
                modifiers: SyntaxModifiers::NONE,
                is_global: false,
                type_ref: None,
                initializer: Some(g_call),
            },
        );

        let ord_lit = arena.alloc(
            span_for(src, "\"/orders\"", 1),
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: slice_for(src, "\"/orders\""),
            },
        );
        let ord_a0 = arena.alloc(
            span_for(src, "\"/orders\"", 1),
            NodePayload::Argument {
                name: SourceSlice::EMPTY,
                expression: Some(ord_lit),
            },
        );
        let handler_ident = arena.alloc(
            span_for(src, "GetOrders", 1),
            NodePayload::IdentifierExpression {
                name: slice_for(src, "GetOrders"),
                role: ce_uast::IdentifierRole::Symbol,
            },
        );
        let ord_a1 = arena.alloc(
            span_for(src, "GetOrders", 1),
            NodePayload::Argument {
                name: SourceSlice::EMPTY,
                expression: Some(handler_ident),
            },
        );
        let ord_args = arena.push_children(&[ord_a0, ord_a1]);
        let g_pos = src.find("g.MapGet").expect("g.MapGet present in fixture");
        let g_ident = arena.alloc(
            span_for(src, "g.MapGet", 1),
            NodePayload::IdentifierExpression {
                name: SourceSlice::new(g_pos, g_pos + 1),
                role: ce_uast::IdentifierRole::Symbol,
            },
        );
        let mapget_callee = arena.alloc(
            span_for(src, "g.MapGet", 1),
            NodePayload::MemberAccessExpression {
                object: Some(g_ident),
                member: slice_for(src, "MapGet"),
            },
        );
        let mapget_call = arena.alloc(
            span_for(src, "g.MapGet(\"/orders\", GetOrders)", 1),
            NodePayload::CallExpression {
                kind: CallSyntaxKind::Method,
                semantics: CallValueSemantics::None,
                callee: Some(mapget_callee),
                receiver: SourceSlice::new(g_pos, g_pos + 1),
                method: slice_for(src, "MapGet"),
                arguments: ord_args,
            },
        );

        let kids = arena.push_children(&[g_var, mapget_call]);
        let root = arena.alloc(TextSpan::EMPTY, NodePayload::Document { children: kids });

        let mut ctx = SemanticFileContext::new("Program.cs", src);
        ctx.project_name = Some("OrdersApi");
        let mut out = UastExtractOutput {
            parsed: crate::ParsedFile::new("Program.cs", "csharp"),
            imports: Vec::new(),
            semantics: crate::FileSemantics::default(),
            is_test: false,
            file_namespace: None,
            first_top_level_stmt_line: None,
        };

        apply_csharp_uast_semantics(&arena, root, &ctx, &mut out);

        assert!(
            out.parsed
                .nodes
                .iter()
                .any(|n| n.kind == NodeKind::Endpoint && n.name == "GET:/api/v1/orders"),
            "expected GET:/api/v1/orders, got {:?}",
            out.parsed.nodes
        );
        assert!(out.parsed.unresolved_refs.iter().any(|r| {
            r.kind == RelationshipKind::Triggers && r.target_name == "GetOrders"
        }));
    }

    #[test]
    fn captures_ef_core_fluent_to_table_in_entity_configuration() {
        let src = concat!(
            "public class Order {}\n",
            "public class OrderConfig : IEntityTypeConfiguration<Order> {\n",
            "    public void Configure(EntityTypeBuilder<Order> builder) {\n",
            "        builder.ToTable(\"orders\", \"sales\");\n",
            "    }\n",
            "}\n",
        );

        let mut arena = UastArena::with_capacity(32);

        let order_cls = arena.alloc(
            span_for(src, "public class Order {}", 0),
            NodePayload::TypeDeclaration {
                kind: TypeSyntaxKind::Class,
                name: slice_for(src, "Order"),
                modifiers: SyntaxModifiers::PUBLIC,
                annotations: NodeRange::EMPTY,
                base_types: NodeRange::EMPTY,
                members: NodeRange::EMPTY,
            },
        );

        let t_lit = arena.alloc(
            span_for(src, "\"orders\"", 3),
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: slice_for(src, "\"orders\""),
            },
        );
        let t_a0 = arena.alloc(
            span_for(src, "\"orders\"", 3),
            NodePayload::Argument {
                name: SourceSlice::EMPTY,
                expression: Some(t_lit),
            },
        );
        let s_lit = arena.alloc(
            span_for(src, "\"sales\"", 3),
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: slice_for(src, "\"sales\""),
            },
        );
        let t_a1 = arena.alloc(
            span_for(src, "\"sales\"", 3),
            NodePayload::Argument {
                name: SourceSlice::EMPTY,
                expression: Some(s_lit),
            },
        );
        let to_table_args = arena.push_children(&[t_a0, t_a1]);
        let to_table_call = arena.alloc(
            span_for(src, "builder.ToTable(\"orders\", \"sales\")", 3),
            NodePayload::CallExpression {
                kind: CallSyntaxKind::Method,
                semantics: CallValueSemantics::None,
                callee: None,
                receiver: slice_for(src, "builder"),
                method: slice_for(src, "ToTable"),
                arguments: to_table_args,
            },
        );
        let body_stmts = arena.push_children(&[to_table_call]);
        let body = arena.alloc(
            span_for(src, "builder.ToTable(\"orders\", \"sales\");", 3),
            NodePayload::BlockStatement {
                statements: body_stmts,
                has_comment: false,
            },
        );

        let param_tr = arena.alloc(
            span_for(src, "EntityTypeBuilder<Order>", 2),
            NodePayload::TypeReference {
                kind: TypeRefKind::Named,
                name: slice_for(src, "EntityTypeBuilder<Order>"),
                type_args: NodeRange::EMPTY,
            },
        );
        let param = arena.alloc(
            span_for(src, "EntityTypeBuilder<Order> builder", 2),
            NodePayload::ParameterDeclaration {
                name: slice_for(src, "builder"),
                modifiers: SyntaxModifiers::NONE,
                passing_mode: ParameterPassingMode::Value,
                type_ref: Some(param_tr),
                default_value: None,
                pattern: None,
                annotations: NodeRange::EMPTY,
            },
        );
        let params = arena.push_children(&[param]);
        let cfg_fn = arena.alloc(
            span_for(src, "public void Configure", 2),
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Method,
                name: slice_for(src, "Configure"),
                receiver_type: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations: NodeRange::EMPTY,
                parameters: params,
                return_type: None,
                body: Some(body),
            },
        );

        let base_tr = arena.alloc(
            span_for(src, "IEntityTypeConfiguration<Order>", 1),
            NodePayload::TypeReference {
                kind: TypeRefKind::Named,
                name: slice_for(src, "IEntityTypeConfiguration<Order>"),
                type_args: NodeRange::EMPTY,
            },
        );
        let base_clause = arena.alloc(
            span_for(src, "IEntityTypeConfiguration<Order>", 1),
            NodePayload::BaseTypeClause {
                type_ref: base_tr,
                is_interface: true,
            },
        );
        let bases = arena.push_children(&[base_clause]);
        let cfg_members = arena.push_children(&[cfg_fn]);
        let cfg_cls = arena.alloc(
            span_for(src, "public class OrderConfig", 1),
            NodePayload::TypeDeclaration {
                kind: TypeSyntaxKind::Class,
                name: slice_for(src, "OrderConfig"),
                modifiers: SyntaxModifiers::PUBLIC,
                annotations: NodeRange::EMPTY,
                base_types: bases,
                members: cfg_members,
            },
        );

        let kids = arena.push_children(&[order_cls, cfg_cls]);
        let root = arena.alloc(TextSpan::EMPTY, NodePayload::Document { children: kids });

        let ctx = SemanticFileContext::new("Data/OrderConfig.cs", src);
        let mut out = UastExtractOutput {
            parsed: crate::ParsedFile::new("Data/OrderConfig.cs", "csharp"),
            imports: Vec::new(),
            semantics: crate::FileSemantics::default(),
            is_test: false,
            file_namespace: None,
            first_top_level_stmt_line: None,
        };

        apply_csharp_uast_semantics(&arena, root, &ctx, &mut out);

        let tbl = out
            .parsed
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Table && n.name == "orders")
            .expect("orders Table node");
        assert_eq!(tbl.prop("schema"), Some(&json!("sales")));
        assert_eq!(tbl.prop("entity_type"), Some(&json!("Order")));

        let order_id = ids::type_id("Data/OrderConfig.cs", "Order");
        assert!(
            out.parsed.edges.iter().any(|e| {
                e.from_id == order_id
                    && e.to_id == tbl.id
                    && e.kind == RelationshipKind::PersistedIn
            }),
            "expected Order -[:PersistedIn]-> orders edge, got {:?}",
            out.parsed.edges
        );
    }

    #[test]
    fn validates_ef_schema_names_grpc_names_and_dapper_sql_ops() {
        assert!(is_valid_ef_schema_name("ordering"));
        assert!(is_valid_ef_schema_name("public"));
        assert!(is_valid_ef_schema_name("analytics"));
        assert!(!is_valid_ef_schema_name("festivalDescriptionSchema"));
        assert!(!is_valid_ef_schema_name("SchemaName"));
        assert!(!is_valid_ef_schema_name("DefaultSchemaName"));
        assert!(!is_valid_ef_schema_name("SELECT * FROM users"));
        assert!(!is_valid_ef_schema_name("a; DROP TABLE users;"));
        assert!(!is_valid_ef_schema_name("table"));

        assert_eq!(grpc_client_service_name("GrpcBasketClient", false).as_deref(), Some("basket"));
        assert_eq!(grpc_client_service_name("Basket.BasketClient", false).as_deref(), Some("basket"));
        assert_eq!(grpc_client_service_name("HttpClient", true), None);
        assert_eq!(grpc_client_service_name("AmazonDynamoDBClient", false), None);
        assert_eq!(grpc_client_service_name("AppendBlobClient", false), None);
        assert_eq!(grpc_client_service_name("ISchemaRegistryClient", true), None);

        let ops: Vec<(String, bool)> = crate::sql::extract_sql_table_ops(
            "INSERT INTO [OrderReadAudit] ([OrderId]) VALUES (@OrderId)",
        )
        .into_iter()
        .map(|o| (o.table_name, o.is_write))
        .collect();
        assert_eq!(ops, vec![("OrderReadAudit".to_owned(), true)]);
        let reads: Vec<(String, bool)> = crate::sql::extract_sql_table_ops(
            "SELECT [Id] FROM [Orders] WHERE [Id] = @OrderId",
        )
        .into_iter()
        .map(|o| (o.table_name, o.is_write))
        .collect();
        assert_eq!(reads, vec![("Orders".to_owned(), false)]);
        let deletes: Vec<(String, bool)> =
            crate::sql::extract_sql_table_ops("DELETE FROM [Orders] WHERE [Id] = @OrderId")
                .into_iter()
                .map(|o| (o.table_name, o.is_write))
                .collect();
        assert_eq!(deletes, vec![("Orders".to_owned(), true)]);
    }

    #[test]
    fn composes_map_group_with_string_empty_and_stamps_test_framework() {
        let src = concat!(
            "var group = app.MapGroup(\"/directives\");\n",
            "group.MapGet(string.Empty, DirectivesHandlers.GetAll);\n",
        );
        let mut arena = UastArena::with_capacity(16);
        let g_ident = arena.alloc(
            span_for(src, "group", 0),
            NodePayload::IdentifierExpression {
                name: slice_for(src, "group"),
                role: ce_uast::IdentifierRole::Symbol,
            },
        );
        let se_arg = arena.alloc(
            span_for(src, "string.Empty", 1),
            NodePayload::IdentifierExpression {
                name: slice_for(src, "string.Empty"),
                role: ce_uast::IdentifierRole::Symbol,
            },
        );
        let mg_callee = arena.alloc(
            span_for(src, "app.MapGroup", 0),
            NodePayload::MemberAccessExpression {
                object: None,
                member: slice_for(src, "MapGroup"),
            },
        );
        let mg_lit = arena.alloc(
            span_for(src, "\"/directives\"", 0),
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: slice_for(src, "\"/directives\""),
            },
        );
        let mg_args = arena.push_children(&[mg_lit]);
        let mg_call = arena.alloc(
            span_for(src, "app.MapGroup(\"/directives\")", 0),
            NodePayload::CallExpression {
                kind: ce_uast::CallSyntaxKind::Method,
                callee: Some(mg_callee),
                receiver: slice_for(src, "app"),
                method: slice_for(src, "MapGroup"),
                arguments: mg_args,
                semantics: ce_uast::CallValueSemantics::None,
            },
        );
        let g_var = arena.alloc(
            span_for(src, "var group = app.MapGroup(\"/directives\");", 0),
            NodePayload::VariableDeclaration {
                name: slice_for(src, "group"),
                modifiers: ce_uast::SyntaxModifiers::NONE,
                is_global: false,
                type_ref: None,
                initializer: Some(mg_call),
            },
        );
        let get_callee = arena.alloc(
            span_for(src, "group.MapGet", 1),
            NodePayload::MemberAccessExpression {
                object: Some(g_ident),
                member: slice_for(src, "MapGet"),
            },
        );
        let get_args = arena.push_children(&[se_arg]);
        let get_call = arena.alloc(
            span_for(src, "group.MapGet(string.Empty, DirectivesHandlers.GetAll)", 1),
            NodePayload::CallExpression {
                kind: ce_uast::CallSyntaxKind::Method,
                callee: Some(get_callee),
                receiver: slice_for(src, "group"),
                method: slice_for(src, "MapGet"),
                arguments: get_args,
                semantics: ce_uast::CallValueSemantics::None,
            },
        );
        let kids = arena.push_children(&[g_var, get_call]);
        let root = arena.alloc(TextSpan::EMPTY, NodePayload::Document { children: kids });
        let ctx = SemanticFileContext::new("Directives.cs", src);
        let mut out = UastExtractOutput {
            parsed: crate::ParsedFile::new("Directives.cs", "csharp"),
            imports: Vec::new(),
            semantics: crate::FileSemantics::default(),
            is_test: false,
            file_namespace: None,
            first_top_level_stmt_line: None,
        };
        apply_csharp_uast_semantics(&arena, root, &ctx, &mut out);
        assert!(
            out.parsed
                .nodes
                .iter()
                .any(|n| n.kind == NodeKind::Endpoint && n.name == "GET:/directives"),
            "expected GET:/directives, got {:?}",
            out.parsed.nodes
        );

        // Also verify test_framework stamping
        let tsrc = "[Fact]\npublic void Test_Pay() {}\n";
        let mut t_arena = UastArena::with_capacity(8);
        let fact_ann = t_arena.alloc(
            span_for(tsrc, "Fact", 0),
            NodePayload::Annotation {
                name: slice_for(tsrc, "Fact"),
                arguments: NodeRange::EMPTY,
            },
        );
        let t_anns = t_arena.push_children(&[fact_ann]);
        let t_fn = t_arena.alloc(
            span_for(tsrc, "public void Test_Pay() {}", 1),
            NodePayload::FunctionDeclaration {
                kind: ce_uast::FunctionSyntaxKind::Method,
                name: slice_for(tsrc, "Test_Pay"),
                receiver_type: SourceSlice::EMPTY,
                modifiers: ce_uast::SyntaxModifiers::PUBLIC,
                annotations: t_anns,
                parameters: NodeRange::EMPTY,
                return_type: None,
                body: None,
            },
        );
        let t_kids = t_arena.push_children(&[t_fn]);
        let t_root = t_arena.alloc(TextSpan::EMPTY, NodePayload::Document { children: t_kids });
        let t_ctx = SemanticFileContext::new("PayTests.cs", tsrc);
        let mut t_out = UastExtractOutput {
            parsed: crate::ParsedFile::new("PayTests.cs", "csharp"),
            imports: Vec::new(),
            semantics: crate::FileSemantics::default(),
            is_test: true,
            file_namespace: None,
            first_top_level_stmt_line: None,
        };
        t_out.parsed.add_node(
            ExtractedNode::new(ids::function_id("PayTests.cs", "Test_Pay"), NodeKind::Function, "Test_Pay")
                .with_line_range(2, 2)
                .with_prop("is_test", json!(true)),
        );
        apply_csharp_uast_semantics(&t_arena, t_root, &t_ctx, &mut t_out);
        let fnode = t_out
            .parsed
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Function && n.name == "Test_Pay")
            .expect("Test_Pay node present");
        assert_eq!(fnode.prop("test_framework"), Some(&json!("xunit")));
    }
}
