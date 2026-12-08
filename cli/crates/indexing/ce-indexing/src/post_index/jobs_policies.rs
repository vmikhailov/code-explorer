//! Layer 5 `Job`, `Policy`, & `Cloud` enrichers (`ScheduledJobEnricher.cs`, `PolicyAuthorizationEnricher.cs`, `CloudProviderHelper.cs`).

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{ExtractedEdge, ExtractedNode, UnresolvedRef, ids};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;

use super::{TypeSummary, extract_attr_strings, is_test_node, prop};

#[allow(clippy::too_many_arguments)]
pub(super) fn enrich_jobs_and_policies(
    nodes: &[ExtractedNode],
    edges: &[ExtractedEdge],
    unresolved: &[UnresolvedRef],
    fn_to_type: &FxHashMap<&str, TypeSummary<'_>>,
    refs_by_source: &FxHashMap<&str, Vec<&str>>,
    registry: &ce_parsers_shared::ParserRegistry,
    existing_ids: &mut FxHashSet<String>,
    new_nodes: &mut Vec<ExtractedNode>,
    new_edges: &mut Vec<ExtractedEdge>,
) {
    // 1. Scheduled / Recurring / Background Jobs
    for node in nodes {
        if node.kind == NodeKind::File {
            maybe_emit_playwright_entrypoint(node, existing_ids, new_nodes, new_edges);
            continue;
        }
        if node.kind != NodeKind::Function || is_test_node(node) {
            continue;
        }
        let parent_type = fn_to_type.get(node.id.as_str());
        if parent_type.is_some_and(|t| t.is_test) {
            continue;
        }
        let file_path = node
            .file_path
            .as_deref()
            .or(node.path.as_deref())
            .unwrap_or("");
        let scope_name = match parent_type {
            Some(t) if !node.name.contains('.') => format!("{}.{}", t.name, node.name),
            _ => node.name.clone(),
        };

        let profile = node
            .prop("language")
            .and_then(|v| v.as_str())
            .map(|l| registry.semantic_profile_for_language(l))
            .unwrap_or_else(|| registry.semantic_profile_for_path(file_path));

        let fn_attrs = extract_attr_strings(node);
        let calls: &[&str] = refs_by_source
            .get(node.id.as_str())
            .map(Vec::as_slice)
            .unwrap_or(&[]);

        if let Some(sub_kind) = detect_job_kind(&fn_attrs, calls, profile) {
            emit_job_node_and_edges(
                node,
                file_path,
                &scope_name,
                sub_kind,
                existing_ids,
                new_nodes,
                new_edges,
            );
        }
    }

    // 2. Endpoint & Message Authorization Policies (`PolicyAuthorizationEnricher.cs`)
    enrich_policies(
        nodes,
        edges,
        unresolved,
        fn_to_type,
        refs_by_source,
        existing_ids,
        new_nodes,
        new_edges,
    );
}

struct GuardTypeInfo<'a> {
    id: &'a str,
    name: &'a str,
    file_path: &'a str,
    stem: &'a str,
    start_line: u32,
}

#[allow(clippy::too_many_arguments)]
fn enrich_policies(
    nodes: &[ExtractedNode],
    edges: &[ExtractedEdge],
    unresolved: &[UnresolvedRef],
    fn_to_type: &FxHashMap<&str, TypeSummary<'_>>,
    refs_by_source: &FxHashMap<&str, Vec<&str>>,
    existing_ids: &mut FxHashSet<String>,
    new_nodes: &mut Vec<ExtractedNode>,
    new_edges: &mut Vec<ExtractedEdge>,
) {
    let mut nodes_by_id: FxHashMap<&str, &ExtractedNode> =
        FxHashMap::with_capacity_and_hasher(nodes.len(), Default::default());
    let mut guard_types: FxHashMap<&str, GuardTypeInfo<'_>> = FxHashMap::default();
    let mut known_files: FxHashSet<&str> = FxHashSet::default();
    let mut type_by_name: FxHashMap<&str, &ExtractedNode> = FxHashMap::default();
    let mut lit_info_by_id: FxHashMap<&str, (u32, u32, &str)> = FxHashMap::default();

    for n in nodes {
        nodes_by_id.insert(n.id.as_str(), n);
        match n.kind {
            NodeKind::File => {
                if let Some(fp) = n.file_path.as_deref().or(n.path.as_deref())
                    && !fp.is_empty()
                {
                    known_files.insert(fp);
                }
            }
            NodeKind::Type if !is_test_node(n) => {
                type_by_name.entry(n.name.as_str()).or_insert(n);
                if n.name.ends_with("Guard") {
                    let fp = n.file_path.as_deref().or(n.path.as_deref()).unwrap_or_default();
                    let fname = fp.rsplit('/').next().unwrap_or(fp);
                    let stem = fname.rsplit_once('.').map_or(fname, |(s, _)| s);
                    let sl = prop(n, "start_line")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(1) as u32;
                    guard_types.entry(n.name.as_str()).or_insert(GuardTypeInfo {
                        id: n.id.as_str(),
                        name: n.name.as_str(),
                        file_path: fp,
                        stem,
                        start_line: sl,
                    });
                }
            }
            NodeKind::CallLiteral => {
                let line = prop(n, "line")
                    .or_else(|| prop(n, "start_line"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as u32;
                let col = prop(n, "column")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as u32;
                let val = prop(n, "value")
                    .and_then(|v| v.as_str())
                    .unwrap_or(n.name.as_str());
                let trimmed = val.trim_matches(['"', '\'', ' ']);
                if line > 0 && !trimmed.is_empty() {
                    lit_info_by_id.insert(n.id.as_str(), (line, col, trimmed));
                }
            }
            _ => {}
        }
    }

    let mut enforcer_methods_by_type: FxHashMap<&str, Vec<&str>> = FxHashMap::default();
    let mut ep_to_handler_fn: FxHashMap<&str, &ExtractedNode> = FxHashMap::default();
    let mut ep_to_owner_type: FxHashMap<&str, &ExtractedNode> = FxHashMap::default();
    let mut msg_to_handler_fn: FxHashMap<&str, &ExtractedNode> = FxHashMap::default();
    let mut fn_lits: FxHashMap<&str, Vec<(u32, u32, &str)>> = FxHashMap::default();

    for e in edges {
        match e.kind {
            RelationshipKind::Contains | RelationshipKind::HasMethod => {
                if let (Some(&tn), Some(&fn_node)) = (
                    nodes_by_id.get(e.from_id.as_str()),
                    nodes_by_id.get(e.to_id.as_str()),
                ) && tn.kind == NodeKind::Type
                    && fn_node.kind == NodeKind::Function
                    && is_guard_enforcer_method(&fn_node.name)
                {
                    enforcer_methods_by_type
                        .entry(tn.id.as_str())
                        .or_default()
                        .push(fn_node.id.as_str());
                }
            }
            RelationshipKind::Exposes => {
                if let (Some(&src), Some(&ep)) = (
                    nodes_by_id.get(e.from_id.as_str()),
                    nodes_by_id.get(e.to_id.as_str()),
                ) && ep.kind == NodeKind::Endpoint
                {
                    if src.kind == NodeKind::Function {
                        ep_to_handler_fn.entry(ep.id.as_str()).or_insert(src);
                    } else if src.kind == NodeKind::Type {
                        ep_to_owner_type.entry(ep.id.as_str()).or_insert(src);
                    }
                }
            }
            RelationshipKind::Triggers => {
                if let (Some(&src), Some(&dst)) = (
                    nodes_by_id.get(e.from_id.as_str()),
                    nodes_by_id.get(e.to_id.as_str()),
                ) && dst.kind == NodeKind::Function
                {
                    if src.kind == NodeKind::Endpoint {
                        ep_to_handler_fn.entry(src.id.as_str()).or_insert(dst);
                    } else if src.kind == NodeKind::Message {
                        msg_to_handler_fn.entry(src.id.as_str()).or_insert(dst);
                    }
                }
            }
            RelationshipKind::PassesLiteral => {
                if let Some(&lit) = lit_info_by_id.get(e.to_id.as_str()) {
                    fn_lits.entry(e.from_id.as_str()).or_default().push(lit);
                }
            }
            _ => {}
        }
    }

    let mut header_lit_by_fn: FxHashMap<&str, &str> = FxHashMap::default();
    for (&fid, list) in &mut fn_lits {
        let Some(&fn_node) = nodes_by_id.get(fid) else {
            continue;
        };
        let fn_start = prop(fn_node, "start_line")
            .or_else(|| prop(fn_node, "line_start"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;
        if fn_start == 0 {
            continue;
        }
        list.sort_unstable_by_key(|&(ln, col, _)| (ln, col));
        for &(ln, _, val) in list.iter() {
            if ln >= fn_start && ln <= fn_start + 1 {
                header_lit_by_fn.insert(fid, val);
                break;
            }
        }
    }

    let mut guards_by_importing_file: FxHashMap<&str, Vec<&str>> = FxHashMap::default();
    if !guard_types.is_empty() {
        let guard_vec: Vec<&GuardTypeInfo<'_>> = guard_types.values().collect();
        for r in unresolved {
            if r.kind == RelationshipKind::DependsOn
                && let Some(&file_node) = nodes_by_id.get(r.from_id.as_str())
                && file_node.kind == NodeKind::File
            {
                let fp = file_node
                    .file_path
                    .as_deref()
                    .or(file_node.path.as_deref())
                    .unwrap_or_default();
                if fp.is_empty() {
                    continue;
                }
                let imp_low = r.target_name.to_ascii_lowercase();
                for g in &guard_vec {
                    if (!g.stem.is_empty() && imp_low.contains(&g.stem.to_ascii_lowercase()))
                        || imp_low.contains(&g.name.to_ascii_lowercase())
                    {
                        let slot = guards_by_importing_file.entry(fp).or_default();
                        if !slot.contains(&g.name) {
                            slot.push(g.name);
                        }
                    }
                }
            }
        }
    }

    let mut seen_pol_edges: FxHashSet<(String, String, RelationshipKind)> = FxHashSet::default();
    let mut ctx = PolicyEmitCtx {
        guard_types: &guard_types,
        enforcer_methods_by_type: &enforcer_methods_by_type,
        guards_by_importing_file: &guards_by_importing_file,
        header_lit_by_fn: &header_lit_by_fn,
        refs_by_source,
        known_files: &known_files,
        existing_ids,
        seen_edges: &mut seen_pol_edges,
        new_nodes,
        new_edges,
    };

    for n in nodes {
        if n.kind == NodeKind::Endpoint {
            if is_test_node(n)
                || prop(n, "spec_contract").and_then(|v| v.as_bool()) == Some(true)
            {
                continue;
            }
            let handler_fn = ep_to_handler_fn.get(n.id.as_str()).copied();
            let owner_ts = handler_fn.and_then(|f| fn_to_type.get(f.id.as_str()));
            let fallback_type = ep_to_owner_type.get(n.id.as_str()).copied();
            let fn_attrs_vec = handler_fn.map(extract_attr_strings).unwrap_or_default();
            let cls_attrs_vec: Vec<&str> = if let Some(ts) = owner_ts {
                ts.attrs.clone()
            } else if let Some(ft) = fallback_type {
                extract_attr_strings(ft)
            } else {
                Vec::new()
            };
            let owner_type_id = owner_ts
                .map(|t| t.id)
                .or_else(|| fallback_type.map(|t| t.id.as_str()));
            let fp = n
                .file_path
                .as_deref()
                .or_else(|| handler_fn.and_then(|f| f.file_path.as_deref()))
                .or(n.path.as_deref())
                .unwrap_or_default();
            let line = prop(n, "start_line")
                .or_else(|| prop(n, "line"))
                .and_then(|v| v.as_u64())
                .unwrap_or(1) as u32;

            if has_anonymous_marker(&fn_attrs_vec)
                || (fn_attrs_vec.is_empty() && has_anonymous_marker(&cls_attrs_vec))
            {
                ctx.attach_policy(&n.id, "anonymous", "Anonymous", "auth-policy", fp, line);
                continue;
            }
            ctx.attach_from_attrs(
                &n.id,
                &fn_attrs_vec,
                &cls_attrs_vec,
                handler_fn.map(|f| f.id.as_str()),
                owner_type_id,
                fp,
                line,
            );
        } else if n.kind == NodeKind::Message && !is_test_node(n) {
            let msg_type = type_by_name.get(n.name.as_str()).copied();
            let handler_fn = msg_to_handler_fn.get(n.id.as_str()).copied();
            let owner_ts = handler_fn.and_then(|f| fn_to_type.get(f.id.as_str()));
            let mut fn_attrs_vec = msg_type.map(extract_attr_strings).unwrap_or_default();
            if let Some(hf) = handler_fn {
                fn_attrs_vec.extend(extract_attr_strings(hf));
            }
            let cls_attrs_vec: Vec<&str> = owner_ts.map(|t| t.attrs.clone()).unwrap_or_default();
            let fp = n
                .file_path
                .as_deref()
                .or_else(|| handler_fn.and_then(|f| f.file_path.as_deref()))
                .or(n.path.as_deref())
                .unwrap_or_default();
            let line = prop(n, "start_line")
                .and_then(|v| v.as_u64())
                .unwrap_or(1) as u32;
            if has_anonymous_marker(&fn_attrs_vec) {
                ctx.attach_policy(&n.id, "anonymous", "Anonymous", "auth-policy", fp, line);
                continue;
            }
            ctx.attach_from_attrs(
                &n.id,
                &fn_attrs_vec,
                &cls_attrs_vec,
                handler_fn.map(|f| f.id.as_str()),
                owner_ts.map(|t| t.id),
                fp,
                line,
            );
        }
    }
}

struct PolicyEmitCtx<'a, 'b> {
    guard_types: &'a FxHashMap<&'a str, GuardTypeInfo<'a>>,
    enforcer_methods_by_type: &'a FxHashMap<&'a str, Vec<&'a str>>,
    guards_by_importing_file: &'a FxHashMap<&'a str, Vec<&'a str>>,
    header_lit_by_fn: &'a FxHashMap<&'a str, &'a str>,
    refs_by_source: &'a FxHashMap<&'a str, Vec<&'a str>>,
    known_files: &'a FxHashSet<&'a str>,
    existing_ids: &'b mut FxHashSet<String>,
    seen_edges: &'b mut FxHashSet<(String, String, RelationshipKind)>,
    new_nodes: &'b mut Vec<ExtractedNode>,
    new_edges: &'b mut Vec<ExtractedEdge>,
}

const NON_SECURITY_GUARD_TOKENS: &[&str] = &[
    "throttler",
    "ratelimit",
    "logguard",
    "loggingguard",
    "validationguard",
    "cacheguard",
    "featureflagguard",
];

const ANONYMOUS_ATTR_HEADS: &[&str] = &[
    "AllowAnonymous",
    "AllowAny",
    "PermitAll",
    "AnonymousAllowed",
    "Public",
];

const PERM_ATTR_HEADS: &[&str] = &[
    "PreAuthorize",
    "HasPermission",
    "Permissions",
    "IsGranted",
    "permission_required",
];

const ROLE_ATTR_HEADS: &[&str] = &["Secured", "RolesAllowed", "Roles"];
const AUTH_ATTR_HEADS: &[&str] = &["Authorize", "login_required", "IsAuthenticated"];

fn attr_head(raw: &str) -> &str {
    let t = raw.trim().trim_start_matches(['@', '[']).trim_end_matches(']');
    let h = t.split('(').next().unwrap_or(t).trim();
    h.rsplit('.').next().unwrap_or(h)
}

fn has_anonymous_marker(attrs: &[&str]) -> bool {
    attrs.iter().any(|a| {
        let h = attr_head(a);
        ANONYMOUS_ATTR_HEADS.contains(&h)
    })
}

impl<'a, 'b> PolicyEmitCtx<'a, 'b> {
    #[allow(clippy::too_many_arguments)]
    fn attach_from_attrs(
        &mut self,
        target_id: &str,
        fn_attrs: &[&str],
        cls_attrs: &[&str],
        handler_fn_id: Option<&str>,
        owner_type_id: Option<&str>,
        file_path: &str,
        line: u32,
    ) {
        let has_head = |heads: &[&str]| -> bool {
            fn_attrs.iter().chain(cls_attrs.iter()).any(|a| {
                let h = attr_head(a);
                heads.iter().any(| target_h| h == *target_h || h.eq_ignore_ascii_case(target_h))
            })
        };

        if has_head(&["UseGuards"]) {
            let guards = self.extract_guard_names(
                fn_attrs,
                cls_attrs,
                handler_fn_id,
                owner_type_id,
                file_path,
            );
            if guards.is_empty() {
                self.attach_policy(
                    target_id,
                    "authenticated",
                    "UseGuards",
                    "nestjs-guards",
                    file_path,
                    line,
                );
            } else {
                for g_name in guards {
                    let g_low = g_name.to_ascii_lowercase();
                    if NON_SECURITY_GUARD_TOKENS.iter().any(|t| g_low.contains(t)) {
                        continue;
                    }
                    let sub_kind = classify_guard_sub_kind(g_name);
                    self.attach_policy(
                        target_id,
                        sub_kind,
                        g_name,
                        "nestjs-guards",
                        file_path,
                        line,
                    );
                }
            }
        }

        let header_lit = handler_fn_id.and_then(|fid| self.header_lit_by_fn.get(fid).copied());
        if has_head(PERM_ATTR_HEADS) {
            let req = header_lit.unwrap_or("PreAuthorize");
            self.attach_policy(
                target_id,
                "permission",
                req,
                "spring-security",
                file_path,
                line,
            );
        } else if has_head(ROLE_ATTR_HEADS) {
            let role = header_lit.unwrap_or("Roles");
            self.attach_policy(target_id, "role", role, "spring-security", file_path, line);
        } else if has_head(AUTH_ATTR_HEADS) {
            self.attach_policy(
                target_id,
                "authenticated",
                "Authenticated",
                "aspnetcore-auth",
                file_path,
                line,
            );
        }
    }

    fn extract_guard_names(
        &self,
        fn_attrs: &[&str],
        cls_attrs: &[&str],
        handler_fn_id: Option<&str>,
        owner_type_id: Option<&str>,
        file_path: &str,
    ) -> Vec<&'a str> {
        let mut out: Vec<&'a str> = Vec::new();
        let mut try_push = |tok: &str| {
            let clean = tok.trim();
            if clean.ends_with("Guard")
                && let Some(g) = self.guard_types.get(clean)
                && !out.contains(&g.name)
            {
                out.push(g.name);
            }
        };

        for attr in fn_attrs.iter().chain(cls_attrs.iter()) {
            if attr_head(attr) == "UseGuards"
                && let Some((_, rest)) = attr.split_once('(')
            {
                let inner = rest.trim_end_matches(')');
                for part in inner.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
                    try_push(part);
                }
            }
        }
        for scope_id in [handler_fn_id, owner_type_id].into_iter().flatten() {
            if let Some(refs) = self.refs_by_source.get(scope_id) {
                for r in refs {
                    let leaf = r.rsplit('.').next().unwrap_or(r);
                    try_push(leaf);
                }
            }
        }
        if out.is_empty()
            && let Some(imported) = self.guards_by_importing_file.get(file_path)
        {
            for &g in imported {
                if !out.contains(&g) {
                    out.push(g);
                }
            }
        }
        out
    }

    fn attach_policy(
        &mut self,
        target_id: &str,
        sub_kind: &str,
        name: &str,
        framework: &str,
        file_path: &str,
        line: u32,
    ) {
        let pol_id = format!("ws:pol:{sub_kind}:{name}");
        if self.existing_ids.insert(pol_id.clone()) {
            let guard = self.guard_types.get(name);
            let decl_file = guard.map_or(file_path, |g| g.file_path);
            let start_line = guard.map_or(line, |g| g.start_line);
            let mut pn = ExtractedNode::new(&pol_id, NodeKind::Policy, name)
                .with_path(decl_file)
                .with_file_path(decl_file)
                .with_prop("policy_kind", json!(sub_kind))
                .with_prop("framework", json!(framework))
                .with_prop("start_line", json!(start_line))
                .with_prop("is_semantic_entity", json!(true));
            if sub_kind != "anonymous" {
                pn = pn.with_prop("requirement", json!(name));
            }
            self.new_nodes.push(pn);

            if let Some(g) = guard {
                self.push_edge(&pol_id, g.id, RelationshipKind::ImplementedBy);
                if let Some(methods) = self.enforcer_methods_by_type.get(g.id) {
                    for &mid in methods {
                        self.push_edge(&pol_id, mid, RelationshipKind::EnforcedBy);
                    }
                }
            }
            if !decl_file.is_empty() && self.known_files.contains(decl_file) {
                self.push_edge(&pol_id, &ids::file_id(decl_file), RelationshipKind::DeclaredIn);
            }
        }
        self.push_edge(target_id, &pol_id, RelationshipKind::GuardedBy);
    }

    fn push_edge(&mut self, from: &str, to: &str, kind: RelationshipKind) {
        if self
            .seen_edges
            .insert((from.to_owned(), to.to_owned(), kind))
        {
            self.new_edges.push(ExtractedEdge::new(from, to, kind));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_job_node_and_edges(
    node: &ExtractedNode,
    file_path: &str,
    scope_name: &str,
    sub_kind: &str,
    existing_ids: &mut FxHashSet<String>,
    new_nodes: &mut Vec<ExtractedNode>,
    new_edges: &mut Vec<ExtractedEdge>,
) {
    let job_id = format!("ws:job:{sub_kind}:{scope_name}");
    if existing_ids.insert(job_id.clone()) {
        let mut jn = ExtractedNode::new(&job_id, NodeKind::Job, scope_name)
            .with_path(file_path)
            .with_file_path(file_path)
            .with_prop("job_kind", json!(sub_kind))
            .with_prop("is_semantic_entity", json!(true));
        if let (Some(sl), Some(el)) = (
            prop(node, "start_line").and_then(|v| v.as_u64()),
            prop(node, "end_line").and_then(|v| v.as_u64()),
        ) {
            jn = jn.with_line_range(sl as u32, el as u32);
        }
        new_nodes.push(jn);
        if !file_path.is_empty() {
            new_edges.push(ExtractedEdge::new(
                &job_id,
                ids::file_id(file_path),
                RelationshipKind::DeclaredIn,
            ));
        }
    }
    new_edges.push(ExtractedEdge::new(
        &job_id,
        &node.id,
        RelationshipKind::Triggers,
    ));
}

fn maybe_emit_playwright_entrypoint(
    node: &ExtractedNode,
    existing_ids: &mut FxHashSet<String>,
    new_nodes: &mut Vec<ExtractedNode>,
    new_edges: &mut Vec<ExtractedEdge>,
) {
    let fp = node
        .file_path
        .as_deref()
        .or(node.path.as_deref())
        .unwrap_or("");
    let lower = fp.to_ascii_lowercase();
    let fname = lower.rsplit('/').next().unwrap_or(lower.as_str());
    if fname.starts_with("playwright.") && fname.contains(".config.") {
        let ep_id = format!("ws:entry:playwright:{fp}");
        if existing_ids.insert(ep_id.clone()) {
            new_nodes.push(
                ExtractedNode::new(&ep_id, NodeKind::EntryPoint, fname)
                    .with_path(fp)
                    .with_file_path(fp)
                    .with_prop("entry_type", json!("playwright-config"))
                    .with_prop("is_semantic_entity", json!(true)),
            );
            new_edges.push(ExtractedEdge::new(
                &node.id,
                &ep_id,
                RelationshipKind::HasEntrypoint,
            ));
        }
    }
}

fn detect_job_kind(
    attrs: &[&str],
    calls: &[&str],
    profile: &ce_parsers_shared::LanguageSemanticProfile,
) -> Option<&'static str> {
    for attr in attrs {
        let trimmed = attr.trim().trim_start_matches('@');
        for &(prefix, kind) in profile.job_attr_rules {
            if trimmed.starts_with(prefix) {
                return Some(kind);
            }
        }
    }
    for &raw in calls {
        if profile.recurring_job_calls.iter().any(|m| raw.contains(m)) {
            return Some("recurring");
        }
        if profile
            .fire_forget_job_calls
            .iter()
            .any(|m| raw.contains(m))
        {
            return Some("fire_and_forget");
        }
    }
    None
}

const KNOWN_CLOUD_PROVIDERS: &[(&str, &str, &str, &str)] = &[
    ("amazonaws.com", "aws", "AWS", "hyperscaler"),
    ("aws-sdk", "aws", "AWS", "hyperscaler"),
    ("awssdk", "aws", "AWS", "hyperscaler"),
    ("aws", "aws", "AWS", "hyperscaler"),
    ("dynamodb", "aws", "AWS", "hyperscaler"),
    ("s3", "aws", "AWS", "hyperscaler"),
    ("sqs", "aws", "AWS", "hyperscaler"),
    ("sns", "aws", "AWS", "hyperscaler"),
    ("kinesis", "aws", "AWS", "hyperscaler"),
    ("eventbridge", "aws", "AWS", "hyperscaler"),
    ("bedrock", "aws", "AWS", "hyperscaler"),
    ("googleapis.com", "gcp", "GCP", "hyperscaler"),
    ("google.cloud", "gcp", "GCP", "hyperscaler"),
    ("google-cloud", "gcp", "GCP", "hyperscaler"),
    ("gcp", "gcp", "GCP", "hyperscaler"),
    ("bigquery", "gcp", "GCP", "hyperscaler"),
    ("firestore", "gcp", "GCP", "hyperscaler"),
    ("pubsub", "gcp", "GCP", "hyperscaler"),
    ("windows.net", "azure", "Azure", "hyperscaler"),
    ("azure.com", "azure", "Azure", "hyperscaler"),
    ("azure", "azure", "Azure", "hyperscaler"),
    ("cosmosdb", "azure", "Azure", "hyperscaler"),
    ("servicebus", "azure", "Azure", "hyperscaler"),
    ("cloudflarestorage", "cloudflare", "Cloudflare", "edge"),
    ("workers.dev", "cloudflare", "Cloudflare", "edge"),
    ("cloudflare", "cloudflare", "Cloudflare", "edge"),
    ("supabase.co", "supabase", "Supabase", "managed_data"),
    ("supabase", "supabase", "Supabase", "managed_data"),
    ("firebaseio.com", "firebase", "Firebase", "managed_data"),
    ("firebase", "firebase", "Firebase", "managed_data"),
    ("stripe.com", "stripe", "Stripe", "saas"),
    ("stripe", "stripe", "Stripe", "saas"),
    ("auth0.com", "auth0", "Auth0", "saas"),
    ("auth0", "auth0", "Auth0", "saas"),
    ("openai.com", "openai", "OpenAI", "saas"),
    ("openai", "openai", "OpenAI", "saas"),
    ("anthropic.com", "anthropic", "Anthropic", "saas"),
    ("anthropic", "anthropic", "Anthropic", "saas"),
    ("twilio.com", "twilio", "Twilio", "saas"),
    ("twilio", "twilio", "Twilio", "saas"),
    ("sendgrid.com", "sendgrid", "SendGrid", "saas"),
    ("sendgrid", "sendgrid", "SendGrid", "saas"),
];

fn classify_guard_sub_kind(guard_name: &str) -> &'static str {
    let low = guard_name.to_ascii_lowercase();
    if low.contains("admin") || low.contains("role") || low.contains("superuser") {
        "role"
    } else if low.contains("permission") {
        "permission"
    } else if low.ends_with("authguard") || low == "guard" {
        "authenticated"
    } else {
        "custom_guard"
    }
}

fn is_guard_enforcer_method(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    low.ends_with("canactivate") || low.ends_with("handlerequirementasync")
}

fn match_cloud_token(raw: &str) -> Option<(&'static str, &'static str, &'static str)> {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    for &(token, pid, display, tier) in KNOWN_CLOUD_PROVIDERS {
        if lower == token {
            return Some((pid, display, tier));
        }
        if token.len() <= 4 {
            if contains_word_boundary(&lower, token) {
                return Some((pid, display, tier));
            }
        } else if lower.contains(token) {
            return Some((pid, display, tier));
        }
    }
    None
}

fn contains_word_boundary(text: &str, token: &str) -> bool {
    let tb = text.as_bytes();
    let mut start = 0usize;
    while let Some(pos) = text[start..].find(token) {
        let idx = start + pos;
        let left_ok = idx == 0 || !tb[idx - 1].is_ascii_alphanumeric();
        let right_idx = idx + token.len();
        let right_ok = right_idx >= tb.len() || !tb[right_idx].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = idx + 1;
    }
    false
}

/// Resolves `:Cloud` nodes and `- [:HOSTED_IN] ->` edges from final `ExternalService` and `Database`
/// nodes (`CloudProviderHelper.cs` + `SyntacticSymbolNodeFactory.AttachCloudHostingIfResolved`).
pub(super) fn enrich_cloud_hosting(
    nodes: &mut Vec<ExtractedNode>,
    edges: &mut Vec<ExtractedEdge>,
) {
    let mut existing_clouds: FxHashSet<String> = nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Cloud)
        .map(|n| n.id.clone())
        .collect();
    let mut seen_hosted: FxHashSet<(String, String)> = edges
        .iter()
        .filter(|e| e.kind == RelationshipKind::HostedIn)
        .map(|e| (e.from_id.clone(), e.to_id.clone()))
        .collect();

    let mut new_clouds: Vec<ExtractedNode> = Vec::new();
    for n in nodes.iter() {
        let matched = match n.kind {
            NodeKind::ExternalService => {
                if prop(n, "is_external").and_then(|v| v.as_bool()) == Some(false) {
                    None
                } else {
                    let host = prop(n, "host")
                        .or_else(|| prop(n, "domain"))
                        .and_then(|v| v.as_str())
                        .unwrap_or_default();
                    match_cloud_token(host).or_else(|| match_cloud_token(&n.name))
                }
            }
            NodeKind::Database => {
                let explicit = prop(n, "provider")
                    .or_else(|| prop(n, "engine"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                match_cloud_token(explicit).or_else(|| match_cloud_token(&n.name))
            }
            _ => None,
        };
        let Some((pid, display, tier)) = matched else {
            continue;
        };
        let cloud_id = format!("ws:cloud:{pid}");
        if existing_clouds.insert(cloud_id.clone()) {
            let fp = n.file_path.as_deref().or(n.path.as_deref()).unwrap_or_default();
            new_clouds.push(
                ExtractedNode::new(&cloud_id, NodeKind::Cloud, display)
                    .with_path(fp)
                    .with_prop("provider", json!(pid))
                    .with_prop("category", json!(tier))
                    .with_prop("is_semantic_entity", json!(true)),
            );
        }
        if seen_hosted.insert((n.id.clone(), cloud_id.clone())) {
            edges.push(ExtractedEdge::new(&n.id, &cloud_id, RelationshipKind::HostedIn));
        }
    }
    nodes.append(&mut new_clouds);
}
