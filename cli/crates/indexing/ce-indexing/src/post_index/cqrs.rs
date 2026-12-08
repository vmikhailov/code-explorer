//! Layer 5 CQRS `Message` enricher (`CqrsMessageEnricher.cs`).
//!
//! Links CQRS `Query`, `Command`, and `Event` messages to their handler methods via
//! `HandlesQuery`, `HandlesCommand`, `HandlesEvent`, `Triggers`, and `ImplementedBy`.

use ce_ontology::{CqrsMessageRole, NodeKind, RelationshipKind};
use ce_parsers_shared::{ExtractedEdge, ExtractedNode, FnParamSignal, UnresolvedRef, ids};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;

use super::{extract_attr_strings, is_test_node, prop};

struct TypeInfo {
    id: String,
    name: String,
    file_path: String,
    is_interface_or_enum: bool,
    is_test: bool,
    attrs_joined: String,
    contracts_joined: String,
    start_line: u32,
}

struct FnInfo {
    id: String,
    name: String,
    file_path: String,
    is_test: bool,
    attrs_joined: String,
    start_line: u32,
    param_types: Vec<String>,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn enrich_cqrs_messages(
    nodes: &[ExtractedNode],
    edges: &[ExtractedEdge],
    unresolved: &[UnresolvedRef],
    fn_params: &[FnParamSignal],
    registry: &ce_parsers_shared::ParserRegistry,
    existing_ids: &mut FxHashSet<String>,
    new_nodes: &mut Vec<ExtractedNode>,
    new_edges: &mut Vec<ExtractedEdge>,
) {
    let (mut types_by_id, types_by_name, mut fns_by_id, params_by_id) = collect_cqrs_entities(nodes);

    if types_by_id.is_empty() || fns_by_id.is_empty() {
        return;
    }

    for fp in fn_params {
        if fp.data_type.trim().is_empty() {
            continue;
        }
        if let Some(fn_info) = fns_by_id.get_mut(&fp.fn_id) {
            let profile = registry.semantic_profile_for_path(&fn_info.file_path);
            let clean = clean_type_ident(&fp.data_type);
            if !clean.is_empty()
                && !profile.is_ignored_cqrs_param_type(&clean)
                && !fn_info.param_types.contains(&clean)
            {
                fn_info.param_types.push(clean);
            }
        }
    }

    let mut methods_by_type: FxHashMap<String, Vec<String>> = FxHashMap::default();
    for e in edges {
        match e.kind {
            RelationshipKind::HasParameter | RelationshipKind::Contains => {
                if let Some(&raw_dt) = params_by_id.get(e.to_id.as_str())
                    && let Some(fn_info) = fns_by_id.get_mut(e.from_id.as_str())
                {
                    let profile = registry.semantic_profile_for_path(&fn_info.file_path);
                    let clean = clean_type_ident(raw_dt);
                    if !clean.is_empty()
                        && !profile.is_ignored_cqrs_param_type(&clean)
                        && !fn_info.param_types.contains(&clean)
                    {
                        fn_info.param_types.push(clean);
                    }
                }
                if e.kind == RelationshipKind::Contains
                    && types_by_id.contains_key(e.from_id.as_str())
                    && fns_by_id.contains_key(e.to_id.as_str())
                {
                    methods_by_type
                        .entry(e.from_id.clone())
                        .or_default()
                        .push(e.to_id.clone());
                }
            }
            RelationshipKind::HasMethod
                if types_by_id.contains_key(e.from_id.as_str())
                    && fns_by_id.contains_key(e.to_id.as_str()) =>
            {
                methods_by_type
                    .entry(e.from_id.clone())
                    .or_default()
                    .push(e.to_id.clone());
            }
            RelationshipKind::Implements | RelationshipKind::InheritsFrom => {
                if let Some(parent) = types_by_id.get(e.to_id.as_str()) {
                    let pname = parent.name.clone();
                    if let Some(child) = types_by_id.get_mut(e.from_id.as_str())
                        && !child.contracts_joined.contains(&pname)
                    {
                        if !child.contracts_joined.is_empty() {
                            child.contracts_joined.push(' ');
                        }
                        child.contracts_joined.push_str(&pname);
                    }
                }
            }
            _ => {}
        }
    }

    // Also incorporate raw unresolved Implements/InheritsFrom target names (which preserve generic `<T>`!).
    for u in unresolved {
        if matches!(
            u.kind,
            RelationshipKind::Implements | RelationshipKind::InheritsFrom
        ) && let Some(child) = types_by_id.get_mut(u.from_id.as_str())
            && !child.contracts_joined.contains(u.target_name.as_str())
        {
            if !child.contracts_joined.is_empty() {
                child.contracts_joined.push(' ');
            }
            child.contracts_joined.push_str(&u.target_name);
        }
    }

    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = FxHashSet::default();

    for (tid, tinfo) in &types_by_id {
        let t_profile = registry.semantic_profile_for_path(&tinfo.file_path);
        if tinfo.is_test
            || tinfo.is_interface_or_enum
            || t_profile.is_non_cqrs_framework_handler(&tinfo.name)
        {
            continue;
        }
        let Some(method_ids) = methods_by_type.get(tid) else {
            continue;
        };

        let mut handled_fn_ids: FxHashSet<&str> = FxHashSet::default();
        for mid in method_ids {
            let Some(finfo) = fns_by_id.get(mid) else {
                continue;
            };
            if finfo.is_test {
                continue;
            }
            let f_profile = registry.semantic_profile_for_path(&finfo.file_path);
            if let Some((role, msg_name, fw)) =
                classify_method_cqrs(finfo, f_profile, &types_by_name, &types_by_id)
            {
                handled_fn_ids.insert(finfo.id.as_str());
                emit_cqrs_message(
                    finfo,
                    &msg_name,
                    role,
                    fw,
                    &types_by_name,
                    &types_by_id,
                    existing_ids,
                    &mut seen_edges,
                    new_nodes,
                    new_edges,
                );
            }
        }

        let cands = classify_type_cqrs(
            tinfo,
            t_profile,
            method_ids,
            &fns_by_id,
            &types_by_name,
            &types_by_id,
        );
        if !cands.is_empty()
            && let Some(primary) =
                select_primary_handler(method_ids, &fns_by_id, &handled_fn_ids, t_profile)
            && !primary.is_test
        {
            for (role, msg_name, fw) in cands {
                emit_cqrs_message(
                    primary,
                    &msg_name,
                    role,
                    fw,
                    &types_by_name,
                    &types_by_id,
                    existing_ids,
                    &mut seen_edges,
                    new_nodes,
                    new_edges,
                );
            }
        }
    }
}

type CqrsEntities<'a> = (
    FxHashMap<String, TypeInfo>,
    FxHashMap<String, String>,
    FxHashMap<String, FnInfo>,
    FxHashMap<&'a str, &'a str>,
);

fn collect_cqrs_entities(nodes: &[ExtractedNode]) -> CqrsEntities<'_> {
    let mut types_by_id: FxHashMap<String, TypeInfo> = FxHashMap::default();
    let mut types_by_name: FxHashMap<String, String> = FxHashMap::default();
    let mut fns_by_id: FxHashMap<String, FnInfo> = FxHashMap::default();
    let mut params_by_id: FxHashMap<&str, &str> = FxHashMap::default();

    for n in nodes {
        match n.kind {
            NodeKind::Type => {
                let test = is_test_node(n);
                if !n.name.is_empty() && (!types_by_name.contains_key(&n.name) || !test) {
                    types_by_name.insert(n.name.clone(), n.id.clone());
                }
                types_by_id.insert(n.id.clone(), build_cqrs_type_info(n, test));
            }
            NodeKind::Function => {
                fns_by_id.insert(n.id.clone(), build_cqrs_fn_info(n));
            }
            NodeKind::Parameter => {
                if let Some(dt) = prop(n, "data_type").and_then(|v| v.as_str())
                    && !dt.trim().is_empty()
                {
                    params_by_id.insert(n.id.as_str(), dt);
                }
            }
            _ => {}
        }
    }
    (types_by_id, types_by_name, fns_by_id, params_by_id)
}

fn build_cqrs_type_info(n: &ExtractedNode, test: bool) -> TypeInfo {
    let tk = prop(n, "type_kind").and_then(|v| v.as_str()).unwrap_or("");
    let is_iface = tk == "interface" || tk == "annotation" || tk == "enum";
    let sl = prop(n, "start_line").and_then(|v| v.as_u64()).unwrap_or(1) as u32;
    TypeInfo {
        id: n.id.clone(),
        name: n.name.clone(),
        file_path: node_file_path(n).to_owned(),
        is_interface_or_enum: is_iface,
        is_test: test,
        attrs_joined: extract_attr_strings(n).join(" "),
        contracts_joined: collect_type_contracts(n),
        start_line: sl,
    }
}

fn build_cqrs_fn_info(n: &ExtractedNode) -> FnInfo {
    let sl = prop(n, "start_line").and_then(|v| v.as_u64()).unwrap_or(1) as u32;
    FnInfo {
        id: n.id.clone(),
        name: n.name.clone(),
        file_path: node_file_path(n).to_owned(),
        is_test: is_test_node(n),
        attrs_joined: extract_attr_strings(n).join(" "),
        start_line: sl,
        param_types: Vec::new(),
    }
}

fn classify_method_cqrs(
    finfo: &FnInfo,
    profile: &ce_parsers_shared::LanguageSemanticProfile,
    types_by_name: &FxHashMap<String, String>,
    types_by_id: &FxHashMap<String, TypeInfo>,
) -> Option<(CqrsMessageRole, String, &'static str)> {
    if finfo.attrs_joined.is_empty() {
        return None;
    }
    let (explicit_role, fw) = profile.classify_cqrs_handler_annotation(&finfo.attrs_joined)?;
    let first_param = first_non_handler_param(&finfo.param_types)?;
    let role = explicit_role.or_else(|| infer_role(first_param, types_by_name, types_by_id))?;
    Some((role, first_param.to_owned(), fw))
}

fn classify_type_cqrs(
    tinfo: &TypeInfo,
    profile: &ce_parsers_shared::LanguageSemanticProfile,
    method_ids: &[String],
    fns_by_id: &FxHashMap<String, FnInfo>,
    types_by_name: &FxHashMap<String, String>,
    types_by_id: &FxHashMap<String, TypeInfo>,
) -> Vec<(CqrsMessageRole, String, &'static str)> {
    // A. Class decorators (`@QueryHandler(FindInvoiceQuery)`, `@CommandHandler(...)`, `@EventsHandler(...)`)
    if !tinfo.attrs_joined.is_empty()
        && let Some((opt_role, fw)) = profile.classify_cqrs_handler_annotation(&tinfo.attrs_joined)
    {
        if let Some(msg) = extract_decorator_arg(&tinfo.attrs_joined, profile)
            .or_else(|| fallback_handler_message(tinfo, method_ids, fns_by_id, profile))
            && let Some(role) = opt_role.or_else(|| infer_role(&msg, types_by_name, types_by_id))
        {
            return vec![(role, msg, fw)];
        }
        return Vec::new();
    }

    // B. Implemented interfaces / base contracts (`IRequestHandler<Q1, R1> IRequestHandler<Q2, R2>`)
    if !tinfo.contracts_joined.is_empty()
        && let Some((opt_role, fw)) = profile.classify_cqrs_contract_text(&tinfo.contracts_joined)
    {
        let mut results = Vec::new();
        let all_args = extract_all_generic_args(&tinfo.contracts_joined, profile);
        if all_args.is_empty() {
            if let Some(msg) = fallback_handler_message(tinfo, method_ids, fns_by_id, profile)
                && let Some(role) = opt_role.or_else(|| infer_role(&msg, types_by_name, types_by_id))
            {
                results.push((role, msg, fw));
            }
        } else {
            for msg in all_args {
                if let Some(role) = opt_role.or_else(|| infer_role(&msg, types_by_name, types_by_id))
                    && !results.iter().any(|(_, m, _)| m == &msg)
                {
                    results.push((role, msg, fw));
                }
            }
        }
        if !results.is_empty() {
            return results;
        }
    }

    // C. Convention `*Handler` class/struct with `Handle`/`Execute`/`Consume`
    let Some(stem) = tinfo.name.strip_suffix("Handler") else {
        return Vec::new();
    };
    if stem.is_empty() {
        return Vec::new();
    }
    let Some(handler_fn) = select_primary_handler(method_ids, fns_by_id, &FxHashSet::default(), profile) else {
        return Vec::new();
    };
    let candidate = if let Some(p) = first_non_handler_param(&handler_fn.param_types) {
        p.to_owned()
    } else {
        resolve_stem_message_name(stem, types_by_name)
    };
    let Some(role) = infer_role(&candidate, types_by_name, types_by_id).or_else(|| {
        profile
            .allow_cqrs_folder_fallback
            .then(|| classify_cqrs_folder_path(&tinfo.file_path))
            .flatten()
    }) else {
        return Vec::new();
    };
    vec![(role, candidate, "cqrs")]
}

fn classify_cqrs_folder_path(file_path: &str) -> Option<CqrsMessageRole> {
    let lower = file_path.to_ascii_lowercase();
    if lower.contains("/queries/") || lower.contains("/query/") {
        Some(CqrsMessageRole::Query)
    } else if lower.contains("/commands/") || lower.contains("/command/") {
        Some(CqrsMessageRole::Command)
    } else {
        None
    }
}

fn resolve_stem_message_name(stem: &str, types_by_name: &FxHashMap<String, String>) -> String {
    let q = format!("{stem}Query");
    if types_by_name.contains_key(&q) {
        return q;
    }
    let c = format!("{stem}Command");
    if types_by_name.contains_key(&c) {
        return c;
    }
    stem.to_owned()
}

fn infer_role(
    msg_name: &str,
    types_by_name: &FxHashMap<String, String>,
    types_by_id: &FxHashMap<String, TypeInfo>,
) -> Option<CqrsMessageRole> {
    let contracts = types_by_name
        .get(msg_name)
        .and_then(|id| types_by_id.get(id))
        .map(|t| t.contracts_joined.as_str());
    if let Some(sig) = contracts {
        if sig.contains("Query") {
            return Some(CqrsMessageRole::Query);
        }
        if sig.contains("Command") {
            return Some(CqrsMessageRole::Command);
        }
        if sig.contains("Notification") || sig.contains("Event") {
            return Some(CqrsMessageRole::Event);
        }
    }
    if msg_name.len() > 5 && msg_name.ends_with("Query") {
        Some(CqrsMessageRole::Query)
    } else if msg_name.len() > 7 && msg_name.ends_with("Command") {
        Some(CqrsMessageRole::Command)
    } else if (msg_name.len() > 5 && msg_name.ends_with("Event"))
        || (msg_name.len() > 12 && msg_name.ends_with("Notification"))
    {
        Some(CqrsMessageRole::Event)
    } else {
        None
    }
}

fn select_primary_handler<'a>(
    method_ids: &[String],
    fns_by_id: &'a FxHashMap<String, FnInfo>,
    exclude: &FxHashSet<&str>,
    profile: &ce_parsers_shared::LanguageSemanticProfile,
) -> Option<&'a FnInfo> {
    for mid in method_ids {
        if exclude.contains(mid.as_str()) {
            continue;
        }
        let Some(finfo) = fns_by_id.get(mid) else {
            continue;
        };
        let short = finfo.name.rsplit('.').next().unwrap_or(&finfo.name);
        if profile.is_cqrs_handler_method_name(short) {
            return Some(finfo);
        }
    }
    None
}

fn fallback_handler_message(
    tinfo: &TypeInfo,
    method_ids: &[String],
    fns_by_id: &FxHashMap<String, FnInfo>,
    profile: &ce_parsers_shared::LanguageSemanticProfile,
) -> Option<String> {
    if let Some(f) = select_primary_handler(method_ids, fns_by_id, &FxHashSet::default(), profile)
        && let Some(p) = first_non_handler_param(&f.param_types)
    {
        return Some(p.to_owned());
    }
    tinfo
        .name
        .strip_suffix("Handler")
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn first_non_handler_param(params: &[String]) -> Option<&str> {
    params
        .iter()
        .map(String::as_str)
        .find(|p| !p.ends_with("Handler"))
}

fn extract_all_generic_args(
    text: &str,
    profile: &ce_parsers_shared::LanguageSemanticProfile,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(lt) = rest.find('<') {
        let after_lt = &rest[lt + 1..];
        let mut depth = 1i32;
        let mut gt_rel = None;
        for (idx, b) in after_lt.bytes().enumerate() {
            if b == b'<' {
                depth += 1;
            } else if b == b'>' {
                depth -= 1;
                if depth == 0 {
                    gt_rel = Some(idx);
                    break;
                }
            }
        }
        let Some(gt) = gt_rel else {
            break;
        };
        let inner = &after_lt[..gt];
        if let Some(first) = inner.split(',').next() {
            let clean = clean_type_ident(first.trim());
            if !clean.is_empty()
                && !profile.is_ignored_cqrs_param_type(&clean)
                && !out.contains(&clean)
            {
                out.push(clean);
            }
        }
        rest = &after_lt[gt + 1..];
    }
    out
}

fn extract_decorator_arg(
    attrs: &str,
    profile: &ce_parsers_shared::LanguageSemanticProfile,
) -> Option<String> {
    let lp = attrs.find('(')?;
    let rp = attrs[lp + 1..].find(')')? + lp + 1;
    let first = attrs[lp + 1..rp].split(',').next()?.trim();
    let clean = clean_type_ident(first);
    (!clean.is_empty() && !profile.is_ignored_cqrs_param_type(&clean)).then_some(clean)
}

fn clean_type_ident(raw: &str) -> String {
    let mut s = raw
        .trim()
        .trim_start_matches(['*', '&', '@'])
        .trim_end_matches('?');
    if let Some(lt) = s.find('<')
        && lt > 0
    {
        s = s[..lt].trim();
    }
    if let Some((_, tail)) = s.rsplit_once('\\') {
        s = tail;
    }
    if let Some((_, tail)) = s.rsplit_once('.') {
        s = tail;
    }
    if let Some((_, tail)) = s.rsplit_once("::") {
        s = tail;
    }
    s.trim().to_owned()
}

fn collect_type_contracts(node: &ExtractedNode) -> String {
    let mut parts = Vec::new();
    for key in ["implements", "extends", "base_types"] {
        if let Some(val) = prop(node, key) {
            if let Some(s) = val.as_str()
                && !s.is_empty()
            {
                parts.push(s.to_owned());
            } else if let Some(arr) = val.as_array() {
                for item in arr {
                    if let Some(s) = item.as_str()
                        && !s.is_empty()
                    {
                        parts.push(s.to_owned());
                    }
                }
            }
        }
    }
    parts.join(" ")
}

fn node_file_path(n: &ExtractedNode) -> &str {
    n.file_path.as_deref().or(n.path.as_deref()).unwrap_or("")
}

#[allow(clippy::too_many_arguments)]
fn emit_cqrs_message(
    handler_fn: &FnInfo,
    msg_name: &str,
    role: CqrsMessageRole,
    framework: &'static str,
    types_by_name: &FxHashMap<String, String>,
    types_by_id: &FxHashMap<String, TypeInfo>,
    existing_ids: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
    new_nodes: &mut Vec<ExtractedNode>,
    new_edges: &mut Vec<ExtractedEdge>,
) {
    let role_key = role.as_str();
    let msg_id = format!("ws:message:{role_key}:{msg_name}");
    let msg_type = types_by_name.get(msg_name).and_then(|id| types_by_id.get(id));
    let decl_path = msg_type
        .map(|t| t.file_path.as_str())
        .filter(|p| !p.is_empty())
        .unwrap_or(handler_fn.file_path.as_str());
    let decl_line = msg_type.map_or(handler_fn.start_line, |t| t.start_line);

    if existing_ids.insert(msg_id.clone()) {
        new_nodes.push(
            ExtractedNode::new(&msg_id, NodeKind::Message, msg_name)
                .with_path(decl_path)
                .with_file_path(decl_path)
                .with_line_range(decl_line, decl_line)
                .with_prop("role", json!(role_key))
                .with_prop("framework", json!(framework))
                .with_prop("is_semantic_entity", json!(true)),
        );
        if let Some(mt) = msg_type {
            push_unique_edge(
                &msg_id,
                &mt.id,
                RelationshipKind::ImplementedBy,
                seen_edges,
                new_edges,
            );
        }
        if !decl_path.is_empty() {
            push_unique_edge(
                &msg_id,
                &ids::file_id(decl_path),
                RelationshipKind::DeclaredIn,
                seen_edges,
                new_edges,
            );
        }
    }

    push_unique_edge(
        &msg_id,
        &handler_fn.id,
        RelationshipKind::Triggers,
        seen_edges,
        new_edges,
    );
    push_unique_edge(
        &handler_fn.id,
        &msg_id,
        role.handles_rel(),
        seen_edges,
        new_edges,
    );
}

fn push_unique_edge(
    from: &str,
    to: &str,
    kind: RelationshipKind,
    seen: &mut FxHashSet<(String, String, RelationshipKind)>,
    out: &mut Vec<ExtractedEdge>,
) {
    if seen.insert((from.to_owned(), to.to_owned(), kind)) {
        out.push(ExtractedEdge::new(from, to, kind));
    }
}
