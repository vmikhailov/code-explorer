//! Layer 5 `Transaction` boundary enricher (`TransactionBoundaryEnricher.cs`).
//!
//! Detects declarative (`@Transactional`), ambient (`TransactionScope`), explicit
//! (`BeginTransaction`, `$transaction`, `queryRunner.startTransaction`), and mediator
//! `PipelineBehavior` transactions, emits `Transaction -[:WRAPS]-> Function` + `ExecutesInTx`,
//! and propagates `ExecutesInTx` downstream across up to 3 `Calls` hops.

use std::collections::VecDeque;

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{ExtractedEdge, ExtractedNode, ids};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;

use super::{TypeSummary, extract_attr_strings, is_test_node, prop, split_receiver_and_method};

const CONTEXTUAL_TX_METHODS: &[&str] = &["transaction", "begin", "execute"];
const MAX_PROPAGATION_HOPS: u8 = 3;

fn detect_function_tx_kind(
    fn_attrs: &[&str],
    class_attrs: &[&str],
    calls: &[&str],
    profile: &ce_parsers_shared::LanguageSemanticProfile,
) -> Option<(&'static str, &'static str, bool)> {
    if let Some(ro) = has_declarative_tx(fn_attrs).or_else(|| has_declarative_tx(class_attrs)) {
        Some(("declarative", "spring-tx", ro))
    } else if has_ambient_tx(calls) {
        Some(("ambient", "transactionscope", false))
    } else if has_explicit_tx(calls, profile) {
        Some(("explicit", "db-transaction", false))
    } else {
        None
    }
}

fn format_tx_scope_name(parent_type: Option<&TypeSummary<'_>>, fn_name: &str) -> String {
    match parent_type {
        Some(t) if !fn_name.contains('.') => format!("{}.{}", t.name, fn_name),
        _ => fn_name.to_owned(),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn enrich_transactions(
    nodes: &[ExtractedNode],
    edges: &[ExtractedEdge],
    cqrs_edges: &[ExtractedEdge],
    fn_to_type: &FxHashMap<&str, TypeSummary<'_>>,
    refs_by_source: &FxHashMap<&str, Vec<&str>>,
    registry: &ce_parsers_shared::ParserRegistry,
    existing_ids: &mut FxHashSet<String>,
    new_nodes: &mut Vec<ExtractedNode>,
    new_edges: &mut Vec<ExtractedEdge>,
) {
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = FxHashSet::default();
    let mut root_tx_by_fn: FxHashMap<String, Vec<String>> = FxHashMap::default();
    let mut pipeline_txs: Vec<(String, Option<String>)> = Vec::new();
    let mut non_test_fns: FxHashMap<&str, Option<&str>> = FxHashMap::default();

    let type_contracts = build_type_contracts_map(nodes, edges);

    for node in nodes {
        if node.kind != NodeKind::Function || is_test_node(node) {
            continue;
        }
        let parent_type = fn_to_type.get(node.id.as_str());
        if parent_type.is_some_and(|t| t.is_test) {
            continue;
        }
        let proj_name = prop(node, "project_name").and_then(|v| v.as_str());
        non_test_fns.insert(node.id.as_str(), proj_name);

        let file_path = node
            .file_path
            .as_deref()
            .or(node.path.as_deref())
            .unwrap_or("");
        let profile = node
            .prop("language")
            .and_then(|v| v.as_str())
            .map(|l| registry.semantic_profile_for_language(l))
            .unwrap_or_else(|| registry.semantic_profile_for_path(file_path));

        let fn_attrs = extract_attr_strings(node);
        let class_attrs: &[&str] = parent_type.map(|t| t.attrs.as_slice()).unwrap_or(&[]);
        let calls: &[&str] = refs_by_source
            .get(node.id.as_str())
            .map(Vec::as_slice)
            .unwrap_or(&[]);

        if let Some(pt) = parent_type {
            let contracts = type_contracts.get(pt.id).map(String::as_str).unwrap_or("");
            if profile.is_transaction_pipeline_behavior(pt.name, contracts) {
                let tx_id = ensure_tx_node(
                    node,
                    file_path,
                    pt.name,
                    "pipeline-behavior",
                    "mediator-pipeline",
                    false,
                    existing_ids,
                    &mut seen_edges,
                    new_nodes,
                    new_edges,
                );
                attach_root_tx(
                    &node.id,
                    &tx_id,
                    &mut root_tx_by_fn,
                    &mut seen_edges,
                    new_edges,
                );
                pipeline_txs.push((tx_id, proj_name.map(str::to_owned)));
                continue;
            }
        }

        let Some((sub_kind, framework, read_only)) =
            detect_function_tx_kind(&fn_attrs, class_attrs, calls, profile)
        else {
            continue;
        };
        let scope_name = format_tx_scope_name(parent_type, &node.name);
        let tx_id = ensure_tx_node(
            node,
            file_path,
            &scope_name,
            sub_kind,
            framework,
            read_only,
            existing_ids,
            &mut seen_edges,
            new_nodes,
            new_edges,
        );
        attach_root_tx(
            &node.id,
            &tx_id,
            &mut root_tx_by_fn,
            &mut seen_edges,
            new_edges,
        );
    }

    // Bind `PipelineBehavior` transactions to `HandlesCommand` handlers in the same project.
    if !pipeline_txs.is_empty() {
        for e in edges.iter().chain(cqrs_edges.iter()) {
            if e.kind != RelationshipKind::HandlesCommand {
                continue;
            }
            let Some(&cmd_proj) = non_test_fns.get(e.from_id.as_str()) else {
                continue;
            };
            let chosen = pipeline_txs
                .iter()
                .find(|(_, p)| {
                    p.as_deref()
                        .zip(cmd_proj)
                        .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
                })
                .unwrap_or(&pipeline_txs[0]);
            attach_root_tx(
                &e.from_id,
                &chosen.0,
                &mut root_tx_by_fn,
                &mut seen_edges,
                new_edges,
            );
        }
    }

    // Propagate `ExecutesInTx` downstream across `Calls` up to `MAX_PROPAGATION_HOPS = 3`.
    if !root_tx_by_fn.is_empty() {
        propagate_downstream_tx(
            &root_tx_by_fn,
            &non_test_fns,
            edges,
            &mut seen_edges,
            new_edges,
        );
    }
}

fn build_type_contracts_map(
    nodes: &[ExtractedNode],
    edges: &[ExtractedEdge],
) -> FxHashMap<String, String> {
    let mut names_by_id: FxHashMap<&str, &str> = FxHashMap::default();
    let mut map: FxHashMap<String, String> = FxHashMap::default();
    for n in nodes {
        if n.kind == NodeKind::Type {
            names_by_id.insert(n.id.as_str(), n.name.as_str());
        }
    }
    for e in edges {
        if matches!(
            e.kind,
            RelationshipKind::Implements | RelationshipKind::InheritsFrom
        ) && let Some(&parent_name) = names_by_id.get(e.to_id.as_str())
        {
            let entry = map.entry(e.from_id.clone()).or_default();
            if !entry.is_empty() {
                entry.push(' ');
            }
            entry.push_str(parent_name);
        }
    }
    map
}

#[allow(clippy::too_many_arguments)]
fn ensure_tx_node(
    fn_node: &ExtractedNode,
    file_path: &str,
    scope_name: &str,
    sub_kind: &str,
    framework: &str,
    read_only: bool,
    existing_ids: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
    new_nodes: &mut Vec<ExtractedNode>,
    new_edges: &mut Vec<ExtractedEdge>,
) -> String {
    let tx_id = format!("ws:tx:{sub_kind}:{file_path}:{scope_name}");
    if existing_ids.insert(tx_id.clone()) {
        let mut tx_node = ExtractedNode::new(&tx_id, NodeKind::Transaction, scope_name)
            .with_path(file_path)
            .with_file_path(file_path)
            .with_prop("transaction_kind", json!(sub_kind))
            .with_prop("framework", json!(framework))
            .with_prop("is_read_only", json!(read_only))
            .with_prop("is_semantic_entity", json!(true));
        if let (Some(sl), Some(el)) = (
            prop(fn_node, "start_line").and_then(|v| v.as_u64()),
            prop(fn_node, "end_line").and_then(|v| v.as_u64()),
        ) {
            tx_node = tx_node.with_line_range(sl as u32, el as u32);
        }
        new_nodes.push(tx_node);
        if !file_path.is_empty() {
            push_unique(
                &tx_id,
                &ids::file_id(file_path),
                RelationshipKind::DeclaredIn,
                seen_edges,
                new_edges,
            );
        }
    }
    tx_id
}

fn attach_root_tx(
    fn_id: &str,
    tx_id: &str,
    root_tx_by_fn: &mut FxHashMap<String, Vec<String>>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
    new_edges: &mut Vec<ExtractedEdge>,
) {
    push_unique(tx_id, fn_id, RelationshipKind::Wraps, seen_edges, new_edges);
    push_unique(
        fn_id,
        tx_id,
        RelationshipKind::ExecutesInTx,
        seen_edges,
        new_edges,
    );
    let list = root_tx_by_fn.entry(fn_id.to_owned()).or_default();
    if !list.iter().any(|existing| existing == tx_id) {
        list.push(tx_id.to_owned());
    }
}

fn propagate_downstream_tx(
    root_tx_by_fn: &FxHashMap<String, Vec<String>>,
    non_test_fns: &FxHashMap<&str, Option<&str>>,
    edges: &[ExtractedEdge],
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
    new_edges: &mut Vec<ExtractedEdge>,
) {
    let mut callees_by_caller: FxHashMap<&str, Vec<&str>> = FxHashMap::default();
    for e in edges {
        if e.kind == RelationshipKind::Calls
            && non_test_fns.contains_key(e.from_id.as_str())
            && non_test_fns.contains_key(e.to_id.as_str())
        {
            callees_by_caller
                .entry(e.from_id.as_str())
                .or_default()
                .push(e.to_id.as_str());
        }
    }

    let mut queue: VecDeque<(&str, &str, u8)> = VecDeque::new();
    let mut visited: FxHashSet<(&str, &str)> = FxHashSet::default();

    for (fn_id, tx_list) in root_tx_by_fn {
        for tx_id in tx_list {
            if visited.insert((fn_id.as_str(), tx_id.as_str())) {
                queue.push_back((fn_id.as_str(), tx_id.as_str(), 0));
            }
        }
    }

    while let Some((curr_fn, tx_id, depth)) = queue.pop_front() {
        if depth >= MAX_PROPAGATION_HOPS {
            continue;
        }
        let Some(next_fns) = callees_by_caller.get(curr_fn) else {
            continue;
        };
        for &next_fn in next_fns {
            if visited.insert((next_fn, tx_id)) {
                push_unique(
                    next_fn,
                    tx_id,
                    RelationshipKind::ExecutesInTx,
                    seen_edges,
                    new_edges,
                );
                queue.push_back((next_fn, tx_id, depth + 1));
            }
        }
    }
}

fn push_unique(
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

fn has_declarative_tx(attrs: &[&str]) -> Option<bool> {
    for attr in attrs {
        let trimmed = attr.trim().trim_start_matches('@');
        if trimmed.starts_with("Transactional") || trimmed.starts_with("Transaction") {
            let ro = trimmed.contains("readOnly") || trimmed.contains("ReadOnly");
            return Some(ro);
        }
    }
    None
}

fn has_ambient_tx(calls: &[&str]) -> bool {
    calls.iter().any(|c| c.contains("TransactionScope"))
}

fn has_explicit_tx(
    calls: &[&str],
    profile: &ce_parsers_shared::LanguageSemanticProfile,
) -> bool {
    for &raw in calls {
        if raw.contains("DB::transaction") || raw.contains("$transaction") {
            return true;
        }
        let (recv, method) = split_receiver_and_method(raw);
        if profile.explicit_tx_methods.contains(&method) {
            return true;
        }
        if let Some(r) = recv {
            let r_lower = r.to_ascii_lowercase();
            let m_lower = method.to_ascii_lowercase();
            if CONTEXTUAL_TX_METHODS.contains(&m_lower.as_str())
                && profile.contextual_tx_receivers.contains(&r_lower.as_str())
            {
                return true;
            }
        }
    }
    false
}
