//! Layer 5 `Job` & `Policy` enrichers (`ScheduledJobEnricher.cs` & `PolicyAuthorizationEnricher.cs`).

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{ids, ExtractedEdge, ExtractedNode};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;

use super::{extract_attr_strings, is_test_node, prop, split_receiver_and_method, TypeSummary};

#[allow(clippy::too_many_arguments)]
pub(super) fn enrich_jobs_and_policies(
    nodes: &[ExtractedNode],
    edges: &[ExtractedEdge],
    fn_to_type: &FxHashMap<&str, TypeSummary<'_>>,
    refs_by_source: &FxHashMap<&str, Vec<&str>>,
    registry: &ce_parsers_shared::ParserRegistry,
    existing_ids: &mut FxHashSet<String>,
    new_nodes: &mut Vec<ExtractedNode>,
    new_edges: &mut Vec<ExtractedEdge>,
) {
    // Map handler function id -> exposed endpoint ids for Policy linking.
    let mut fn_to_endpoints: FxHashMap<&str, Vec<&str>> = FxHashMap::default();
    for e in edges {
        if e.kind == RelationshipKind::Exposes {
            fn_to_endpoints
                .entry(e.from_id.as_str())
                .or_default()
                .push(e.to_id.as_str());
        }
    }

    // 1. Scheduled / Recurring / Background Jobs
    for node in nodes {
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

        if let Some(sub_kind) = detect_job_kind(&fn_attrs, calls, file_path, profile) {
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

        // 2. Authorization / Role / Anonymous Policies
        let class_attrs: &[&str] = parent_type.map(|t| t.attrs.as_slice()).unwrap_or(&[]);
        for &attr in fn_attrs.iter().chain(class_attrs.iter()) {
            let Some((sub_kind, pol_name)) = parse_policy_attr(attr, profile) else {
                continue;
            };
            emit_policy_node_and_edges(
                &node.id,
                file_path,
                sub_kind,
                &pol_name,
                &fn_to_endpoints,
                existing_ids,
                new_nodes,
                new_edges,
            );
        }
    }

    // 3. Config-based EntryPoints and Cloud providers (`AWS` / `GCP`).
    enrich_config_entrypoints_and_clouds(nodes, existing_ids, new_nodes, new_edges);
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

#[allow(clippy::too_many_arguments)]
fn emit_policy_node_and_edges(
    fn_id: &str,
    file_path: &str,
    sub_kind: &str,
    pol_name: &str,
    fn_to_endpoints: &FxHashMap<&str, Vec<&str>>,
    existing_ids: &mut FxHashSet<String>,
    new_nodes: &mut Vec<ExtractedNode>,
    new_edges: &mut Vec<ExtractedEdge>,
) {
    let pol_id = format!("ws:pol:{sub_kind}:{pol_name}");
    if existing_ids.insert(pol_id.clone()) {
        new_nodes.push(
            ExtractedNode::new(&pol_id, NodeKind::Policy, pol_name)
                .with_path(file_path)
                .with_file_path(file_path)
                .with_prop("policy_kind", json!(sub_kind))
                .with_prop("is_semantic_entity", json!(true)),
        );
    }
    if let Some(eps) = fn_to_endpoints.get(fn_id) {
        for &ep_id in eps {
            new_edges.push(ExtractedEdge::new(
                ep_id,
                &pol_id,
                RelationshipKind::GuardedBy,
            ));
        }
    } else {
        new_edges.push(ExtractedEdge::new(
            fn_id,
            &pol_id,
            RelationshipKind::GuardedBy,
        ));
    }
}

const AWS_PKG_PREFIXES: &[&str] = &["@aws-sdk/", "aws-cdk", "@aws-lambda-powertools/"];
const GCP_PKG_PREFIXES: &[&str] = &["@google-cloud/"];
const GCP_HOST_SUFFIXES: &[&str] = &[".googleapis.com", ".cloudfunctions.net", ".run.app"];

fn enrich_config_entrypoints_and_clouds(
    nodes: &[ExtractedNode],
    existing_ids: &mut FxHashSet<String>,
    new_nodes: &mut Vec<ExtractedNode>,
    new_edges: &mut Vec<ExtractedEdge>,
) {
    let mut has_aws = false;
    let mut has_gcp = false;
    for node in nodes {
        match node.kind {
            NodeKind::File => {
                maybe_emit_playwright_entrypoint(node, existing_ids, new_nodes, new_edges);
            }
            NodeKind::Package | NodeKind::ExternalService => {
                let (aws, gcp) = detect_cloud_provider(node.kind, &node.name);
                has_aws |= aws;
                has_gcp |= gcp;
            }
            _ => {}
        }
    }
    emit_cloud_nodes(has_aws, has_gcp, existing_ids, new_nodes, new_edges);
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

fn detect_cloud_provider(kind: NodeKind, name: &str) -> (bool, bool) {
    let lower = name.to_ascii_lowercase();
    if kind == NodeKind::Package {
        let aws = lower == "aws-sdk" || AWS_PKG_PREFIXES.iter().any(|p| lower.starts_with(p));
        let gcp = lower == "googleapis" || GCP_PKG_PREFIXES.iter().any(|p| lower.starts_with(p));
        (aws, gcp)
    } else {
        let aws = lower == "aws" || lower.ends_with(".amazonaws.com");
        let gcp = lower == "gcp" || GCP_HOST_SUFFIXES.iter().any(|s| lower.ends_with(s));
        (aws, gcp)
    }
}

fn emit_cloud_nodes(
    has_aws: bool,
    has_gcp: bool,
    existing_ids: &mut FxHashSet<String>,
    new_nodes: &mut Vec<ExtractedNode>,
    new_edges: &mut Vec<ExtractedEdge>,
) {
    for (present, id, name) in [
        (has_aws, "ws:cloud:aws", "AWS"),
        (has_gcp, "ws:cloud:gcp", "GCP"),
    ] {
        if present && existing_ids.insert(id.to_owned()) {
            new_nodes.push(
                ExtractedNode::new(id, NodeKind::Cloud, name)
                    .with_prop("provider", json!(name))
                    .with_prop("is_semantic_entity", json!(true)),
            );
            new_edges.push(ExtractedEdge::new("ws", id, RelationshipKind::HostedIn));
        }
    }
}

const UI_PATH_SEGMENTS: &[&str] = &["/components/", "/hooks/", "/containers/"];

fn detect_job_kind(
    attrs: &[&str],
    calls: &[&str],
    file_path: &str,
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
    let lower_path = file_path.to_ascii_lowercase();
    let is_frontend_ui = UI_PATH_SEGMENTS.iter().any(|seg| lower_path.contains(seg));
    for &raw in calls {
        let (_, method) = split_receiver_and_method(raw);
        if (method == "setInterval" && !is_frontend_ui)
            || profile.recurring_job_calls.iter().any(|m| raw.contains(m))
        {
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

fn parse_policy_attr(
    raw: &str,
    profile: &ce_parsers_shared::LanguageSemanticProfile,
) -> Option<(&'static str, String)> {
    let trimmed = raw.trim().trim_start_matches('@');
    let head = trimmed.split('(').next().unwrap_or(trimmed).trim();

    if profile
        .anonymous_annotations
        .iter()
        .any(|a| head.eq_ignore_ascii_case(a))
    {
        return Some(("anonymous", "Anonymous".to_owned()));
    }
    if !profile
        .auth_annotations
        .iter()
        .any(|a| head.eq_ignore_ascii_case(a))
    {
        return None;
    }

    let sub_kind = classify_policy_head_kind(head);

    // Extract first quoted argument if present; otherwise use the attribute name itself.
    let arg_name = extract_first_quoted_arg(trimmed).unwrap_or_else(|| head.to_owned());

    Some((sub_kind, arg_name))
}

const ROLE_POLICY_HEADS: &[&str] = &["Roles", "RolesAllowed"];
const PERM_POLICY_HEADS: &[&str] = &["Permissions", "HasPermission", "permission_required"];

fn classify_policy_head_kind(head: &str) -> &'static str {
    if ROLE_POLICY_HEADS.iter().any(|h| head.eq_ignore_ascii_case(h)) {
        "role"
    } else if PERM_POLICY_HEADS.iter().any(|h| head.eq_ignore_ascii_case(h)) {
        "permission"
    } else {
        "auth"
    }
}

fn extract_first_quoted_arg(trimmed: &str) -> Option<String> {
    let (_, rest) = trimmed.split_once('(')?;
    let inner = rest.trim().trim_end_matches(')');
    let q = inner.find(['\'', '"'])?;
    let quote_char = inner.as_bytes()[q] as char;
    let after = &inner[q + 1..];
    let end = after.find(quote_char)?;
    let val = after[..end].trim();
    (!val.is_empty() && val.len() <= 64).then(|| val.to_owned())
}
