//! Bounded UAST-only `.NET` semantic enhancements (`ce-semantics/src/dotnet/enhancements.rs`).
//!
//! Operates exclusively on `&UastArena` and `&mut UastExtractOutput` — zero `tree-sitter`.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::{CallSyntaxKind, LiteralSyntaxKind, NodeId, NodePayload, UastArena};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;

use crate::{
    ExtractedEdge, ExtractedNode, SemanticFileContext, UastExtractOutput, emit_external_service_call,
    ids,
};

pub fn apply_csharp_uast_enhancements<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();

    apply_member_attributes(arena, root, src, out);
    apply_generic_di_var_bindings(arena, root, src, out);
    apply_generic_param_type_uses(arena, root, src, out);

    if out.is_test {
        return;
    }

    apply_signalr_maphub_names(arena, root, ctx, &file_id, out);
    apply_restsharp_and_flurl(arena, root, ctx, &file_id, out);
    apply_httpclient_resolution_and_cleanup(arena, root, ctx, &file_id, out);
    apply_efcore_provider_db(ctx, &file_id, out);
    apply_csharp_library_expansion_enhancements(arena, root, ctx, &file_id, out);
}

fn apply_generic_param_type_uses<'a>(
    arena: &UastArena,
    root: NodeId,
    src: &'a str,
    out: &mut UastExtractOutput<'a>,
) {
    let mut fn_id_by_name_line: FxHashMap<(String, u32), String> = FxHashMap::default();
    for m in &out.semantics.methods {
        if !m.method_name.is_empty() && !m.method_id.is_empty() {
            fn_id_by_name_line.insert((m.method_name.to_owned(), m.line), m.method_id.clone());
        }
    }
    for n in &out.parsed.nodes {
        if n.kind == NodeKind::Function
            && let Some(sl) = n.prop("start_line").and_then(|v| v.as_u64())
        {
            fn_id_by_name_line
                .entry((n.name.clone(), sl as u32))
                .or_insert_with(|| n.id.clone());
        }
    }

    fn collect_type_names(arena: &UastArena, tr_id: NodeId, src: &str, out_names: &mut Vec<String>) {
        let Some(node) = arena.get(tr_id) else {
            return;
        };
        if let NodePayload::TypeReference { name, type_args, .. } = &node.payload {
            let full = node.span.slice().as_trimmed(src);
            // Push inner generic arg names parsed from raw slice if `type_args` empty
            if let Some(lt) = full.find('<')
                && let Some(gt) = full.rfind('>')
                && gt > lt
            {
                for part in full[lt + 1..gt].split(&[',', '<', '>', ' '][..]) {
                    let clean = part.trim().trim_end_matches('?').trim_end_matches("[]");
                    let simple = clean.rsplit('.').next().unwrap_or(clean).trim();
                    if !simple.is_empty()
                        && simple.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                    {
                        out_names.push(simple.to_owned());
                    }
                }
            }
            let _ = name;
            for &arg_id in arena.children_of(*type_args) {
                if let Some(an) = arena.get(arg_id) {
                    if let NodePayload::TypeReference { name: aname, .. } = &an.payload {
                        let raw = arena.slice_trimmed(*aname, src);
                        let clean = raw.split('<').next().unwrap_or(raw).trim_end_matches('?').trim();
                        let simple = clean.rsplit('.').next().unwrap_or(clean).trim();
                        if !simple.is_empty()
                            && simple.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                        {
                            out_names.push(simple.to_owned());
                        }
                    }
                    collect_type_names(arena, arg_id, src, out_names);
                }
            }
        }
    }

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::FunctionDeclaration {
            name, parameters, ..
        } = &node.payload
        {
            let fn_name = arena.slice_trimmed(*name, src);
            let (fn_line, _) = node.span.start_pos_1based();
            if let Some(fn_id) = fn_id_by_name_line.get(&(fn_name.to_owned(), fn_line)).cloned() {
                for &pid in arena.children_of(*parameters) {
                    if let Some(pnode) = arena.get(pid)
                        && let NodePayload::ParameterDeclaration {
                            type_ref: Some(tr_id),
                            ..
                        } = &pnode.payload
                    {
                        let (pline, _) = pnode.span.start_pos_1based();
                        let mut inner_types = Vec::new();
                        collect_type_names(arena, *tr_id, src, &mut inner_types);
                        for ty in inner_types {
                            if !out.parsed.unresolved_refs.iter().any(|r| {
                                r.from_id == fn_id
                                    && r.kind == RelationshipKind::UsesType
                                    && r.target_name == ty
                            }) {
                                out.parsed.add_unresolved(
                                    crate::UnresolvedRef::new(
                                        &fn_id,
                                        ty,
                                        RelationshipKind::UsesType,
                                    )
                                    .with_line(pline),
                                );
                            }
                        }
                    }
                }
            }
        }
        true
    });
}

fn apply_member_attributes<'a>(
    arena: &UastArena,
    root: NodeId,
    src: &'a str,
    out: &mut UastExtractOutput<'a>,
) {
    let mut attrs_by_member: FxHashMap<(String, u32), Vec<String>> = FxHashMap::default();
    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::MemberDeclaration {
            name, annotations, ..
        } = &node.payload
        {
            let mname = arena.slice_trimmed(*name, src);
            if !mname.is_empty() && !annotations.is_empty() {
                let mut list = Vec::new();
                for &aid in arena.children_of(*annotations) {
                    if let Some(an) = arena.get(aid)
                        && let NodePayload::Annotation { name: aname, .. } = &an.payload
                    {
                        let s = arena.slice_trimmed(*aname, src);
                        if !s.is_empty() {
                            list.push(s.to_owned());
                        }
                    }
                }
                if !list.is_empty() {
                    let (sl, _) = node.span.start_pos_1based();
                    attrs_by_member.insert((mname.to_owned(), sl), list);
                }
            }
        }
        true
    });

    if attrs_by_member.is_empty() {
        return;
    }
    for n in &mut out.parsed.nodes {
        if n.kind == NodeKind::Member
            && n.prop("attributes").is_none()
            && let Some(sl) = n.prop("start_line").and_then(|v| v.as_u64()).map(|v| v as u32)
            && let Some(attrs) = attrs_by_member.get(&(n.name.clone(), sl))
        {
            n.set_prop("attributes", json!(attrs));
        }
    }
}

fn apply_generic_di_var_bindings<'a>(
    arena: &UastArena,
    root: NodeId,
    src: &'a str,
    out: &mut UastExtractOutput<'a>,
) {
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
            let vname = arena.slice_trimmed(*name, src);
            if !vname.is_empty()
                && let Some(ty) = extract_generic_di_type(arena, *init_id, src)
            {
                out.parsed.add_var_binding(vname, ty);
            }
        }
        true
    });
}

/// Generic resolution methods of `Microsoft.Extensions.DependencyInjection`.
const SERVICE_RESOLUTION_METHODS: [&str; 4] = [
    "GetRequiredService",
    "GetService",
    "GetKeyedService",
    "GetRequiredKeyedService",
];

/// `T` in `sp.GetRequiredService<T>()` and its siblings: the call returns a `T` as surely as
/// `new T()` does. Keeps nested generic arguments whole (`IRepo<int, Order>`). `None` for any
/// other call and for the non-generic overloads.
pub fn resolved_service_type<'a>(method: &str, call: &'a str) -> Option<&'a str> {
    let name = method.split('<').next().unwrap_or(method).trim();
    if !SERVICE_RESOLUTION_METHODS.contains(&name) {
        return None;
    }
    let after = &call[call.rfind(&format!("{name}<"))? + name.len() + 1..];
    let mut depth = 0i32;
    for (i, c) in after.char_indices() {
        match c {
            '<' => depth += 1,
            '>' if depth == 0 => {
                let ty = after[..i].trim();
                return (!ty.is_empty()).then_some(ty);
            }
            '>' => depth -= 1,
            _ => {}
        }
    }
    None
}

fn extract_generic_di_type<'a>(
    arena: &UastArena,
    node_id: NodeId,
    src: &'a str,
) -> Option<&'a str> {
    let node = arena.get(node_id)?;
    match &node.payload {
        NodePayload::CallExpression { method, .. } => {
            let meth = arena.slice_trimmed(*method, src);
            if SERVICE_RESOLUTION_METHODS.contains(&meth) {
                let raw = node.span.slice().as_trimmed(src);
                return extract_first_generic_arg(raw, meth);
            }
            None
        }
        NodePayload::SyntaxList { items, .. } => {
            for &c in arena.children_of(*items) {
                if let Some(t) = extract_generic_di_type(arena, c, src) {
                    return Some(t);
                }
            }
            None
        }
        _ => {
            let mut found = None;
            arena.visit_direct_children(node_id, |c| {
                if found.is_none() {
                    found = extract_generic_di_type(arena, c, src);
                }
            });
            found
        }
    }
}

fn extract_first_generic_arg<'a>(raw: &'a str, meth: &str) -> Option<&'a str> {
    let pos = raw.find(meth)?;
    let after = &raw[pos + meth.len()..];
    let lt = after.find('<')?;
    let rest = &after[lt + 1..];
    let gt = rest.find('>')?;
    let ty = rest[..gt].split(',').next()?.trim();
    (!ty.is_empty()).then_some(ty)
}

fn apply_signalr_maphub_names<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    file_id: &str,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let mut hub_routes: Vec<(String, String, u32)> = Vec::new();
    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::CallExpression {
            method, arguments, ..
        } = &node.payload
            && arena.slice_trimmed(*method, src) == "MapHub"
        {
            let raw = node.span.slice().as_trimmed(src);
            if let Some(hub) = extract_first_generic_arg(raw, "MapHub")
                && let Some(route) = first_string_arg_in_range(arena, *arguments, src)
            {
                let (line, _) = node.span.start_pos_1based();
                hub_routes.push((route, hub.to_owned(), line));
            }
        }
        true
    });

    if hub_routes.is_empty() {
        return;
    }

    let mut maphub_enclosing: FxHashMap<u32, String> = FxHashMap::default();
    out.semantics.calls.retain(|c| {
        if c.method == "MapHub" {
            maphub_enclosing.insert(c.line, c.enclosing_id.clone());
            false
        } else {
            true
        }
    });

    for (route, hub, line) in hub_routes {
        let mut updated = false;
        for n in &mut out.parsed.nodes {
            if n.kind == NodeKind::Endpoint
                && n.prop("route").and_then(|v| v.as_str()) == Some(route.as_str())
            {
                n.name = format!("WS:{route} ({hub})");
                n.set_prop("hub_type", json!(hub));
                n.set_prop("protocol", json!("WS"));
                updated = true;
            }
        }
        if !updated {
            let ep_name = format!("WS:{route} ({hub})");
            let ep_id = ids::endpoint_id(ctx.project_name.unwrap_or("default"), "WS", &route);
            out.parsed.add_node(
                ExtractedNode::new(&ep_id, NodeKind::Endpoint, ep_name)
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("csharp")
                    .with_line_range(line, line)
                    .with_prop("http_method", json!("WS"))
                    .with_prop("protocol", json!("WS"))
                    .with_prop("route", json!(route))
                    .with_prop("hub_type", json!(hub)),
            );
            let owner = maphub_enclosing
                .get(&line)
                .map(String::as_str)
                .unwrap_or(file_id);
            out.parsed
                .add_edge(ExtractedEdge::new(owner, &ep_id, RelationshipKind::Exposes));
            if owner != file_id {
                out.parsed.add_edge(ExtractedEdge::new(
                    file_id,
                    &ep_id,
                    RelationshipKind::Contains,
                ));
            }
        }
    }
}

fn apply_restsharp_and_flurl<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    file_id: &str,
    out: &mut UastExtractOutput<'a>,
) {
    let has_restsharp = out
        .imports
        .iter()
        .any(|i| i.eq_ignore_ascii_case("RestSharp") || i.starts_with("RestSharp."));
    let has_flurl = out
        .imports
        .iter()
        .any(|i| i.eq_ignore_ascii_case("Flurl") || i.starts_with("Flurl."));

    if !has_restsharp && !has_flurl {
        return;
    }
    let src = ctx.source;

    let mut ctor_hits: Vec<(String, String, Option<String>, u32)> = Vec::new();
    let mut flurl_urls: Vec<(String, u32)> = Vec::new();

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let (line, _) = node.span.start_pos_1based();
        if let NodePayload::CallExpression {
            kind,
            receiver,
            method,
            arguments,
            ..
        } = &node.payload
        {
            let meth = arena.slice_trimmed(*method, src);
            if has_restsharp && *kind == CallSyntaxKind::Constructor {
                if meth == "RestClient"
                    && let Some(url) = first_string_arg_in_range(arena, *arguments, src)
                {
                    let (host, proto, path) = split_url_host_proto_path(&url);
                    ctor_hits.push((host, proto, path, line));
                } else if meth == "RestRequest"
                    && let Some(route) = first_string_arg_in_range(arena, *arguments, src)
                {
                    let seg = route
                        .trim_start_matches('/')
                        .split('/')
                        .next()
                        .unwrap_or("restsharp")
                        .trim();
                    let name = if seg.is_empty() { "restsharp" } else { seg };
                    ctor_hits.push((
                        name.to_owned(),
                        "HTTP".to_owned(),
                        Some(route),
                        line,
                    ));
                }
            }
            if has_flurl {
                let recv = arena.slice_trimmed(*receiver, src);
                if (recv.contains("http://") || recv.contains("https://"))
                    && let Some(url) = extract_quoted_url(recv)
                {
                    flurl_urls.push((url.to_owned(), line));
                }
            }
        }
        true
    });

    for (name, proto, path_opt, line) in ctor_hits {
        let target = path_opt.clone().unwrap_or_else(|| name.clone());
        emit_external_service_call(
            &mut out.parsed,
            ctx.file_path,
            file_id,
            &name,
            &proto,
            &target,
            line,
        );
        if let Some(p) = path_opt
            && let Some(last) = out
                .parsed
                .nodes
                .iter_mut()
                .rev()
                .find(|n| n.kind == NodeKind::ExternalService && n.name == name)
        {
            last.set_prop("path", json!(p));
            last.set_prop("protocol", json!(proto));
        }
    }

    for (url, line) in flurl_urls {
        let (host, proto, path_opt) = split_url_host_proto_path(&url);
        emit_external_service_call(
            &mut out.parsed,
            ctx.file_path,
            file_id,
            &host,
            &proto,
            &url,
            line,
        );
        if let Some(p) = path_opt
            && let Some(last) = out
                .parsed
                .nodes
                .iter_mut()
                .rev()
                .find(|n| n.kind == NodeKind::ExternalService && n.name == host)
        {
            last.set_prop("path", json!(p));
            last.set_prop("protocol", json!(proto));
        }
    }
}

fn apply_httpclient_resolution_and_cleanup<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    file_id: &str,
    out: &mut UastExtractOutput<'a>,
) {
    // 1. Collect parameter types (to detect CancellationToken), field string literals,
    //    local `new Uri("...")` bindings, local `new HttpRequestMessage(..., uri)` bindings,
    //    and helper methods returning `baseUri + "suffix"`.
    let src = ctx.source;
    let mut cancel_params: FxHashSet<String> = FxHashSet::default();
    let mut local_types: FxHashMap<String, String> = FxHashMap::default();
    let mut same_file_classes: FxHashSet<String> = FxHashSet::default();
    let mut string_vars: FxHashMap<String, String> = FxHashMap::default();
    let mut uri_vars: FxHashMap<String, String> = FxHashMap::default();
    let mut req_msg_vars: FxHashMap<String, String> = FxHashMap::default();
    let mut http_client_bindings: FxHashMap<String, String> = FxHashMap::default();
    let mut helper_suffixes: FxHashMap<String, String> = FxHashMap::default();

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        match &node.payload {
            NodePayload::TypeDeclaration { name, .. } => {
                let tn = arena.slice_trimmed(*name, src);
                if !tn.is_empty() {
                    same_file_classes.insert(tn.to_owned());
                }
            }
            NodePayload::ParameterDeclaration { name, type_ref, .. } => {
                let pn = arena.slice_trimmed(*name, src);
                if let Some(tr) = type_ref
                    && let Some(tr_node) = arena.get(*tr)
                {
                    let ty = tr_node.span.slice().as_trimmed(src);
                    if !pn.is_empty() && !ty.is_empty() {
                        local_types.insert(pn.to_owned(), ty.to_owned());
                        if ty.contains("CancellationToken") {
                            cancel_params.insert(pn.to_owned());
                        }
                    }
                }
            }
            NodePayload::MemberDeclaration {
                name,
                initializer: Some(init_id),
                ..
            } => {
                let mn = arena.slice_trimmed(*name, src);
                if let Some(val) = extract_string_value(arena, *init_id, src) {
                    string_vars.insert(mn.to_owned(), val);
                }
            }
            NodePayload::VariableDeclaration {
                name,
                initializer: Some(init_id),
                ..
            } => {
                let vn = arena.slice_trimmed(*name, src);
                if vn.is_empty() {
                    return true;
                }
                if let Some(val) = extract_string_value(arena, *init_id, src) {
                    string_vars.insert(vn.to_owned(), val);
                } else if let Some(init_node) = arena.get(*init_id) {
                    let raw_init = init_node.span.slice().as_trimmed(src);
                    if let NodePayload::CallExpression {
                        kind: CallSyntaxKind::Constructor,
                        method,
                        arguments,
                        ..
                    } = &init_node.payload
                    {
                        let m = arena.slice_trimmed(*method, src);
                        local_types.insert(vn.to_owned(), m.to_owned());
                        if m == "Uri"
                            && let Some(url) = first_string_arg_in_range(arena, *arguments, src)
                        {
                            uri_vars.insert(vn.to_owned(), url);
                        } else if m == "HttpRequestMessage" {
                            let args = arena.children_of(*arguments);
                            if let Some(&arg1) = args.get(1)
                                && let Some(target_expr) = extract_arg_text(arena, arg1, src)
                            {
                                let resolved = uri_vars
                                    .get(target_expr)
                                    .or_else(|| string_vars.get(target_expr))
                                    .cloned()
                                    .unwrap_or_else(|| {
                                        target_expr.trim_matches('"').to_owned()
                                    });
                                req_msg_vars.insert(vn.to_owned(), resolved);
                            }
                        }
                    } else if let Some(call_id) = find_call_in_subtree(arena, *init_id)
                        && let Some(NodePayload::CallExpression {
                            method, arguments, ..
                        }) = arena.get(call_id).map(|n| &n.payload)
                    {
                        let m = arena.slice_trimmed(*method, src);
                        if m == "CreateClient"
                            && let Some(svc) = first_string_arg_in_range(arena, *arguments, src)
                        {
                            http_client_bindings.insert(vn.to_owned(), svc);
                        } else if let Some(suffix) = helper_suffixes.get(m)
                            && let Some(arg0) = arena.children_of(*arguments).first()
                            && let Some(arg0_txt) = extract_arg_text(arena, *arg0, src)
                            && let Some(base) = string_vars.get(arg0_txt)
                        {
                            string_vars.insert(vn.to_owned(), format!("{base}{suffix}"));
                        }
                    } else if raw_init.contains("new HttpRequestMessage") {
                        // Fallback if wrapped
                        if let Some(url) = extract_quoted_url(raw_init) {
                            req_msg_vars.insert(vn.to_owned(), url.to_owned());
                        }
                    }
                }
            }
            NodePayload::FunctionDeclaration {
                name,
                body: Some(body_id),
                ..
            } => {
                let fn_name = arena.slice_trimmed(*name, src);
                let body_raw = arena
                    .get(*body_id)
                    .map(|n| n.span.slice().as_trimmed(src))
                    .unwrap_or("");
                if !fn_name.is_empty()
                    && let Some((_, rhs)) = body_raw.split_once('+')
                {
                    let lit = rhs.trim().trim_end_matches(';').trim();
                    if lit.starts_with('"') && lit.ends_with('"') && lit.len() >= 2 {
                        helper_suffixes.insert(fn_name.to_owned(), lit[1..lit.len() - 1].to_owned());
                    }
                }
            }
            _ => {}
        }
        true
    });

    // Second pass over `VariableDeclaration` for helper methods declared *after* caller (e.g. CatalogService)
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
            let vn = arena.slice_trimmed(*name, src);
            if !vn.is_empty()
                && !string_vars.contains_key(vn)
                && let Some(call_id) = find_call_in_subtree(arena, *init_id)
                && let Some(NodePayload::CallExpression {
                    method, arguments, ..
                }) = arena.get(call_id).map(|n| &n.payload)
            {
                let m = arena.slice_trimmed(*method, src);
                if let Some(suffix) = helper_suffixes.get(m)
                    && let Some(arg0) = arena.children_of(*arguments).first()
                    && let Some(arg0_txt) = extract_arg_text(arena, *arg0, src)
                    && let Some(base) = string_vars.get(arg0_txt)
                {
                    string_vars.insert(vn.to_owned(), format!("{base}{suffix}"));
                }
            }
        }
        true
    });

    // 2. Purge false-positive ExternalService nodes (CancellationToken, non-HTTP custom client,
    //    raw lambda args, unresolved template placeholders, raw HttpRequestMessage variable).
    let mut bad_es_ids: FxHashSet<String> = FxHashSet::default();
    let mut non_http_call_lines: FxHashSet<u32> = FxHashSet::default();
    for c in &out.semantics.calls {
        let recv_short = c.receiver.rsplit('.').next().unwrap_or(c.receiver).trim();
        if let Some(ty) = local_types.get(recv_short) {
            let short_ty = ty.split('<').next().unwrap_or(ty).trim();
            if same_file_classes.contains(short_ty) && !short_ty.contains("Http") {
                non_http_call_lines.insert(c.line);
            }
        }
    }

    for n in &out.parsed.nodes {
        if n.kind != NodeKind::ExternalService {
            continue;
        }
        let target_kind = n.prop("target_kind").and_then(|v| v.as_str()).unwrap_or("");
        let line = n.prop("line").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        let is_bad = cancel_params.contains(&n.name)
            || non_http_call_lines.contains(&line)
            || (target_kind == "symbol_expr" && req_msg_vars.contains_key(&n.name))
            || (target_kind == "template_expr"
                && (n.name.contains("=>") || n.name.starts_with('{') || n.name.starts_with('*')));
        if is_bad {
            bad_es_ids.insert(n.id.clone());
        }
    }

    if !bad_es_ids.is_empty() {
        out.parsed.nodes.retain(|n| !bad_es_ids.contains(&n.id));
        out.parsed
            .edges
            .retain(|e| !bad_es_ids.contains(&e.from_id) && !bad_es_ids.contains(&e.to_id));
    }

    // 3. Emit resolved ExternalService nodes for `AddHttpClient(..., BaseAddress = new("..."))`,
    //    `SendAsync(requestMessage)`, and `GetFromJsonAsync($"{uri}&...")` / field refs,
    //    and prune handled/false-positive calls from `out.semantics.calls` BEFORE ExtensionRegistry runs.
    struct ResolvedHttpHit {
        enclosing_id: String,
        host: String,
        proto: String,
        http_verb: &'static str,
        path_opt: Option<String>,
        url: String,
        line: u32,
    }
    let mut resolved_hits: Vec<ResolvedHttpHit> = Vec::new();
    let mut suppress_call_lines: FxHashSet<u32> = FxHashSet::default();
    for c in &out.semantics.calls {
        let line = c.line;
        if non_http_call_lines.contains(&line) {
            suppress_call_lines.insert(line);
            continue;
        }
        if c.args
            .iter()
            .any(|a| cancel_params.contains(a.raw.trim()))
        {
            suppress_call_lines.insert(line);
            continue;
        }
        if c.method == "AddHttpClient" {
            for arg in &c.args {
                if let Some(url) = extract_quoted_url(arg.raw) {
                    let (host, proto, path_opt) = split_url_host_proto_path(url);
                    resolved_hits.push(ResolvedHttpHit {
                        enclosing_id: c.enclosing_id.clone(),
                        host,
                        proto,
                        http_verb: "REQUEST",
                        path_opt,
                        url: url.to_owned(),
                        line,
                    });
                }
                if arg.raw.contains("=>") {
                    suppress_call_lines.insert(line);
                }
            }
        } else if matches!(
            c.method,
            "SendAsync"
                | "GetAsync"
                | "PostAsync"
                | "PutAsync"
                | "DeleteAsync"
                | "PatchAsync"
                | "GetFromJsonAsync"
                | "PostAsJsonAsync"
                | "PutAsJsonAsync"
                | "PatchAsJsonAsync"
                | "GetStringAsync"
                | "GetStreamAsync"
                | "GetByteArrayAsync"
        ) {
            let Some(arg0) = c.args.first() else {
                continue;
            };
            let http_verb = crate::semantics::infer_http_method(c.method);
            let raw0 = arg0.raw.trim();
            let recv_short = c.receiver.rsplit('.').next().unwrap_or(c.receiver).trim();
            if let Some(svc_name) = http_client_bindings.get(recv_short) {
                let route_raw = arg0
                    .string_value
                    .as_deref()
                    .map(str::to_owned)
                    .or_else(|| {
                        let inner = raw0
                            .strip_prefix("$\"")
                            .or_else(|| raw0.strip_prefix("$@\""))
                            .or_else(|| raw0.strip_prefix('"'))
                            .and_then(|s| s.strip_suffix('"'))?;
                        Some(inner.to_owned())
                    })
                    .unwrap_or_default();
                let target_url = if route_raw.starts_with("http://") || route_raw.starts_with("https://") {
                    route_raw.clone()
                } else if route_raw.is_empty() {
                    format!("http://{svc_name}")
                } else if route_raw.starts_with('/') {
                    format!("http://{svc_name}{route_raw}")
                } else {
                    format!("http://{svc_name}/{route_raw}")
                };
                let (_, _, path_opt) = split_url_host_proto_path(&target_url);
                resolved_hits.push(ResolvedHttpHit {
                    enclosing_id: c.enclosing_id.clone(),
                    host: svc_name.clone(),
                    proto: "http".to_owned(),
                    http_verb,
                    path_opt,
                    url: target_url,
                    line,
                });
                suppress_call_lines.insert(line);
                continue;
            }
            if let Some(resolved_url) = req_msg_vars
                .get(raw0)
                .or_else(|| uri_vars.get(raw0))
                .or_else(|| string_vars.get(raw0))
            {
                let (host, proto, path_opt) = split_url_host_proto_path(resolved_url);
                resolved_hits.push(ResolvedHttpHit {
                    enclosing_id: c.enclosing_id.clone(),
                    host,
                    proto,
                    http_verb,
                    path_opt,
                    url: resolved_url.clone(),
                    line,
                });
                suppress_call_lines.insert(line);
            } else if raw0.starts_with("$\"") || raw0.starts_with("$@\"") {
                // e.g. `$"{uri}&api-version=2.0"` -> resolve `{uri}` from `string_vars`
                suppress_call_lines.insert(line);
                if let Some(open) = raw0.find('{')
                    && let Some(close) = raw0[open + 1..].find('}')
                {
                    let var = raw0[open + 1..open + 1 + close].trim();
                    if let Some(resolved) = string_vars.get(var) {
                        let (host, proto, path_opt) = split_url_host_proto_path(resolved);
                        resolved_hits.push(ResolvedHttpHit {
                            enclosing_id: c.enclosing_id.clone(),
                            host,
                            proto,
                            http_verb,
                            path_opt,
                            url: resolved.clone(),
                            line,
                        });
                    }
                }
            }
        }
    }
    if !suppress_call_lines.is_empty() {
        out.semantics
            .calls
            .retain(|c| !suppress_call_lines.contains(&c.line));
    }
    for hit in resolved_hits {
        emit_resolved_ext(
            out,
            ctx.file_path,
            &hit.enclosing_id,
            &hit.host,
            &hit.proto,
            hit.http_verb,
            hit.path_opt.as_deref(),
            &hit.url,
            hit.line,
        );
    }

    // Ensure `path` prop is populated on relative_route ExternalService nodes too
    for n in &mut out.parsed.nodes {
        if n.kind == NodeKind::ExternalService
            && n.prop("path").is_none()
            && let Some(tgt) = n.prop("target").and_then(|v| v.as_str()).map(str::to_owned)
            && tgt.starts_with('/')
        {
            n.set_prop("path", json!(tgt));
        }
    }
    let _ = file_id;
}

#[allow(clippy::too_many_arguments)]
fn emit_resolved_ext(
    out: &mut UastExtractOutput<'_>,
    file_path: &str,
    enclosing_id: &str,
    host: &str,
    proto: &str,
    http_verb: &str,
    path_opt: Option<&str>,
    target: &str,
    line: u32,
) {
    emit_external_service_call(
        &mut out.parsed,
        file_path,
        enclosing_id,
        host,
        http_verb,
        target,
        line,
    );
    if let Some(last) = out
        .parsed
        .nodes
        .iter_mut()
        .rev()
        .find(|n| n.kind == NodeKind::ExternalService && n.name == host)
    {
        last.set_prop("protocol", json!(proto));
        if let Some(p) = path_opt {
            last.set_prop("path", json!(p));
        }
    }
}

fn apply_efcore_provider_db(
    ctx: &SemanticFileContext<'_>,
    file_id: &str,
    out: &mut UastExtractOutput<'_>,
) {
    let has_db_ctx = out
        .semantics
        .base_types
        .iter()
        .any(|bt| matches!(bt.base_simple, "DbContext" | "IdentityDbContext"));
    if !has_db_ctx {
        return;
    }

    let engine: Option<(&str, &str)> = ctx.project_packages.iter().find_map(|p| {
        let low = p.to_ascii_lowercase();
        if low.contains("npgsql") || low.contains("postgresql") {
            Some(("PostgreSQL", "relational"))
        } else if low.contains("sqlserver") {
            Some(("SqlServer", "relational"))
        } else if low.contains("sqlite") {
            Some(("SQLite", "relational"))
        } else if low.contains("mysql") || low.contains("pomelo") {
            Some(("MySQL", "relational"))
        } else {
            None
        }
    });

    if let Some((eng, db_type)) = engine {
        let db_id = ids::database_id(eng, eng);
        if !out.parsed.nodes.iter().any(|n| n.id == db_id) {
            out.parsed.add_node(
                ExtractedNode::new(&db_id, NodeKind::Database, eng)
                    .with_prop("engine", json!(eng))
                    .with_prop("db_type", json!(db_type)),
            );
        }
        out.parsed.add_edge(ExtractedEdge::new(
            file_id,
            &db_id,
            RelationshipKind::UsesDb,
        ));
    }
}

fn emit_topic_edge(
    out: &mut UastExtractOutput<'_>,
    owner_id: &str,
    broker: &str,
    topic: &str,
    is_publish: bool,
) {
    crate::semantics_structural::emit_messaging_node(
        &mut out.parsed,
        owner_id,
        broker,
        topic,
        is_publish,
        None,
        None,
        None,
    );
}

fn apply_csharp_library_expansion_enhancements<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    file_id: &str,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let has_imp = |pat: &str| {
        out.imports
            .iter()
            .any(|i| i.eq_ignore_ascii_case(pat) || i.starts_with(&format!("{pat}.")))
    };
    let has_hangfire = has_imp("Hangfire");
    let has_wolverine = has_imp("Wolverine") || has_imp("WolverineFx");
    let has_cap = has_imp("DotNetCore.CAP");
    let has_dapr = has_imp("Dapr");
    let has_polly = has_imp("Polly");
    let has_otel = has_imp("OpenTelemetry");
    let has_sk = has_imp("Microsoft.SemanticKernel");
    let has_cosmos = has_imp("Microsoft.Azure.Cosmos");
    let _has_marten = has_imp("Marten");
    let has_mongo = has_imp("MongoDB");

    let mut fn_id_by_name_line: FxHashMap<(String, u32), String> = FxHashMap::default();
    for m in &out.semantics.methods {
        if !m.method_name.is_empty() && !m.method_id.is_empty() {
            fn_id_by_name_line.insert((m.method_name.to_owned(), m.line), m.method_id.clone());
        }
    }
    for n in &out.parsed.nodes {
        if n.kind == NodeKind::Function
            && let Some(sl) = n.prop("start_line").and_then(|v| v.as_u64())
        {
            fn_id_by_name_line
                .entry((n.name.clone(), sl as u32))
                .or_insert_with(|| n.id.clone());
        }
    }

    // 1. Decorators: Hangfire `[Queue("billing")]`, CAP `[CapSubscribe("orders.created")]`
    let decs: Vec<_> = out.semantics.decorators.clone();
    for d in &decs {
        if has_hangfire
            && d.name == "Queue"
            && let Some(q) = d.args.first().and_then(|a| a.string_value.as_deref())
            && !q.is_empty()
        {
            let owner = if !d.target_id.is_empty() {
                d.target_id.as_str()
            } else {
                d.owner_id.as_str()
            };
            emit_topic_edge(out, owner, "hangfire", q, false);
        } else if has_cap
            && d.name == "CapSubscribe"
            && let Some(t) = d.args.first().and_then(|a| a.string_value.as_deref())
            && !t.is_empty()
        {
            let owner = if !d.target_id.is_empty() {
                d.target_id.as_str()
            } else {
                d.owner_id.as_str()
            };
            emit_topic_edge(out, owner, "cap", t, false);
        }
    }

    // 2. UAST walk:
    //    - Azure Functions parameter triggers `[ServiceBusTrigger("orders-queue")]`
    //    - Hangfire `BackgroundJob.Enqueue<InvoiceJob>(...)`
    //    - Wolverine `Handle(OrderPlaced cmd, IMessageBus bus)` & `bus.PublishAsync(new OrderPlaced("1"))`
    //    - MassTransit `MassTransitStateMachine<T>` `Event<OrderPlaced>` properties
    let mut masstransit_sagas: FxHashSet<String> = FxHashSet::default();
    let mut msg_endpoints: Vec<(String, &'static str, String, u32)> = Vec::new();
    for bt in &out.semantics.base_types {
        if bt.is_interface_decl {
            continue;
        }
        if bt.base_simple == "MassTransitStateMachine" {
            masstransit_sagas.insert(bt.type_id.clone());
        }
        let msg_broker = match bt.base_simple {
            // MassTransit `IConsumer<TMessage>` has a single type argument; skip two-argument
            // interfaces such as `Confluent.Kafka.IConsumer<TKey, TValue>`.
            "IConsumer" => (!bt.base_raw.contains(',')).then_some("masstransit"),
            "IJobConsumer" => Some("masstransit"),
            "IMessageHandler" => Some("kafka"),
            "IIntegrationEventHandler" => Some("eventbus"),
            _ => None,
        };
        if let Some(broker) = msg_broker
            && let Some(msg_ty) = extract_first_generic_arg(bt.base_raw, bt.base_simple)
            && !crate::semantics_structural::is_generic_type_param_name(msg_ty)
        {
            msg_endpoints.push((bt.type_id.clone(), broker, msg_ty.to_owned(), bt.line));
        }
    }
    let proj_key = ctx.project_name.unwrap_or("default");
    for (type_id, broker, msg_ty, line) in msg_endpoints {
        let ep_id = ids::entrypoint_id(proj_key, "message-consumer", &msg_ty);
        if !out.parsed.nodes.iter().any(|n| n.id == ep_id) {
            out.parsed.add_node(
                ExtractedNode::new(&ep_id, NodeKind::EntryPoint, format!("{broker}:{msg_ty}"))
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("csharp")
                    .with_line_range(line.max(1), line.max(1))
                    .with_prop("entrypoint_kind", json!("message-consumer"))
                    .with_prop("framework", json!(broker)),
            );
        }
        out.parsed
            .add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::HasEntrypoint));
        out.parsed
            .add_edge(ExtractedEdge::new(&ep_id, &type_id, RelationshipKind::ImplementedBy));
        emit_topic_edge(out, &type_id, broker, &msg_ty, false);
    }
    let mut type_id_by_name: FxHashMap<String, String> = FxHashMap::default();
    for bt in &out.semantics.base_types {
        if !bt.type_name.is_empty() && !bt.type_id.is_empty() {
            type_id_by_name
                .entry(bt.type_name.to_owned())
                .or_insert_with(|| bt.type_id.clone());
        }
    }
    for m in &out.semantics.methods {
        if !m.owner_type_name.is_empty() && !m.owner_id.is_empty() {
            type_id_by_name
                .entry(m.owner_type_name.clone())
                .or_insert_with(|| m.owner_id.clone());
        }
    }
    for n in &out.parsed.nodes {
        if n.kind == NodeKind::Type {
            type_id_by_name
                .entry(n.name.clone())
                .or_insert_with(|| n.id.clone());
        }
    }

    let mut topic_hits: Vec<(String, &'static str, String, bool)> = Vec::new();
    let mut generic_hangfire_lines: FxHashSet<u32> = FxHashSet::default();
    let mut generic_msg_lines: FxHashSet<u32> = FxHashSet::default();
    let mut fn_ctor_vars: Vec<(u32, u32, FxHashMap<String, Vec<String>>)> = Vec::new();

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        match &node.payload {
            NodePayload::TypeDeclaration { name, .. } => {
                let tn = arena.slice_trimmed(*name, src);
                if let Some(tid) = type_id_by_name.get(tn)
                    && masstransit_sagas.contains(tid)
                {
                    let tid = tid.clone();
                    arena.walk_preorder_pruning(id, |mid| {
                        let Some(mnode) = arena.get(mid) else {
                            return false;
                        };
                        if let NodePayload::MemberDeclaration {
                            type_ref: Some(tr_id),
                            ..
                        } = &mnode.payload
                            && let Some(trn) = arena.get(*tr_id)
                        {
                            let tr_raw = trn.span.slice().as_trimmed(src);
                            if let Some(ev_ty) = extract_first_generic_arg(tr_raw, "Event") {
                                topic_hits.push((
                                    tid.clone(),
                                    "masstransit",
                                    ev_ty.to_owned(),
                                    false,
                                ));
                            }
                        }
                        true
                    });
                }
            }
            NodePayload::FunctionDeclaration {
                name, parameters, ..
            } => {
                let fn_name = arena.slice_trimmed(*name, src);
                let (fn_line, _) = node.span.start_pos_1based();
                let fn_id = fn_id_by_name_line
                    .get(&(fn_name.to_owned(), fn_line))
                    .cloned()
                    .unwrap_or_else(|| file_id.to_owned());

                let mut is_wolverine_handler = false;
                let mut first_msg_param: Option<String> = None;
                for &pid in arena.children_of(*parameters) {
                    let Some(pnode) = arena.get(pid) else {
                        continue;
                    };
                    if let NodePayload::ParameterDeclaration {
                        annotations,
                        type_ref,
                        ..
                    } = &pnode.payload
                    {
                        for &aid in arena.children_of(*annotations) {
                            if let Some(anode) = arena.get(aid)
                                && let NodePayload::Annotation {
                                    name: aname,
                                    arguments,
                                } = &anode.payload
                            {
                                let an = arena.slice_trimmed(*aname, src);
                                let broker = match an {
                                    "ServiceBusTrigger" => Some("servicebus"),
                                    "QueueTrigger" => Some("azure-queue"),
                                    "EventHubTrigger" => Some("eventhub"),
                                    _ => None,
                                };
                                if let Some(br) = broker
                                    && let Some(topic) =
                                        first_string_arg_in_range(arena, *arguments, src)
                                {
                                    topic_hits.push((fn_id.clone(), br, topic, false));
                                }
                            }
                        }
                        if let Some(tr_id) = type_ref
                            && let Some(trn) = arena.get(*tr_id)
                        {
                            let ty_raw = trn.span.slice().as_trimmed(src);
                            if ty_raw.contains("IMessageBus") {
                                is_wolverine_handler = true;
                            } else if first_msg_param.is_none()
                                && !ty_raw.contains("CancellationToken")
                                && !matches!(ty_raw, "string" | "int" | "bool" | "object")
                            {
                                first_msg_param = Some(
                                    ty_raw
                                        .split('<')
                                        .next()
                                        .unwrap_or(ty_raw)
                                        .rsplit('.')
                                        .next()
                                        .unwrap_or(ty_raw)
                                        .trim()
                                        .to_owned(),
                                );
                            }
                        }
                    }
                }
                if has_wolverine
                    && (is_wolverine_handler || matches!(fn_name, "Handle" | "HandleAsync" | "Consume"))
                    && let Some(msg_ty) = first_msg_param
                {
                    topic_hits.push((fn_id.clone(), "wolverine", msg_ty, false));
                }
                if let NodePayload::FunctionDeclaration {
                    body: Some(body_id), ..
                } = &node.payload
                {
                    let (fn_sl, fn_el) = node.span.line_range_1based();
                    let mut ctor_vars: FxHashMap<String, Vec<String>> = FxHashMap::default();
                    collect_local_ctor_types(arena, *body_id, src, &mut ctor_vars);
                    if !ctor_vars.is_empty() {
                        fn_ctor_vars.push((fn_sl, fn_el, ctor_vars));
                    }
                }
            }
            NodePayload::CallExpression { method, .. } => {
                let meth = arena.slice_trimmed(*method, src);
                if has_hangfire && matches!(meth, "Enqueue" | "Schedule" | "AddOrUpdate") {
                    let raw = node.span.slice().as_trimmed(src);
                    if let Some(job_ty) = extract_first_generic_arg(raw, meth) {
                        let (cl, _) = node.span.start_pos_1based();
                        generic_hangfire_lines.insert(cl);
                        let owner = out
                            .semantics
                            .calls
                            .iter()
                            .find(|c| c.line == cl && c.method == meth)
                            .map(|c| c.enclosing_id.clone())
                            .unwrap_or_else(|| file_id.to_owned());
                        topic_hits.push((owner, "hangfire", job_ty.to_owned(), true));
                    }
                } else if meth == "AddSubscription" {
                    let raw = node.span.slice().as_trimmed(src);
                    if let Some(evt_ty) = extract_first_generic_arg(raw, meth) {
                        let (cl, _) = node.span.start_pos_1based();
                        let owner = out
                            .semantics
                            .calls
                            .iter()
                            .find(|c| c.line == cl && c.method == meth)
                            .map(|c| c.enclosing_id.clone())
                            .unwrap_or_else(|| file_id.to_owned());
                        topic_hits.push((owner, "eventbus", evt_ty.to_owned(), false));
                        generic_msg_lines.insert(cl);
                    }
                } else if matches!(meth, "Publish" | "PublishAsync" | "Send" | "SendAsync") {
                    let raw = node.span.slice().as_trimmed(src);
                    if let Some(msg_ty) = extract_first_generic_arg(raw, meth) {
                        let (cl, _) = node.span.start_pos_1based();
                        let call_opt = out
                            .semantics
                            .calls
                            .iter()
                            .find(|c| c.line == cl && c.method == meth);
                        let recv_low = call_opt
                            .map(|c| c.receiver.to_ascii_lowercase())
                            .unwrap_or_default();
                        let broker = if recv_low.contains("eventbus") {
                            "eventbus"
                        } else if recv_low.contains("mediat") {
                            "mediatr"
                        } else {
                            "masstransit"
                        };
                        let owner = call_opt
                            .map(|c| c.enclosing_id.clone())
                            .unwrap_or_else(|| file_id.to_owned());
                        topic_hits.push((owner, broker, msg_ty.to_owned(), true));
                        generic_msg_lines.insert(cl);
                    }
                }
            }
            _ => {}
        }
        true
    });

    for (owner, broker, topic, is_pub) in topic_hits {
        emit_topic_edge(out, &owner, broker, &topic, is_pub);
    }

    // 3. Call-level enhancements & suppression before ExtensionRegistry runs
    let mut suppress_call_lines: FxHashSet<u32> = FxHashSet::default();
    let mut new_topics: Vec<(String, &'static str, String, bool)> = Vec::new();
    let mut new_ext_calls: Vec<(String, &'static str, &'static str, String, u32)> = Vec::new();
    let mut new_datasets: Vec<(String, &'static str, String)> = Vec::new();
    let mut new_tables: Vec<(String, &'static str, String, u32)> = Vec::new();

    let mut new_policies: Vec<(String, String, String, u32)> = Vec::new();
    let mut new_telemetry: Vec<(String, String, String, u32)> = Vec::new();
    for c in &out.semantics.calls {
        let recv_low = c.receiver.to_ascii_lowercase();
        if has_wolverine
            && matches!(
                c.method,
                "PublishAsync" | "SendAsync" | "InvokeAsync" | "BroadcastToTopicAsync"
            )
            && matches!(recv_low.as_str(), "bus" | "messagebus" | "wolverine")
            && let Some(arg0) = c.args.first()
        {
            let raw = arg0.raw.trim();
            if let Some(rest) = raw.strip_prefix("new ") {
                let ty = rest
                    .split(['(', '{', '<', ' '])
                    .next()
                    .unwrap_or("")
                    .trim();
                if !ty.is_empty() {
                    new_topics.push((c.enclosing_id.clone(), "wolverine", ty.to_owned(), true));
                    suppress_call_lines.insert(c.line);
                }
            }
        }
        if generic_msg_lines.contains(&c.line) {
            suppress_call_lines.insert(c.line);
        }
        if matches!(
            c.method,
            "Publish" | "PublishAsync" | "PublishEventAsync"
        ) && (recv_low.contains("eventbus") || recv_low == "bus" || recv_low == "_bus")
            && let Some(arg0) = c.args.first()
        {
            let raw0 = arg0.raw.trim();
            if let Some(rest) = raw0.strip_prefix("new ") {
                let ty = rest
                    .split(['(', '{', '<', ' '])
                    .next()
                    .unwrap_or("")
                    .trim();
                if !ty.is_empty() {
                    new_topics.push((c.enclosing_id.clone(), "eventbus", ty.to_owned(), true));
                    suppress_call_lines.insert(c.line);
                }
            } else if let Some((_, _, ctor_map)) = fn_ctor_vars
                .iter()
                .filter(|(sl, el, _)| c.line >= *sl && c.line <= *el)
                .min_by_key(|(sl, el, _)| el.saturating_sub(*sl))
                && let Some(types) = ctor_map.get(raw0)
            {
                for ty in types {
                    new_topics.push((c.enclosing_id.clone(), "eventbus", ty.clone(), true));
                }
                suppress_call_lines.insert(c.line);
            }
        }
        // Note: Marten `session.Events.Append/StartStream` writes to PostgreSQL (`mt_events`),
        // which is already modeled as a database query in `catalog_1b.rs` — never emit method
        // names `"Append"` / `"StartStream"` as message broker `Topic` nodes.
        if has_hangfire
            && matches!(c.method, "Enqueue" | "Schedule" | "AddOrUpdate")
            && generic_hangfire_lines.contains(&c.line)
        {
            suppress_call_lines.insert(c.line);
        }
        if (has_dapr || recv_low == "dapr")
            && matches!(c.method, "PublishEventAsync" | "BulkPublishEventAsync")
            && let Some(arg0) = c.args.first()
            && let Some(topic) = arg0.string_value.as_deref()
            && !topic.is_empty()
            && c.args.get(1).and_then(|a| a.string_value.as_deref()).is_none()
        {
            new_topics.push((c.enclosing_id.clone(), "dapr", topic.to_owned(), true));
            suppress_call_lines.insert(c.line);
        }
        if recv_low == "rebus"
            && matches!(c.method, "Publish" | "Send" | "SendLocal")
            && let Some(topic) = c.args.first().and_then(|a| a.string_value.as_deref())
            && !topic.is_empty()
        {
            new_topics.push((c.enclosing_id.clone(), "rebus", topic.to_owned(), true));
        }
        if c.method == "MapReverseProxy" {
            new_ext_calls.push((
                c.enclosing_id.clone(),
                "yarp:reverse-proxy",
                "REQUEST",
                "yarp:reverse-proxy".to_owned(),
                c.line,
            ));
        }
        if has_cosmos
            && c.method == "GetContainer"
            && let Some(container) = c.args.get(1).and_then(|a| a.string_value.as_deref())
            && !container.is_empty()
        {
            new_datasets.push((c.enclosing_id.clone(), "CosmosDB", container.to_owned()));
        }
        if has_mongo
            && c.method == "GetCollection"
            && let Some(col_name) = c.args.first().and_then(|a| a.string_value.as_deref())
            && !col_name.is_empty()
        {
            new_tables.push((c.enclosing_id.clone(), "mongodb", col_name.to_owned(), c.line));
        }
        if has_sk
            && matches!(
                c.method,
                "InvokePromptAsync"
                    | "GetChatMessageContentsAsync"
                    | "GetResponseAsync"
                    | "CompleteAsync"
            )
        {
            new_ext_calls.push((
                c.enclosing_id.clone(),
                "llm:semantic-kernel",
                "CALL",
                "llm:semantic-kernel".to_owned(),
                c.line,
            ));
            suppress_call_lines.insert(c.line);
        }
        if has_polly
            && matches!(
                c.method,
                "WaitAndRetryAsync"
                    | "WaitAndRetry"
                    | "RetryAsync"
                    | "Retry"
                    | "CircuitBreakerAsync"
                    | "CircuitBreaker"
            )
        {
            new_policies.push((
                c.enclosing_id.clone(),
                format!("polly:{}", c.method),
                "resilience".to_owned(),
                c.line,
            ));
            suppress_call_lines.insert(c.line);
        }
        if has_otel && c.method == "StartActivity" {
            new_telemetry.push((
                c.enclosing_id.clone(),
                "otel:StartActivity".to_owned(),
                "span".to_owned(),
                c.line,
            ));
            suppress_call_lines.insert(c.line);
        }
    }

    if !suppress_call_lines.is_empty() {
        out.semantics
            .calls
            .retain(|c| !suppress_call_lines.contains(&c.line));
    }
    for (owner, pol_name, pol_kind, line) in new_policies {
        let pid = ids::symbol_id(ctx.file_path, NodeKind::Policy, &pol_name);
        out.parsed.add_node(
            ExtractedNode::new(&pid, NodeKind::Policy, &pol_name)
                .with_path(ctx.file_path)
                .with_file_path(ctx.file_path)
                .with_line_range(line, line)
                .with_prop("kind", pol_kind.as_str()),
        );
        out.parsed
            .add_edge(ExtractedEdge::new(&owner, &pid, RelationshipKind::GuardedBy));
    }
    for (owner, op_name, tel_kind, line) in new_telemetry {
        let tid = ids::symbol_id(ctx.file_path, NodeKind::Telemetry, &op_name);
        out.parsed.add_node(
            ExtractedNode::new(&tid, NodeKind::Telemetry, &op_name)
                .with_path(ctx.file_path)
                .with_file_path(ctx.file_path)
                .with_line_range(line, line)
                .with_prop("telemetry_kind", tel_kind.as_str())
                .with_prop("framework", "opentelemetry")
                .with_prop("operation", op_name.as_str()),
        );
        out.parsed.add_edge(ExtractedEdge::new(
            &owner,
            &tid,
            RelationshipKind::EmitsTelemetry,
        ));
    }
    for (owner, broker, topic, is_pub) in new_topics {
        emit_topic_edge(out, &owner, broker, &topic, is_pub);
    }
    for (owner, svc, method, target, line) in new_ext_calls {
        emit_external_service_call(&mut out.parsed, ctx.file_path, &owner, svc, method, &target, line);
    }
    for (owner, engine, ds_name) in new_datasets {
        let ds_id = ids::symbol_id(
            ctx.file_path,
            NodeKind::DataSet,
            &format!("{engine}:{ds_name}"),
        );
        if !out.parsed.nodes.iter().any(|n| n.id == ds_id) {
            out.parsed.add_node(
                ExtractedNode::new(&ds_id, NodeKind::DataSet, &ds_name)
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_prop("engine", json!(engine)),
            );
        }
        out.parsed
            .add_edge(ExtractedEdge::new(&owner, &ds_id, RelationshipKind::UsesDb));
    }
    for (owner, orm, tbl_name, line) in new_tables {
        let tbl_id = ids::table_id(&tbl_name);
        if !out.parsed.nodes.iter().any(|n| n.id == tbl_id) {
            out.parsed.add_node(
                ExtractedNode::new(&tbl_id, NodeKind::Table, &tbl_name)
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("csharp")
                    .with_line_range(line.max(1), line.max(1))
                    .with_prop("orm", json!(orm)),
            );
        }
        out.parsed
            .add_edge(ExtractedEdge::new(&owner, &tbl_id, RelationshipKind::ReadsFrom));
    }
}

fn first_string_arg_in_range(
    arena: &UastArena,
    args: ce_uast::NodeRange,
    src: &str,
) -> Option<String> {
    let &aid = arena.children_of(args).first()?;
    extract_string_value(arena, aid, src)
}

fn collect_ctor_names_in_expr(
    arena: &UastArena,
    expr_id: NodeId,
    src: &str,
    out: &mut Vec<String>,
) {
    arena.walk_preorder_pruning(expr_id, |id| {
        if let Some(n) = arena.get(id)
            && let NodePayload::CallExpression {
                kind: CallSyntaxKind::Constructor,
                method,
                ..
            } = &n.payload
        {
            let m = arena.slice_trimmed(*method, src);
            let simple = m.split('<').next().unwrap_or(m).rsplit('.').next().unwrap_or(m).trim();
            if !simple.is_empty() && !out.iter().any(|x| x == simple) {
                out.push(simple.to_owned());
            }
        }
        true
    });
}

fn collect_local_ctor_types(
    arena: &UastArena,
    body_id: NodeId,
    src: &str,
    out: &mut FxHashMap<String, Vec<String>>,
) {
    arena.walk_preorder_pruning(body_id, |id| {
        let Some(n) = arena.get(id) else {
            return false;
        };
        match &n.payload {
            NodePayload::VariableDeclaration {
                name,
                initializer: Some(init_id),
                ..
            } => {
                let vn = arena.slice_trimmed(*name, src);
                if !vn.is_empty() {
                    let entry = out.entry(vn.to_owned()).or_default();
                    collect_ctor_names_in_expr(arena, *init_id, src, entry);
                }
            }
            NodePayload::AssignmentExpression {
                left: Some(lhs),
                right: Some(rhs),
                ..
            } => {
                if let Some(ln) = arena.get(*lhs) {
                    let vn = ln.span.slice().as_trimmed(src);
                    if !vn.is_empty() {
                        let entry = out.entry(vn.to_owned()).or_default();
                        collect_ctor_names_in_expr(arena, *rhs, src, entry);
                    }
                }
            }
            NodePayload::BinaryExpression {
                operator,
                left: Some(lhs),
                right: Some(rhs),
            } if arena.slice_trimmed(*operator, src) == "=" => {
                if let Some(ln) = arena.get(*lhs) {
                    let vn = ln.span.slice().as_trimmed(src);
                    if !vn.is_empty() {
                        let entry = out.entry(vn.to_owned()).or_default();
                        collect_ctor_names_in_expr(arena, *rhs, src, entry);
                    }
                }
            }
            _ => {}
        }
        true
    });
}

fn extract_arg_text<'a>(arena: &'a UastArena, arg_id: NodeId, src: &'a str) -> Option<&'a str> {
    let node = arena.get(arg_id)?;
    let inner = match &node.payload {
        NodePayload::Argument {
            expression: Some(e),
            ..
        } => *e,
        _ => arg_id,
    };
    let s = arena.get(inner)?.span.slice().as_trimmed(src);
    (!s.is_empty()).then_some(s)
}

fn extract_string_value(arena: &UastArena, node_id: NodeId, src: &str) -> Option<String> {
    let node = arena.get(node_id)?;
    match &node.payload {
        NodePayload::Argument {
            expression: Some(e),
            ..
        } => extract_string_value(arena, *e, src),
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String | LiteralSyntaxKind::RawString,
            value,
        } => {
            let v = arena.slice_trimmed(*value, src).trim_matches('"');
            (!v.is_empty()).then(|| v.to_owned())
        }
        _ => None,
    }
}

fn find_call_in_subtree(arena: &UastArena, node_id: NodeId) -> Option<NodeId> {
    let node = arena.get(node_id)?;
    if matches!(node.payload, NodePayload::CallExpression { .. }) {
        return Some(node_id);
    }
    let mut found = None;
    arena.visit_direct_children(node_id, |c| {
        if found.is_none() {
            found = find_call_in_subtree(arena, c);
        }
    });
    found
}

fn extract_quoted_url(raw: &str) -> Option<&str> {
    for scheme in ["https+http://", "https://", "http://"] {
        if let Some(start) = raw.find(scheme) {
            let rest = &raw[start..];
            let end = rest
                .find(['"', '\'', ')', ' ', ';'])
                .unwrap_or(rest.len());
            return Some(&rest[..end]);
        }
    }
    None
}

fn split_url_host_proto_path(url: &str) -> (String, String, Option<String>) {
    let (proto, after) = if let Some(rest) = url.strip_prefix("https+http://") {
        ("https".to_owned(), rest)
    } else if let Some(rest) = url.strip_prefix("https://") {
        ("https".to_owned(), rest)
    } else if let Some(rest) = url.strip_prefix("http://") {
        ("http".to_owned(), rest)
    } else {
        let clean = url.trim_start_matches('/');
        let seg = clean.split('/').next().unwrap_or("http-service").trim();
        let host = if seg.is_empty() {
            "http-service".to_owned()
        } else {
            seg.to_owned()
        };
        let path = if url.starts_with('/') {
            url.to_owned()
        } else {
            format!("/{url}")
        };
        return (host, "http".to_owned(), Some(path));
    };

    match after.find('/') {
        Some(idx) => {
            let host = after[..idx].to_owned();
            let path = after[idx..].to_owned();
            (host, proto, Some(path))
        }
        None => (after.to_owned(), proto, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolved_service_type_reads_the_generic_argument_of_service_resolution() {
        let ty = |method, call| resolved_service_type(method, call);
        assert_eq!(
            ty("GetRequiredService", "scope.ServiceProvider.GetRequiredService<PriceService>()"),
            Some("PriceService")
        );
        assert_eq!(
            ty("GetService", "sp.GetService<IRepo<int, Order>>()"),
            Some("IRepo<int, Order>")
        );
        // Generics in the arguments or in the receiver belong to other calls.
        assert_eq!(
            ty("GetRequiredKeyedService", "sp.GetRequiredKeyedService<PriceService>(Key<Eu>())"),
            Some("PriceService")
        );
        assert_eq!(ty("GetService", "sp.GetService<A>().GetService<B>()"), Some("B"));
        // The non-generic overload and unrelated generic calls say nothing.
        assert_eq!(ty("GetRequiredService", "sp.GetRequiredService(typeof(PriceService))"), None);
        assert_eq!(ty("Create", "factory.Create<PriceService>()"), None);
    }
}
