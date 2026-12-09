//! Strictly bounded UAST-only `.NET` semantic hooks (`ce-semantics/src/dotnet/hooks.rs`).
//!
//! Operates exclusively on `&UastArena` and `&mut UastExtractOutput` — zero `tree-sitter`.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::{NodeId, NodePayload, NodeRange, UastArena};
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
        let main_methods: Vec<(String, u32, u32)> = out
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
        let ep_proj_key = ctx.project_name.or(ctx.project_id).unwrap_or("default");
        for (fn_id, sl, el) in main_methods {
            let ep_id = ids::entrypoint_id(ep_proj_key, "main-method", "Main");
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
        apply_csharp_ef_core_to_table(arena, root, ctx, &file_id, out, &mut seen_nodes);
    }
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

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let (target_id, annotations) = match &node.payload {
            NodePayload::TypeDeclaration {
                name, annotations, ..
            } if !annotations.is_empty() => {
                let tname = arena.slice_trimmed(*name, src);
                if tname.is_empty() {
                    return true;
                }
                let tid = type_ids
                    .get(tname)
                    .cloned()
                    .unwrap_or_else(|| ids::type_id(ctx.file_path, tname));
                (tid, *annotations)
            }
            NodePayload::FunctionDeclaration {
                name, annotations, ..
            } if !annotations.is_empty() => {
                let fname = arena.slice_trimmed(*name, src);
                if fname.is_empty() {
                    return true;
                }
                let (sl, _) = node.span.start_pos_1based();
                let fid = fn_ids
                    .get(&(fname, sl))
                    .cloned()
                    .unwrap_or_else(|| ids::function_id(ctx.file_path, fname));
                (fid, *annotations)
            }
            _ => return true,
        };

        for &ann_id in arena.children_of(annotations) {
            let Some(ann) = arena.get(ann_id) else {
                continue;
            };
            let NodePayload::Annotation { name, arguments } = &ann.payload else {
                continue;
            };
            let raw_name = arena.slice_trimmed(*name, src);
            let short = raw_name.rsplit('.').next().unwrap_or(raw_name).trim();
            if !matches!(short, "Authorize" | "AuthorizeAttribute") {
                continue;
            }
            let (line, _) = ann.span.start_pos_1based();
            let line = line.max(1);
            let mut emitted_any = false;

            for &arg_id in arena.children_of(*arguments) {
                let Some((arg_key, arg_val)) = extract_csharp_named_or_pos_string(arena, arg_id, src)
                else {
                    continue;
                };
                match arg_key.to_ascii_lowercase().as_str() {
                    "roles" => {
                        for role in arg_val.split(',').map(str::trim).filter(|r| !r.is_empty()) {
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
        true
    });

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

    // 2. Collect chained `.RequireAuthorization("Policy")` attached to Minimal API endpoint calls.
    let mut call_auth_policies: FxHashMap<NodeId, Vec<(String, u32)>> = FxHashMap::default();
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
            && let Some(target_call) = find_inner_map_endpoint_call(arena, *callee, src)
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
            call_auth_policies
                .entry(target_call)
                .or_default()
                .extend(pols);
        }
        true
    });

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

        let Some(raw_route) = first_csharp_string_arg(arena, *arguments, src) else {
            return true;
        };

        let chained_pols = call_auth_policies.get(&id);
        let Some(prefix) = group_prefix else {
            // Even without MapGroup, wire chained `.RequireAuthorization("Policy")` to this endpoint!
            if let Some(pols) = chained_pols {
                let norm = normalize_http_route("", &raw_route);
                let ep_id = ids::endpoint_id(project_key, http_method, &norm);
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
            return true;
        };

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
            if m == "Entity"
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
        } else if idx == 1 && kname.is_empty() {
            if let Some(eid) = expr_opt
                && let Some(s) = extract_csharp_string_literal(arena, eid, src)
                && !s.is_empty()
            {
                schema = Some(s);
            }
        }
    }

    (table_name, schema)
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

                    let res_id = ids::symbol_id(ctx.file_path, NodeKind::CloudResource, rname);
                    out.parsed.add_node(
                        ExtractedNode::new(&res_id, NodeKind::CloudResource, rname)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("bicep")
                            .with_line_range(sl, el)
                            .with_prop("provider", "azure")
                            .with_prop("resource_type", arg_str),
                    );
                    out.parsed.add_edge(ExtractedEdge::new(
                        &file_id,
                        &res_id,
                        RelationshipKind::Contains,
                    ));

                    let low = arg_str.to_ascii_lowercase();
                    if low.contains("dbforpostgresql")
                        || low.contains("dbformysql")
                        || low.contains("sql/servers")
                        || low.contains("documentdb")
                        || low.contains("cache/redis")
                    {
                        let db_id = ids::database_id("azure", rname);
                        out.parsed.add_node(
                            ExtractedNode::new(&db_id, NodeKind::Database, rname)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("bicep")
                                .with_line_range(sl, el)
                                .with_prop("resource_type", arg_str),
                        );
                        out.parsed.add_edge(ExtractedEdge::new(
                            &res_id,
                            &db_id,
                            RelationshipKind::Contains,
                        ));
                    } else if low.contains("servicebus")
                        || low.contains("eventhub")
                        || low.contains("eventgrid")
                    {
                        let topic_id = ids::topic_id("azure", rname);
                        out.parsed.add_node(
                            ExtractedNode::new(&topic_id, NodeKind::Topic, rname)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("bicep")
                                .with_line_range(sl, el)
                                .with_prop("resource_type", arg_str),
                        );
                        out.parsed.add_edge(ExtractedEdge::new(
                            &res_id,
                            &topic_id,
                            RelationshipKind::Contains,
                        ));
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
        let g_pos = src.find("g.MapGet").unwrap();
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
}
