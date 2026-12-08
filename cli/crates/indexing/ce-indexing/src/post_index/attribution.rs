//! Layer 5 semantic edge normalization and endpoint attribution:
//! - Rewrites `Function -[:QUERIES_DB]-> Query` to `Query -[:ACCESSED_BY]-> Function` (matching C#).
//! - Lifts `Function/Type/File -[:EXPOSES]-> Endpoint` to `OwnerWorkload -[:EXPOSES]-> Endpoint`
//!   while preserving `Endpoint -[:EXPOSED_BY]-> Function/Type/File`.
//! - Lifts `Function/Type -[:USES_DB]-> Database` to `OwnerWorkload -[:USES_DB]-> Database`.
//! - Runs bounded BFS from each `Endpoint` through `ExposedBy -> Calls` (depth <= 6) to emit
//!   `Endpoint -[:ATTRIBUTED_TO]-> Query | ExternalService | Topic`.

use std::collections::VecDeque;

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{ExtractedEdge, ExtractedNode};
use rustc_hash::{FxHashMap, FxHashSet};

const MAX_ATTRIBUTION_DEPTH: u8 = 6;
const MAX_ATTRIBUTED_TARGETS_PER_ENDPOINT: usize = 256;

fn is_workload_kind(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Service
            | NodeKind::App
            | NodeKind::Worker
            | NodeKind::CliTool
            | NodeKind::Library
            | NodeKind::SharedLibrary
            | NodeKind::TestSuite
    )
}

/// Normalizes code-extracted `Endpoint` display names from `"GET /route"` to canonical C# `"GET:/route"`.
fn normalize_endpoint_names(
    nodes: &mut [ExtractedNode],
    registry: &ce_parsers_shared::ParserRegistry,
) {
    for n in nodes.iter_mut() {
        if n.kind != NodeKind::Endpoint {
            continue;
        }
        let fp = n.file_path.as_deref().or(n.path.as_deref()).unwrap_or("");
        if !registry.is_code_file(fp) {
            continue;
        }
        if let Some((verb_str, rest)) = n.name.split_once(' ')
            && let Some(verb) = ce_ontology::EndpointVerb::from_token_ci(verb_str)
            && !rest.is_empty()
        {
            n.name = format!("{}:{rest}", verb.as_str());
        }
    }
}

const PROP_IS_SCHEDULER_JOB: &str = "is_scheduler_job";
const PROP_ENTRYPOINT_KIND: &str = "entrypoint_kind";
const PROP_KIND: &str = "kind";
const PROP_PROVIDER: &str = "provider";
const VAL_CF_WORKER_MAIN: &str = "cloudflare_worker_main";
const VAL_CF_CRON: &str = "cloudflare-cron";
const PREFIX_CF_WORKER_EP: &str = "cf_worker_";

const PROP_EVIDENCE_IDS: &str = "evidence_ids";
const PROP_EVIDENCE_COUNT: &str = "evidence_count";

fn merge_provenance_props(dst: &mut ExtractedEdge, src: &ExtractedEdge) {
    let mut ev_list: Vec<String> = dst
        .properties
        .iter()
        .find(|(k, _)| k == PROP_EVIDENCE_IDS)
        .and_then(|(_, v)| v.as_str())
        .and_then(|s| serde_json::from_str::<Vec<String>>(s).ok())
        .unwrap_or_default();
    if let Some(src_ev) = src
        .properties
        .iter()
        .find(|(k, _)| k == PROP_EVIDENCE_IDS)
        .and_then(|(_, v)| v.as_str())
        .and_then(|s| serde_json::from_str::<Vec<String>>(s).ok())
    {
        for item in src_ev {
            if !ev_list.contains(&item) {
                ev_list.push(item);
            }
        }
    }
    if !ev_list.is_empty() {
        let count_str = ev_list.len().to_string();
        let json_str = serde_json::to_string(&ev_list).unwrap_or_default();
        upsert_edge_prop(dst, PROP_EVIDENCE_IDS, serde_json::Value::String(json_str));
        upsert_edge_prop(dst, PROP_EVIDENCE_COUNT, serde_json::Value::String(count_str));
    }
    for (k, v) in &src.properties {
        if k == PROP_EVIDENCE_IDS || k == PROP_EVIDENCE_COUNT {
            continue;
        }
        if let Some((_, existing_v)) = dst.properties.iter_mut().find(|(dk, _)| dk == k) {
            if (k == "reason"
                && existing_v.as_str() == Some("runtime_host")
                && v.as_str() == Some("runtime_http"))
                || (k == "source_dep"
                    && existing_v
                        .as_str()
                        .is_some_and(|s| s.starts_with("http-route:"))
                    && v.as_str()
                        .is_some_and(|s| !s.is_empty() && !s.starts_with("http-route:")))
            {
                *existing_v = v.clone();
            }
        } else {
            dst.properties.push((k.clone(), v.clone()));
        }
    }
}

fn upsert_edge_prop(edge: &mut ExtractedEdge, key: &str, val: serde_json::Value) {
    if let Some((_, slot)) = edge.properties.iter_mut().find(|(k, _)| k == key) {
        *slot = val;
    } else {
        edge.properties.push((key.to_owned(), val));
    }
}

fn should_prune_synthetic_entrypoint_or_job(n: &ExtractedNode) -> bool {
    if n.kind == NodeKind::EntryPoint {
        if n.prop(PROP_IS_SCHEDULER_JOB).and_then(|v| v.as_bool()) == Some(true) {
            return true;
        }
        if n.prop(PROP_KIND).and_then(|v| v.as_str()) == Some(VAL_CF_WORKER_MAIN) {
            return true;
        }
        if n.prop(PROP_ENTRYPOINT_KIND)
            .and_then(|v| v.as_str())
            .is_some_and(|k| k.starts_with(PREFIX_CF_WORKER_EP))
        {
            return true;
        }
    } else if n.kind == NodeKind::Job
        && n.prop(PROP_PROVIDER).and_then(|v| v.as_str()) == Some(VAL_CF_CRON)
    {
        return true;
    }
    false
}

pub(super) fn normalize_and_attribute(
    nodes: &mut Vec<ExtractedNode>,
    edges: &mut Vec<ExtractedEdge>,
    registry: &ce_parsers_shared::ParserRegistry,
) {
    let mut pruned_job_ep_ids: FxHashSet<String> = FxHashSet::default();
    nodes.retain(|n| {
        if should_prune_synthetic_entrypoint_or_job(n) {
            pruned_job_ep_ids.insert(n.id.clone());
            return false;
        }
        true
    });
    if !pruned_job_ep_ids.is_empty() {
        edges.retain(|e| {
            !pruned_job_ep_ids.contains(&e.from_id) && !pruned_job_ep_ids.contains(&e.to_id)
        });
    }

    normalize_endpoint_names(nodes, registry);
    normalize_and_prune_topics(nodes, edges);
    consolidate_generic_queue_topics(nodes, edges);
    super::db_resources::materialize_databases_and_sql_hierarchy(nodes, edges);
    let mut node_kind: FxHashMap<&str, NodeKind> =
        FxHashMap::with_capacity_and_hasher(nodes.len(), Default::default());
    let mut node_file: FxHashMap<&str, &str> = FxHashMap::default();
    let mut file_id_by_path: FxHashMap<&str, &str> = FxHashMap::default();
    let mut endpoints: Vec<&str> = Vec::new();

    for n in nodes.iter() {
        let id = n.id.as_str();
        node_kind.insert(id, n.kind);
        let fp = n.file_path.as_deref().or(n.path.as_deref()).unwrap_or("");
        if !fp.is_empty() {
            node_file.insert(id, fp);
        }
        if n.kind == NodeKind::File && !fp.is_empty() {
            file_id_by_path.insert(fp, id);
        } else if n.kind == NodeKind::Endpoint {
            endpoints.push(id);
        }
    }

    // Map `Project -> Workload` via `Workload -[:IMPLEMENTED_BY]-> Project`,
    // and `File -> Project` via `Project -[:CONTAINS]-> File` (borrowing keys from `nodes`).
    let mut project_to_workload: FxHashMap<&str, &str> = FxHashMap::default();
    let mut file_to_project: FxHashMap<&str, &str> = FxHashMap::default();
    let mut workload_to_project: FxHashMap<&str, &str> = FxHashMap::default();
    for e in edges.iter() {
        let Some((&from_key, &fk)) = node_kind.get_key_value(e.from_id.as_str()) else {
            continue;
        };
        let Some((&to_key, &tk)) = node_kind.get_key_value(e.to_id.as_str()) else {
            continue;
        };
        if e.kind == RelationshipKind::ImplementedBy
            && is_workload_kind(fk)
            && tk == NodeKind::Project
        {
            project_to_workload.entry(to_key).or_insert(from_key);
            workload_to_project.entry(from_key).or_insert(to_key);
        } else if e.kind == RelationshipKind::Contains
            && fk == NodeKind::Project
            && tk == NodeKind::File
        {
            file_to_project.entry(to_key).or_insert(from_key);
        }
    }

    let owner_project_of = |node_id: &str| -> Option<&str> {
        if let Some((&k, &NodeKind::Project)) = node_kind.get_key_value(node_id) {
            return Some(k);
        }
        if let Some(&pid) = workload_to_project.get(node_id) {
            return Some(pid);
        }
        if let Some(&pid) = file_to_project.get(node_id) {
            return Some(pid);
        }
        let fp = node_file.get(node_id).copied()?;
        let fid = file_id_by_path.get(fp).copied()?;
        file_to_project.get(fid).copied()
    };

    let owner_workload_of = |node_id: &str| -> Option<&str> {
        if let Some(&wl) = project_to_workload.get(node_id) {
            return Some(wl);
        }
        let fp = node_file.get(node_id).copied()?;
        let fid = file_id_by_path.get(fp).copied()?;
        let pid = file_to_project.get(fid).copied()?;
        project_to_workload.get(pid).copied()
    };

    // 1. Rewrite `QueriesDb`, lift `Exposes` and `UsesDb` to owning Workload.
    let mut rewritten: Vec<ExtractedEdge> = Vec::with_capacity(edges.len());
    let mut seen: FxHashMap<(String, String, RelationshipKind), usize> =
        FxHashMap::with_capacity_and_hasher(edges.len(), Default::default());

    let mut push_unique = |e: ExtractedEdge, out: &mut Vec<ExtractedEdge>| {
        if e.from_id == e.to_id {
            return;
        }
        let key = (e.from_id.clone(), e.to_id.clone(), e.kind);
        if let Some(&idx) = seen.get(&key) {
            if matches!(e.kind, RelationshipKind::ServiceCall | RelationshipKind::UsesDb) {
                merge_provenance_props(&mut out[idx], &e);
            }
        } else {
            seen.insert(key, out.len());
            out.push(e);
        }
    };

    for e in edges.drain(..) {
        let fk = node_kind.get(e.from_id.as_str()).copied();
        let tk = node_kind.get(e.to_id.as_str()).copied();

        match e.kind {
            RelationshipKind::QueriesDb => {
                // C# represents Function -> Query strictly as `Query -[:ACCESSED_BY]-> Function`.
                push_unique(
                    ExtractedEdge::new(&e.to_id, &e.from_id, RelationshipKind::AccessedBy),
                    &mut rewritten,
                );
            }
            RelationshipKind::PersistedIn if tk == Some(NodeKind::Table) => {
                // C# `ResolvePersistedInReference` materializes `Table -[:IMPLEMENTED_BY]-> Type` + `AccessedBy`.
                push_unique(
                    ExtractedEdge::new(&e.to_id, &e.from_id, RelationshipKind::ImplementedBy),
                    &mut rewritten,
                );
                push_unique(
                    ExtractedEdge::new(&e.to_id, &e.from_id, RelationshipKind::AccessedBy),
                    &mut rewritten,
                );
            }
            RelationshipKind::AccessesTable if tk == Some(NodeKind::Table) => {
                push_unique(
                    ExtractedEdge::new(&e.to_id, &e.from_id, RelationshipKind::AccessedBy),
                    &mut rewritten,
                );
            }
            RelationshipKind::Exposes | RelationshipKind::ExposesEndpoint
                if tk == Some(NodeKind::Endpoint) && !fk.is_some_and(is_workload_kind) =>
            {
                // Preserve handler link as `Endpoint -[:EXPOSED_BY]-> Handler` (only for Type / Function, never File)
                if fk != Some(NodeKind::File) {
                    push_unique(
                        ExtractedEdge::new(&e.to_id, &e.from_id, RelationshipKind::ExposedBy),
                        &mut rewritten,
                    );
                }
                // Lift `Exposes` to `OwnerWorkload -[:EXPOSES]-> Endpoint`
                if let Some(wl_id) =
                    owner_workload_of(&e.to_id).or_else(|| owner_workload_of(&e.from_id))
                {
                    push_unique(
                        ExtractedEdge::new(wl_id, &e.to_id, RelationshipKind::Exposes),
                        &mut rewritten,
                    );
                }
            }
            RelationshipKind::UsesDb | RelationshipKind::ReadsFrom | RelationshipKind::WritesTo
                if tk == Some(NodeKind::Database) =>
            {
                if fk == Some(NodeKind::Project) {
                    if let Some(&wl_id) = project_to_workload.get(e.from_id.as_str()) {
                        let mut lifted = ExtractedEdge::new(wl_id, &e.to_id, RelationshipKind::UsesDb);
                        lifted.properties = e.properties.clone();
                        push_unique(lifted, &mut rewritten);
                    }
                    push_unique(e, &mut rewritten);
                } else if fk.is_some_and(is_workload_kind) {
                    if let Some(&pid) = workload_to_project.get(e.from_id.as_str()) {
                        let mut lifted = ExtractedEdge::new(pid, &e.to_id, RelationshipKind::UsesDb);
                        lifted.properties = e.properties.clone();
                        push_unique(lifted, &mut rewritten);
                    }
                    push_unique(e, &mut rewritten);
                } else {
                    if let Some(wl_id) = owner_workload_of(&e.from_id) {
                        let mut lifted = ExtractedEdge::new(wl_id, &e.to_id, RelationshipKind::UsesDb);
                        lifted.properties = e.properties.clone();
                        push_unique(lifted, &mut rewritten);
                    }
                    if let Some(pid) = owner_project_of(&e.from_id) {
                        let mut lifted = ExtractedEdge::new(pid, &e.to_id, RelationshipKind::UsesDb);
                        lifted.properties = e.properties.clone();
                        push_unique(lifted, &mut rewritten);
                    }
                    if e.kind != RelationshipKind::UsesDb {
                        push_unique(e, &mut rewritten);
                    }
                }
            }
            RelationshipKind::ServiceCall => {
                if fk.is_some_and(is_workload_kind) {
                    if tk.is_some_and(is_workload_kind)
                        && let (Some(&fp), Some(&tp)) = (
                            workload_to_project.get(e.from_id.as_str()),
                            workload_to_project.get(e.to_id.as_str()),
                        )
                        && fp != tp
                    {
                        let mut lifted = ExtractedEdge::new(fp, tp, RelationshipKind::ServiceCall);
                        lifted.properties = e.properties.clone();
                        push_unique(lifted, &mut rewritten);
                    } else if tk == Some(NodeKind::Project)
                        && let Some(&fp) = workload_to_project.get(e.from_id.as_str())
                        && fp != e.to_id.as_str()
                    {
                        let mut lifted = ExtractedEdge::new(fp, &e.to_id, RelationshipKind::ServiceCall);
                        lifted.properties = e.properties.clone();
                        push_unique(lifted, &mut rewritten);
                    }
                    push_unique(e, &mut rewritten);
                } else if fk == Some(NodeKind::Project) && tk == Some(NodeKind::Project) {
                    if let (Some(&fw), Some(&tw)) = (
                        project_to_workload.get(e.from_id.as_str()),
                        project_to_workload.get(e.to_id.as_str()),
                    )
                        && fw != tw
                    {
                        let mut lifted = ExtractedEdge::new(fw, tw, RelationshipKind::ServiceCall);
                        lifted.properties = e.properties.clone();
                        push_unique(lifted, &mut rewritten);
                    }
                    push_unique(e, &mut rewritten);
                } else {
                    if fk == Some(NodeKind::Function) && tk == Some(NodeKind::ExternalService) {
                        push_unique(
                            ExtractedEdge::new(&e.to_id, &e.from_id, RelationshipKind::CalledBy),
                            &mut rewritten,
                        );
                    }
                    let mapped_to_wl = if tk == Some(NodeKind::Project) {
                        project_to_workload
                            .get(e.to_id.as_str())
                            .copied()
                            .unwrap_or(e.to_id.as_str())
                    } else {
                        e.to_id.as_str()
                    };
                    if let Some(wl_id) = owner_workload_of(&e.from_id)
                        && wl_id != mapped_to_wl
                    {
                        let mut lifted = ExtractedEdge::new(wl_id, mapped_to_wl, RelationshipKind::ServiceCall);
                        lifted.properties = e.properties.clone();
                        push_unique(lifted, &mut rewritten);
                    }
                    let target_proj = if tk == Some(NodeKind::Project) {
                        Some(e.to_id.as_str())
                    } else if tk.is_some_and(is_workload_kind) {
                        workload_to_project.get(e.to_id.as_str()).copied()
                    } else {
                        None
                    };
                    if let (Some(fp), Some(tp)) = (owner_project_of(&e.from_id), target_proj)
                        && fp != tp
                    {
                        let mut lifted = ExtractedEdge::new(fp, tp, RelationshipKind::ServiceCall);
                        lifted.properties = e.properties.clone();
                        push_unique(lifted, &mut rewritten);
                    }
                }
            }
            RelationshipKind::CallsEndpoint
                if !fk.is_some_and(is_workload_kind) && tk == Some(NodeKind::Endpoint) =>
            {
                if let (Some(from_wl), Some(to_wl)) =
                    (owner_workload_of(&e.from_id), owner_workload_of(&e.to_id))
                    && from_wl != to_wl
                {
                    push_unique(
                        ExtractedEdge::new(from_wl, to_wl, RelationshipKind::ServiceCall),
                        &mut rewritten,
                    );
                }
                if let (Some(from_p), Some(to_p)) =
                    (owner_project_of(&e.from_id), owner_project_of(&e.to_id))
                    && from_p != to_p
                {
                    push_unique(
                        ExtractedEdge::new(from_p, to_p, RelationshipKind::ServiceCall),
                        &mut rewritten,
                    );
                }
                push_unique(e, &mut rewritten);
            }
            RelationshipKind::Publishes | RelationshipKind::PublishesTo | RelationshipKind::Produces => {
                if e.kind == RelationshipKind::Produces && tk == Some(NodeKind::Package) {
                    push_unique(e, &mut rewritten);
                } else {
                    push_unique(
                        ExtractedEdge::new(&e.from_id, &e.to_id, RelationshipKind::PublishesTo),
                        &mut rewritten,
                    );
                    if tk == Some(NodeKind::Topic) {
                        push_unique(
                            ExtractedEdge::new(&e.to_id, &e.from_id, RelationshipKind::PublishedBy),
                            &mut rewritten,
                        );
                        if !fk.is_some_and(is_workload_kind)
                            && let Some(wl_id) = owner_workload_of(&e.from_id)
                        {
                            push_unique(
                                ExtractedEdge::new(wl_id, &e.to_id, RelationshipKind::PublishesTo),
                                &mut rewritten,
                            );
                            push_unique(
                                ExtractedEdge::new(&e.to_id, wl_id, RelationshipKind::PublishedBy),
                                &mut rewritten,
                            );
                        }
                    }
                }
            }
            RelationshipKind::Consumes | RelationshipKind::SubscribesTo => {
                push_unique(
                    ExtractedEdge::new(&e.from_id, &e.to_id, RelationshipKind::SubscribesTo),
                    &mut rewritten,
                );
                if tk == Some(NodeKind::Topic) {
                    push_unique(
                        ExtractedEdge::new(&e.to_id, &e.from_id, RelationshipKind::SubscribedBy),
                        &mut rewritten,
                    );
                    if !fk.is_some_and(is_workload_kind)
                        && let Some(wl_id) = owner_workload_of(&e.from_id)
                    {
                        push_unique(
                            ExtractedEdge::new(wl_id, &e.to_id, RelationshipKind::SubscribesTo),
                            &mut rewritten,
                        );
                        push_unique(
                            ExtractedEdge::new(&e.to_id, wl_id, RelationshipKind::SubscribedBy),
                            &mut rewritten,
                        );
                    }
                }
            }
            RelationshipKind::Defines => {
                push_unique(
                    ExtractedEdge::new(&e.from_id, &e.to_id, RelationshipKind::Declares),
                    &mut rewritten,
                );
            }
            RelationshipKind::Instantiates if tk == Some(NodeKind::Type) => {
                push_unique(
                    ExtractedEdge::new(&e.from_id, &e.to_id, RelationshipKind::UsesType),
                    &mut rewritten,
                );
            }
            RelationshipKind::Instantiates if tk == Some(NodeKind::Function) => {
                push_unique(
                    ExtractedEdge::new(&e.from_id, &e.to_id, RelationshipKind::Calls),
                    &mut rewritten,
                );
            }
            RelationshipKind::HasEntrypoint
                if tk == Some(NodeKind::EntryPoint) && fk != Some(NodeKind::Project) =>
            {
                if let Some(pid) =
                    owner_project_of(&e.to_id).or_else(|| owner_project_of(&e.from_id))
                {
                    push_unique(
                        ExtractedEdge::new(pid, &e.to_id, RelationshipKind::HasEntrypoint),
                        &mut rewritten,
                    );
                    push_unique(
                        ExtractedEdge::new(&e.to_id, pid, RelationshipKind::BelongsTo),
                        &mut rewritten,
                    );
                }
            }
            RelationshipKind::Contains
                if fk == Some(NodeKind::Project) && tk == Some(NodeKind::EntryPoint) =>
            {
                push_unique(
                    ExtractedEdge::new(&e.from_id, &e.to_id, RelationshipKind::HasEntrypoint),
                    &mut rewritten,
                );
            }
            RelationshipKind::ExecutesInTx if tk == Some(NodeKind::Transaction) => {
                push_unique(
                    ExtractedEdge::new(&e.to_id, &e.from_id, RelationshipKind::Wraps),
                    &mut rewritten,
                );
                push_unique(e, &mut rewritten);
            }
            RelationshipKind::Triggers if fk == Some(NodeKind::Endpoint) && tk == Some(NodeKind::Function) => {
                push_unique(
                    ExtractedEdge::new(&e.from_id, &e.to_id, RelationshipKind::ExposedBy),
                    &mut rewritten,
                );
                push_unique(e, &mut rewritten);
            }
            _ => push_unique(e, &mut rewritten),
        }
    }

    // 2. Build call & semantic-target adjacency for Endpoint attribution.
    let mut call_adj: FxHashMap<String, Vec<String>> = FxHashMap::default();
    let mut ep_handlers: FxHashMap<String, Vec<String>> = FxHashMap::default();
    let mut fn_targets: FxHashMap<String, Vec<String>> = FxHashMap::default();

    for e in &rewritten {
        let fk = node_kind.get(e.from_id.as_str()).copied();
        let tk = node_kind.get(e.to_id.as_str()).copied();

        match e.kind {
            RelationshipKind::ExposedBy if fk == Some(NodeKind::Endpoint) => {
                ep_handlers
                    .entry(e.from_id.clone())
                    .or_default()
                    .push(e.to_id.clone());
            }
            RelationshipKind::ImplementedBy if fk == Some(NodeKind::Endpoint) => {
                ep_handlers
                    .entry(e.from_id.clone())
                    .or_default()
                    .push(e.to_id.clone());
            }
            RelationshipKind::Calls => {
                if tk == Some(NodeKind::ExternalService) {
                    fn_targets
                        .entry(e.from_id.clone())
                        .or_default()
                        .push(e.to_id.clone());
                } else {
                    call_adj
                        .entry(e.from_id.clone())
                        .or_default()
                        .push(e.to_id.clone());
                }
            }
            RelationshipKind::ServiceCall if tk == Some(NodeKind::ExternalService) => {
                fn_targets
                    .entry(e.from_id.clone())
                    .or_default()
                    .push(e.to_id.clone());
            }
            RelationshipKind::CalledBy if fk == Some(NodeKind::ExternalService) => {
                fn_targets
                    .entry(e.to_id.clone())
                    .or_default()
                    .push(e.from_id.clone());
            }
            RelationshipKind::AccessedBy if fk == Some(NodeKind::Query) => {
                // `Query -[:ACCESSED_BY]-> Function` => Function accesses Query
                fn_targets
                    .entry(e.to_id.clone())
                    .or_default()
                    .push(e.from_id.clone());
            }
            RelationshipKind::PublishesTo | RelationshipKind::SubscribesTo
                if tk == Some(NodeKind::Topic) =>
            {
                fn_targets
                    .entry(e.from_id.clone())
                    .or_default()
                    .push(e.to_id.clone());
            }
            _ => {}
        }
    }

    // 3. BFS from each Endpoint to emit `Endpoint -[:ATTRIBUTED_TO]-> Query | ExternalService | Topic`.
    let mut attr_edges: Vec<ExtractedEdge> = Vec::new();
    let mut visited: FxHashSet<&str> = FxHashSet::default();
    let mut queue: VecDeque<(&str, u8)> = VecDeque::new();

    for ep_id in endpoints {
        let Some(handlers) = ep_handlers.get(ep_id) else {
            continue;
        };
        visited.clear();
        queue.clear();
        let mut emitted_for_ep = 0usize;

        for h in handlers {
            if visited.insert(h.as_str()) {
                queue.push_back((h.as_str(), 0));
            }
        }

        while let Some((curr, depth)) = queue.pop_front() {
            if let Some(targets) = fn_targets.get(curr) {
                for tgt in targets {
                    if emitted_for_ep >= MAX_ATTRIBUTED_TARGETS_PER_ENDPOINT {
                        break;
                    }
                    if ep_id != tgt.as_str()
                        && seen
                            .insert(
                                (
                                    ep_id.to_owned(),
                                    tgt.clone(),
                                    RelationshipKind::AttributedTo,
                                ),
                                usize::MAX,
                            )
                            .is_none()
                    {
                        attr_edges.push(ExtractedEdge::new(
                            ep_id,
                            tgt.as_str(),
                            RelationshipKind::AttributedTo,
                        ));
                        emitted_for_ep += 1;
                    }
                }
            }
            if emitted_for_ep >= MAX_ATTRIBUTED_TARGETS_PER_ENDPOINT {
                break;
            }
            if depth < MAX_ATTRIBUTION_DEPTH
                && let Some(callees) = call_adj.get(curr)
            {
                for next in callees {
                    if visited.insert(next.as_str()) {
                        queue.push_back((next.as_str(), depth + 1));
                    }
                }
            }
        }
    }

    rewritten.append(&mut attr_edges);
    *edges = rewritten;
    consolidate_redundant_abstract_databases(nodes, edges);
    upgrade_endpoint_exposing_project_roles(nodes, edges);
}

fn upgrade_endpoint_exposing_project_roles(nodes: &mut [ExtractedNode], edges: &[ExtractedEdge]) {
    let mut non_svc_workloads: FxHashSet<&str> = FxHashSet::default();
    for n in nodes.iter() {
        if matches!(n.kind, NodeKind::App | NodeKind::Worker | NodeKind::CliTool) {
            non_svc_workloads.insert(n.id.as_str());
        }
    }
    if non_svc_workloads.is_empty() {
        return;
    }
    let mut exposing_wls: FxHashSet<&str> = FxHashSet::default();
    let mut wl_to_proj: FxHashMap<&str, &str> = FxHashMap::default();
    for e in edges {
        if e.kind == RelationshipKind::Exposes
            && non_svc_workloads.contains(e.from_id.as_str())
            && e.to_id.starts_with("ws:ep:")
        {
            exposing_wls.insert(e.from_id.as_str());
        } else if e.kind == RelationshipKind::ImplementedBy
            && non_svc_workloads.contains(e.from_id.as_str())
            && e.to_id.starts_with(PREFIX_WS_PROJ)
        {
            wl_to_proj.insert(e.from_id.as_str(), e.to_id.as_str());
        }
    }
    if exposing_wls.is_empty() {
        return;
    }
    let target_projs: FxHashSet<String> = exposing_wls
        .into_iter()
        .filter_map(|wl| wl_to_proj.get(wl).map(|&p| p.to_owned()))
        .collect();
    let svc_role = NodeKind::Service.label();
    for n in nodes.iter_mut() {
        if n.kind == NodeKind::Project && target_projs.contains(&n.id) {
            let mut sec: Vec<String> = n
                .prop("secondary_roles")
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())
                .unwrap_or_default();
            if !sec.iter().any(|r| r == svc_role) {
                sec.insert(0, svc_role.to_owned());
                n.set_prop("secondary_roles", serde_json::json!(sec));
            }
            let mut all: Vec<String> = n
                .prop("all_roles")
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())
                .unwrap_or_default();
            if !all.iter().any(|r| r == svc_role) {
                let insert_idx = usize::from(!all.is_empty());
                all.insert(insert_idx, svc_role.to_owned());
                n.set_prop("all_roles", serde_json::json!(all));
            }
        }
    }
}

const PROP_BROKER: &str = "broker";
const PROP_BROKER_TYPE: &str = "broker_type";
const VAL_GENERIC_QUEUE: &str = "queue";
const PROP_EXTENSION: &str = "extension";
const PROP_ENGINE: &str = "engine";
const PROP_SCHEMA: &str = "schema";
const PROP_DB_TYPE: &str = "db_type";
const PROP_FROM_CONFIG: &str = "from_config";
const PROP_FROM_MANIFEST: &str = "from_manifest";
const PROP_OWNER_PROJECT_ID: &str = "owner_project_id";
const PREFIX_WS_PROJ: &str = "ws:p:";
const REL_PARENT_PREFIX: &str = "../";
const SCHEMA_DEFAULT: &str = "default";
const VAL_GENERIC: &str = "generic";
const VAL_RELATIONAL_ORM: &str = "relational_orm";
const SUFFIX_GCP_SUB: &str = "-sub";

fn collect_project_dirs(nodes: &[ExtractedNode]) -> Vec<(String, String)> {
    let mut proj_dirs: Vec<(String, String)> = Vec::new();
    for n in nodes {
        if n.kind == NodeKind::Project
            && let Some(p) = n.path.as_deref()
            && !p.is_empty()
            && !p.starts_with(REL_PARENT_PREFIX)
        {
            proj_dirs.push((p.trim_end_matches('/').to_owned(), n.id.clone()));
        }
    }
    proj_dirs.sort_by_key(|a| std::cmp::Reverse(a.0.len()));
    proj_dirs
}

fn find_proj_for_file<'a>(proj_dirs: &'a [(String, String)], fp: &str) -> Option<&'a str> {
    if fp.is_empty() {
        return None;
    }
    for (dir, pid) in proj_dirs {
        if fp == dir.as_str()
            || (fp.len() > dir.len()
                && fp.as_bytes().get(dir.len()) == Some(&b'/')
                && fp.starts_with(dir.as_str()))
        {
            return Some(pid.as_str());
        }
    }
    None
}

fn collect_inferred_topic_brokers(
    nodes: &[ExtractedNode],
    edges: &[ExtractedEdge],
) -> (
    Vec<(String, ce_ontology::BrokerKind)>,
    FxHashMap<String, ce_ontology::BrokerKind>,
) {
    let mut proj_to_wl: FxHashMap<String, String> = FxHashMap::default();
    for e in edges {
        if e.kind == RelationshipKind::ImplementedBy && e.to_id.starts_with(PREFIX_WS_PROJ) {
            proj_to_wl.insert(e.to_id.clone(), e.from_id.clone());
        }
    }
    let mut owner_broker: FxHashMap<String, ce_ontology::BrokerKind> = FxHashMap::default();
    for e in edges {
        if e.kind == RelationshipKind::DependsOn
            && let Some(b) = crate::projects::infer_broker_from_package_id(&e.to_id)
        {
            owner_broker.entry(e.from_id.clone()).or_insert(b);
            if let Some(wl) = proj_to_wl.get(&e.from_id) {
                owner_broker.entry(wl.clone()).or_insert(b);
            }
        }
    }
    let proj_dirs: Vec<(String, ce_ontology::BrokerKind)> = collect_project_dirs(nodes)
        .into_iter()
        .filter_map(|(dir, pid)| owner_broker.get(&pid).copied().map(|b| (dir, b)))
        .collect();

    let mut topic_inferred_broker: FxHashMap<String, ce_ontology::BrokerKind> = FxHashMap::default();
    for e in edges {
        if matches!(
            e.kind,
            RelationshipKind::Publishes
                | RelationshipKind::PublishesTo
                | RelationshipKind::Produces
                | RelationshipKind::Consumes
                | RelationshipKind::SubscribesTo
        ) && let Some(&b) = owner_broker.get(&e.from_id)
        {
            topic_inferred_broker.entry(e.to_id.clone()).or_insert(b);
        }
    }
    (proj_dirs, topic_inferred_broker)
}

/// Prunes in-process/WebSocket `eventemitter` & `socketio` `Topic` nodes, canonicalizes
/// `pubsub` -> `gcp` broker prefix & IDs, and populates `broker_type` on all `Topic` nodes.
fn normalize_and_prune_topics(
    nodes: &mut Vec<ExtractedNode>,
    edges: &mut Vec<ExtractedEdge>,
) {
    use ce_ontology::BrokerKind;
    let (proj_dirs, topic_inferred_broker) = collect_inferred_topic_brokers(nodes, edges);
    let infer_broker_by_path = |fp: &str| -> Option<BrokerKind> {
        for (dir, b) in &proj_dirs {
            if fp == dir.as_str()
                || (fp.len() > dir.len()
                    && fp.as_bytes().get(dir.len()) == Some(&b'/')
                    && fp.starts_with(dir.as_str()))
            {
                return Some(*b);
            }
        }
        None
    };

    let mut pruned_topics: FxHashSet<String> = FxHashSet::default();
    let mut topic_remap: FxHashMap<String, String> = FxHashMap::default();
    let mut existing_ids: FxHashSet<String> = nodes.iter().map(|n| n.id.clone()).collect();

    nodes.retain_mut(|n| {
        if n.kind != NodeKind::Topic {
            return true;
        }
        let raw_broker = n
            .prop(PROP_BROKER)
            .or_else(|| n.prop(PROP_BROKER_TYPE))
            .and_then(|v| v.as_str())
            .unwrap_or(VAL_GENERIC_QUEUE)
            .to_ascii_lowercase();
        let parsed = BrokerKind::from_label(&raw_broker);
        if parsed.is_some_and(BrokerKind::is_in_process) {
            pruned_topics.insert(n.id.clone());
            return false;
        }
        let upgraded = if parsed == Some(BrokerKind::Generic) {
            let fp = n.file_path.as_deref().or(n.path.as_deref()).unwrap_or_default();
            topic_inferred_broker
                .get(&n.id)
                .copied()
                .or_else(|| (!fp.is_empty()).then(|| infer_broker_by_path(fp)).flatten())
        } else {
            None
        };
        let effective_kind = upgraded.or(parsed);
        let canon_broker = match effective_kind {
            Some(k) => k.as_str(),
            None => raw_broker.as_str(),
        };
        if effective_kind == Some(BrokerKind::Gcp)
            && n.prop(PROP_FROM_CONFIG).and_then(|v| v.as_bool()) == Some(true)
            && n.name.to_ascii_lowercase().ends_with(SUFFIX_GCP_SUB)
        {
            pruned_topics.insert(n.id.clone());
            return false;
        }
        let broker_type = match effective_kind {
            Some(k) => k.broker_type_str(),
            None if canon_broker == VAL_GENERIC_QUEUE => VAL_GENERIC,
            None => canon_broker,
        };
        n.set_prop(PROP_BROKER, canon_broker);
        n.set_prop(PROP_BROKER_TYPE, broker_type);
        n.path = Some(String::new());
        n.file_path = None;

        let canon_id = ce_parsers_shared::ids::topic_id(canon_broker, &n.name);
        if n.id != canon_id {
            topic_remap.insert(n.id.clone(), canon_id.clone());
            if !existing_ids.insert(canon_id.clone()) {
                return false;
            }
            n.id = canon_id;
        }
        true
    });

    if !pruned_topics.is_empty() {
        edges.retain(|e| {
            !pruned_topics.contains(&e.from_id) && !pruned_topics.contains(&e.to_id)
        });
    }
    if !topic_remap.is_empty() {
        for e in edges.iter_mut() {
            if let Some(c) = topic_remap.get(&e.from_id) {
                e.from_id = c.clone();
            }
            if let Some(c) = topic_remap.get(&e.to_id) {
                e.to_id = c.clone();
            }
        }
    }
}

/// Merges generic `broker = "queue"` `Topic` nodes into specific broker `Topic` nodes
/// (e.g. `pubsub`, `rabbitmq`, `kafka`) when both declare the exact same topic name,
/// redirecting all incident edges so producers and consumers share a single `Topic` node.
fn consolidate_generic_queue_topics(
    nodes: &mut Vec<ExtractedNode>,
    edges: &mut [ExtractedEdge],
) {
    let mut specific_by_name: FxHashMap<String, String> = FxHashMap::default();
    for n in nodes.iter() {
        if n.kind != NodeKind::Topic {
            continue;
        }
        let broker = n
            .prop(PROP_BROKER)
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if !broker.is_empty() && !broker.eq_ignore_ascii_case(VAL_GENERIC_QUEUE) {
            specific_by_name
                .entry(n.name.trim().to_ascii_lowercase())
                .or_insert_with(|| n.id.clone());
        }
    }
    if specific_by_name.is_empty() {
        return;
    }

    let mut remap: FxHashMap<String, String> = FxHashMap::default();
    nodes.retain(|n| {
        if n.kind != NodeKind::Topic {
            return true;
        }
        let broker = n
            .prop(PROP_BROKER)
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if broker.eq_ignore_ascii_case(VAL_GENERIC_QUEUE)
            && let Some(canon_id) = specific_by_name.get(&n.name.trim().to_ascii_lowercase())
            && canon_id != &n.id
        {
            remap.insert(n.id.clone(), canon_id.clone());
            return false;
        }
        true
    });

    if !remap.is_empty() {
        for e in edges.iter_mut() {
            if let Some(c) = remap.get(&e.from_id) {
                e.from_id = c.clone();
            }
            if let Some(c) = remap.get(&e.to_id) {
                e.to_id = c.clone();
            }
        }
    }
}

struct DbVerificationContext {
    projects_with_code: FxHashSet<String>,
    projects_with_ast_db: FxHashSet<String>,
    ast_verified_engines: FxHashMap<String, FxHashSet<String>>,
    wl_to_proj: FxHashMap<String, String>,
    pkg_verified_engines: FxHashMap<String, FxHashSet<String>>,
}

fn collect_db_verification_context(
    nodes: &[ExtractedNode],
    edges: &[ExtractedEdge],
) -> DbVerificationContext {
    let proj_dirs = collect_project_dirs(nodes);
    let mut projects_with_code: FxHashSet<String> = FxHashSet::default();
    let mut projects_with_ast_db: FxHashSet<String> = FxHashSet::default();
    let mut ast_verified_engines: FxHashMap<String, FxHashSet<String>> = FxHashMap::default();
    let mut non_synthetic_dbs: FxHashSet<&str> = FxHashSet::default();

    for n in nodes {
        let fp = n.file_path.as_deref().or(n.path.as_deref()).unwrap_or_default();
        if matches!(n.kind, NodeKind::Function | NodeKind::Type) {
            if let Some(pid) = find_proj_for_file(&proj_dirs, fp) {
                projects_with_code.insert(pid.to_owned());
            }
        } else if matches!(n.kind, NodeKind::Table | NodeKind::Query)
            && !ce_parsers_shared::is_test_file_path(fp)
            && let Some(pid) = find_proj_for_file(&proj_dirs, fp)
        {
            if let Some(eng) = n.prop(PROP_ENGINE).and_then(|v| v.as_str()) {
                let canon = ce_parsers_shared::ids::canonical_db_engine_name(eng).unwrap_or(eng);
                if crate::projects::is_orm_placeholder_db_name(canon) {
                    projects_with_ast_db.insert(pid.to_owned());
                } else {
                    if ce_parsers_shared::ids::infer_db_type(canon) == "relational" {
                        projects_with_ast_db.insert(pid.to_owned());
                    }
                    ast_verified_engines
                        .entry(pid.to_owned())
                        .or_default()
                        .insert(canon.to_owned());
                }
            } else {
                projects_with_ast_db.insert(pid.to_owned());
            }
        } else if n.kind == NodeKind::Database
            && n.prop(PROP_FROM_MANIFEST).and_then(|v| v.as_bool()) != Some(true)
            && n.prop(PROP_FROM_CONFIG).and_then(|v| v.as_bool()) != Some(true)
        {
            non_synthetic_dbs.insert(n.id.as_str());
            if !ce_parsers_shared::is_test_file_path(fp)
                && let Some(pid) = find_proj_for_file(&proj_dirs, fp)
            {
                projects_with_ast_db.insert(pid.to_owned());
                let raw_e = n
                    .prop(PROP_ENGINE)
                    .and_then(|v| v.as_str())
                    .unwrap_or(&n.name);
                let canon =
                    ce_parsers_shared::ids::canonical_db_engine_name(raw_e).unwrap_or(raw_e);
                if !crate::projects::is_orm_placeholder_db_name(canon) {
                    ast_verified_engines
                        .entry(pid.to_owned())
                        .or_default()
                        .insert(canon.to_owned());
                }
            }
        }
    }

    let mut wl_to_proj: FxHashMap<String, String> = FxHashMap::default();
    let mut pkg_verified_engines: FxHashMap<String, FxHashSet<String>> = FxHashMap::default();
    for e in edges {
        if e.kind == RelationshipKind::ImplementedBy && e.to_id.starts_with(PREFIX_WS_PROJ) {
            wl_to_proj.insert(e.from_id.clone(), e.to_id.clone());
        } else if e.kind == RelationshipKind::DependsOn
            && e.from_id.starts_with(PREFIX_WS_PROJ)
            && let Some(eng) = crate::projects::infer_db_engine_from_package_id(&e.to_id)
        {
            pkg_verified_engines
                .entry(e.from_id.clone())
                .or_default()
                .insert(eng.to_owned());
        }
    }
    for e in edges {
        if e.kind == RelationshipKind::UsesDb && non_synthetic_dbs.contains(e.to_id.as_str()) {
            let pid_opt = if e.from_id.starts_with(PREFIX_WS_PROJ) {
                Some(e.from_id.as_str())
            } else {
                wl_to_proj.get(&e.from_id).map(String::as_str)
            };
            if let Some(pid) = pid_opt {
                projects_with_ast_db.insert(pid.to_owned());
            }
        }
    }

    DbVerificationContext {
        projects_with_code,
        projects_with_ast_db,
        ast_verified_engines,
        wl_to_proj,
        pkg_verified_engines,
    }
}

fn prune_unverified_config_dbs(
    nodes: &mut Vec<ExtractedNode>,
    edges: &mut Vec<ExtractedEdge>,
    config_dbs: &FxHashMap<String, String>,
    ctx: &DbVerificationContext,
    all_dbs: &mut FxHashSet<String>,
) {
    use ce_ontology::{DatabaseCategoryKind, DatabaseEngineKind};
    if config_dbs.is_empty() || ctx.projects_with_code.is_empty() {
        return;
    }
    let rel_label = DatabaseCategoryKind::Relational.as_str();
    let d1_label = DatabaseEngineKind::D1.as_str();
    edges.retain(|e| {
        if e.kind != RelationshipKind::UsesDb {
            return true;
        }
        let Some(cfg_eng) = config_dbs.get(&e.to_id) else {
            return true;
        };
        let pid = if e.from_id.starts_with(PREFIX_WS_PROJ) {
            e.from_id.as_str()
        } else if let Some(p) = ctx.wl_to_proj.get(&e.from_id) {
            p.as_str()
        } else {
            return true;
        };
        if !ctx.projects_with_code.contains(pid) {
            return true;
        }
        let is_rel = ce_parsers_shared::ids::infer_db_type(cfg_eng) == rel_label
            && !cfg_eng.eq_ignore_ascii_case(d1_label);
        let verified_by_pkg = ctx.pkg_verified_engines.get(pid).is_some_and(|set| {
            set.contains(cfg_eng) || (is_rel && set.contains(VAL_RELATIONAL_ORM))
        });
        let verified_by_ast = ctx
            .ast_verified_engines
            .get(pid)
            .is_some_and(|set| set.contains(cfg_eng));
        verified_by_pkg || verified_by_ast
    });

    let mut used_cfg_dbs: FxHashSet<String> = FxHashSet::default();
    for e in edges.iter() {
        if e.kind == RelationshipKind::UsesDb && config_dbs.contains_key(&e.to_id) {
            used_cfg_dbs.insert(e.to_id.clone());
        }
    }
    let dead_cfg: FxHashSet<String> = config_dbs
        .keys()
        .filter(|id| !used_cfg_dbs.contains(*id))
        .cloned()
        .collect();
    if !dead_cfg.is_empty() {
        nodes.retain(|n| !dead_cfg.contains(&n.id));
        edges.retain(|e| !dead_cfg.contains(&e.from_id) && !dead_cfg.contains(&e.to_id));
        for id in &dead_cfg {
            all_dbs.remove(id);
        }
    }
}

/// Populates canonical `db_type`/`engine`/`schema` on all `Database` nodes, prunes ORM-placeholder
/// `Database` nodes (`TypeORM`, `Sequelize`, etc.), and prunes abstract engine-only `Database`
/// edges/nodes whenever an owning project/workload already links to a concrete `Database`.
fn consolidate_redundant_abstract_databases(
    nodes: &mut Vec<ExtractedNode>,
    edges: &mut Vec<ExtractedEdge>,
) {
    let ctx = collect_db_verification_context(nodes, edges);
    let mut orm_placeholder_dbs: FxHashSet<String> = FxHashSet::default();
    let mut abstract_lib_dbs: FxHashSet<String> = FxHashSet::default();
    let mut implicit_schema_dbs: FxHashSet<String> = FxHashSet::default();
    let mut fallback_cfg_dbs: FxHashMap<String, String> = FxHashMap::default();
    let mut manifest_dbs: FxHashMap<String, (String, String)> = FxHashMap::default();
    let mut config_dbs: FxHashMap<String, String> = FxHashMap::default();
    let mut db_engine_map: FxHashMap<String, String> = FxHashMap::default();
    let mut all_dbs: FxHashSet<String> = FxHashSet::default();
    let mut workloads: FxHashSet<String> = FxHashSet::default();

    for n in nodes.iter_mut() {
        if is_workload_kind(n.kind) || n.kind == NodeKind::Project {
            workloads.insert(n.id.clone());
        } else if n.kind == NodeKind::Database {
            let raw_engine = n
                .prop(PROP_ENGINE)
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .or_else(|| n.name.split_once('.').map(|(e, _)| e))
                .unwrap_or(&n.name);
            let engine_owned = ce_parsers_shared::ids::canonical_db_engine_name(raw_engine)
                .unwrap_or(raw_engine)
                .to_owned();
            if crate::projects::is_orm_placeholder_db_name(&engine_owned)
                || crate::projects::is_orm_placeholder_db_name(&n.name)
            {
                orm_placeholder_dbs.insert(n.id.clone());
                continue;
            }
            let schema_owned = n
                .prop(PROP_SCHEMA)
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .or_else(|| n.name.split_once('.').map(|(_, s)| s))
                .unwrap_or_default()
                .to_owned();
            let db_type = ce_parsers_shared::ids::infer_db_type(&engine_owned);
            let is_bare_name = !n.name.contains('.') && n.name.eq_ignore_ascii_case(&engine_owned);
            if is_bare_name
                && (schema_owned.is_empty()
                    || schema_owned.eq_ignore_ascii_case(&engine_owned)
                    || schema_owned.eq_ignore_ascii_case(SCHEMA_DEFAULT))
                && (db_type == "relational"
                    || db_type == "cache"
                    || engine_owned.eq_ignore_ascii_case("BigQuery"))
            {
                orm_placeholder_dbs.insert(n.id.clone());
                continue;
            }
            if is_bare_name {
                n.name.clone_from(&engine_owned);
            }
            n.set_prop(PROP_ENGINE, engine_owned.as_str());
            n.set_prop(PROP_DB_TYPE, db_type);
            if !schema_owned.is_empty() {
                n.set_prop(PROP_SCHEMA, schema_owned.as_str());
            } else {
                n.set_prop(PROP_SCHEMA, SCHEMA_DEFAULT);
            }

            all_dbs.insert(n.id.clone());
            db_engine_map.insert(n.id.clone(), engine_owned.clone());
            if n.prop("is_implicit_schema").and_then(|v| v.as_bool()) == Some(true) {
                implicit_schema_dbs.insert(n.id.clone());
            }
            if n.prop(PROP_FROM_MANIFEST).and_then(|v| v.as_bool()) == Some(true) {
                if let Some(opid) = n.prop(PROP_OWNER_PROJECT_ID).and_then(|v| v.as_str()) {
                    manifest_dbs.insert(n.id.clone(), (opid.to_owned(), engine_owned.clone()));
                }
            } else if n.prop(PROP_FROM_CONFIG).and_then(|v| v.as_bool()) == Some(true) {
                config_dbs.insert(n.id.clone(), engine_owned.clone());
                if n.prop("is_fallback_schema").and_then(|v| v.as_bool()) == Some(true) {
                    fallback_cfg_dbs.insert(n.id.clone(), engine_owned.clone());
                }
                n.properties.retain(|(k, _)| k != "is_fallback_schema");
            }

            let has_ext = n.prop(PROP_EXTENSION).is_some();
            if is_bare_name
                && (has_ext
                    || schema_owned.is_empty()
                    || schema_owned.eq_ignore_ascii_case(&engine_owned)
                    || schema_owned.eq_ignore_ascii_case(SCHEMA_DEFAULT))
            {
                abstract_lib_dbs.insert(n.id.clone());
            }
        }
    }

    if !orm_placeholder_dbs.is_empty() {
        nodes.retain(|n| !orm_placeholder_dbs.contains(&n.id));
        edges.retain(|e| {
            !orm_placeholder_dbs.contains(&e.from_id) && !orm_placeholder_dbs.contains(&e.to_id)
        });
    }

    prune_unverified_config_dbs(nodes, edges, &config_dbs, &ctx, &mut all_dbs);

    if !fallback_cfg_dbs.is_empty() {
        let mut proj_concrete_engines: FxHashMap<String, FxHashSet<String>> = FxHashMap::default();
        for e in edges.iter() {
            if e.kind == RelationshipKind::UsesDb
                && all_dbs.contains(&e.to_id)
                && !abstract_lib_dbs.contains(&e.to_id)
                && !fallback_cfg_dbs.contains_key(&e.to_id)
                && let Some(eng) = db_engine_map.get(&e.to_id)
            {
                let owner_proj = if e.from_id.starts_with(PREFIX_WS_PROJ) {
                    Some(e.from_id.as_str())
                } else {
                    ctx.wl_to_proj.get(&e.from_id).map(String::as_str)
                };
                if let Some(pid) = owner_proj {
                    proj_concrete_engines
                        .entry(pid.to_owned())
                        .or_default()
                        .insert(eng.clone());
                }
            }
        }
        let mut dead_fb: FxHashSet<String> = FxHashSet::default();
        for e in edges.iter() {
            if e.kind == RelationshipKind::UsesDb
                && let Some(eng) = fallback_cfg_dbs.get(&e.to_id)
            {
                let owner_proj = if e.from_id.starts_with(PREFIX_WS_PROJ) {
                    Some(e.from_id.as_str())
                } else {
                    ctx.wl_to_proj.get(&e.from_id).map(String::as_str)
                };
                if let Some(pid) = owner_proj
                    && proj_concrete_engines
                        .get(pid)
                        .is_some_and(|set| set.contains(eng))
                {
                    dead_fb.insert(e.to_id.clone());
                }
            }
        }
        if !dead_fb.is_empty() {
            nodes.retain(|n| !dead_fb.contains(&n.id));
            edges.retain(|e| !dead_fb.contains(&e.from_id) && !dead_fb.contains(&e.to_id));
            for id in &dead_fb {
                all_dbs.remove(id);
            }
        }
    }

    if !manifest_dbs.is_empty() && !ctx.projects_with_code.is_empty() {
        let mut proj_concrete_engines: FxHashMap<String, FxHashSet<String>> = FxHashMap::default();
        for e in edges.iter() {
            if e.kind == RelationshipKind::UsesDb
                && all_dbs.contains(&e.to_id)
                && !abstract_lib_dbs.contains(&e.to_id)
                && !manifest_dbs.contains_key(&e.to_id)
                && let Some(eng) = db_engine_map.get(&e.to_id)
            {
                let owner_proj = if e.from_id.starts_with(PREFIX_WS_PROJ) {
                    Some(e.from_id.as_str())
                } else {
                    ctx.wl_to_proj.get(&e.from_id).map(String::as_str)
                };
                if let Some(pid) = owner_proj {
                    proj_concrete_engines
                        .entry(pid.to_owned())
                        .or_default()
                        .insert(eng.clone());
                }
            }
        }

        let dead_manifest: FxHashSet<String> = manifest_dbs
            .iter()
            .filter_map(|(db_id, (opid, eng))| {
                if !ctx.projects_with_code.contains(opid) {
                    return None;
                }
                let has_ast_db = ctx.projects_with_ast_db.contains(opid);
                let superseded = proj_concrete_engines
                    .get(opid)
                    .is_some_and(|set| set.contains(eng));
                if !has_ast_db || superseded {
                    Some(db_id.clone())
                } else {
                    None
                }
            })
            .collect();
        if !dead_manifest.is_empty() {
            nodes.retain(|n| !dead_manifest.contains(&n.id));
            edges.retain(|e| {
                !dead_manifest.contains(&e.from_id) && !dead_manifest.contains(&e.to_id)
            });
            for id in &dead_manifest {
                all_dbs.remove(id);
            }
        }
    }

    if abstract_lib_dbs.is_empty() {
        return;
    }

    let mut owners_with_concrete_db: FxHashSet<String> = FxHashSet::default();
    for e in edges.iter() {
        if e.kind == RelationshipKind::UsesDb
            && workloads.contains(&e.from_id)
            && all_dbs.contains(&e.to_id)
            && !abstract_lib_dbs.contains(&e.to_id)
            && !implicit_schema_dbs.contains(&e.to_id)
        {
            owners_with_concrete_db.insert(e.from_id.clone());
        }
    }

    if workloads.is_empty() || owners_with_concrete_db.is_empty() {
        return;
    }

    edges.retain(|e| {
        !(e.kind == RelationshipKind::UsesDb
            && owners_with_concrete_db.contains(&e.from_id)
            && abstract_lib_dbs.contains(&e.to_id))
    });

    // Any abstract engine-only DB that no longer has any `Workload/Project -[:USES_DB]-> DB` edge
    // is completely superseded by concrete databases — prune it and its residual file/symbol edges.
    let mut still_used_by_workload: FxHashSet<String> = FxHashSet::default();
    for e in edges.iter() {
        if e.kind == RelationshipKind::UsesDb
            && workloads.contains(&e.from_id)
            && abstract_lib_dbs.contains(&e.to_id)
        {
            still_used_by_workload.insert(e.to_id.clone());
        }
    }

    let dead_abstract_dbs: FxHashSet<String> = abstract_lib_dbs
        .into_iter()
        .filter(|id| !still_used_by_workload.contains(id))
        .collect();
    if !dead_abstract_dbs.is_empty() {
        nodes.retain(|n| !dead_abstract_dbs.contains(&n.id));
        edges.retain(|e| {
            !dead_abstract_dbs.contains(&e.from_id) && !dead_abstract_dbs.contains(&e.to_id)
        });
    }
}
