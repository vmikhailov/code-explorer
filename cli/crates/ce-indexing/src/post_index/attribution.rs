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

pub(super) fn normalize_and_attribute(
    nodes: &mut Vec<ExtractedNode>,
    edges: &mut Vec<ExtractedEdge>,
    registry: &ce_parsers_shared::ParserRegistry,
) {
    let mut pruned_job_ep_ids: FxHashSet<String> = FxHashSet::default();
    nodes.retain(|n| {
        if n.kind == NodeKind::EntryPoint
            && n.prop("is_scheduler_job").and_then(|v| v.as_bool()) == Some(true)
        {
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
    consolidate_generic_queue_topics(nodes, edges);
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
    let mut seen: FxHashSet<(String, String, RelationshipKind)> =
        FxHashSet::with_capacity_and_hasher(edges.len(), Default::default());

    let mut push_unique = |e: ExtractedEdge, out: &mut Vec<ExtractedEdge>| {
        if e.from_id != e.to_id
            && seen.insert((e.from_id.clone(), e.to_id.clone(), e.kind))
        {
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
                if tk == Some(NodeKind::Database) && !fk.is_some_and(is_workload_kind) =>
            {
                if let Some(wl_id) = owner_workload_of(&e.from_id) {
                    push_unique(
                        ExtractedEdge::new(wl_id, &e.to_id, RelationshipKind::UsesDb),
                        &mut rewritten,
                    );
                }
                if e.kind != RelationshipKind::UsesDb {
                    push_unique(e, &mut rewritten);
                }
            }
            RelationshipKind::ServiceCall if !fk.is_some_and(is_workload_kind) => {
                if fk == Some(NodeKind::Function) && tk == Some(NodeKind::ExternalService) {
                    push_unique(
                        ExtractedEdge::new(&e.to_id, &e.from_id, RelationshipKind::CalledBy),
                        &mut rewritten,
                    );
                }
                let mapped_to = if tk == Some(NodeKind::Project) {
                    project_to_workload
                        .get(e.to_id.as_str())
                        .copied()
                        .unwrap_or(e.to_id.as_str())
                } else {
                    e.to_id.as_str()
                };
                if let Some(wl_id) = owner_workload_of(&e.from_id)
                    && wl_id != mapped_to
                {
                    push_unique(
                        ExtractedEdge::new(wl_id, mapped_to, RelationshipKind::ServiceCall),
                        &mut rewritten,
                    );
                }
            }
            RelationshipKind::CallsEndpoint
                if fk == Some(NodeKind::Function) && tk == Some(NodeKind::Endpoint) =>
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
                push_unique(e, &mut rewritten);
            }
            RelationshipKind::Publishes | RelationshipKind::PublishesTo | RelationshipKind::Produces => {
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
                        && seen.insert((
                            ep_id.to_owned(),
                            tgt.clone(),
                            RelationshipKind::AttributedTo,
                        ))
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
}

const PROP_BROKER: &str = "broker";
const VAL_GENERIC_QUEUE: &str = "queue";
const PROP_EXTENSION: &str = "extension";
const PROP_ENGINE: &str = "engine";
const PROP_SCHEMA: &str = "schema";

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

/// Prunes abstract library-emitted `Database` `UsesDb` edges (where `extension` is present and no
/// concrete `schema` distinct from `engine` was resolved, e.g. ORM/driver placeholders) whenever
/// the owning workload already links to at least one concrete `Database`, and removes orphaned
/// abstract `Database` nodes.
fn consolidate_redundant_abstract_databases(
    nodes: &mut Vec<ExtractedNode>,
    edges: &mut Vec<ExtractedEdge>,
) {
    let mut abstract_lib_dbs: FxHashSet<String> = FxHashSet::default();
    let mut all_dbs: FxHashSet<String> = FxHashSet::default();
    let mut workloads: FxHashSet<String> = FxHashSet::default();

    for n in nodes.iter() {
        if is_workload_kind(n.kind) || n.kind == NodeKind::Project {
            workloads.insert(n.id.clone());
        } else if n.kind == NodeKind::Database {
            all_dbs.insert(n.id.clone());
            let has_ext = n.prop(PROP_EXTENSION).is_some();
            let engine = n
                .prop(PROP_ENGINE)
                .and_then(|v| v.as_str())
                .unwrap_or(&n.name);
            let schema = n.prop(PROP_SCHEMA).and_then(|v| v.as_str()).unwrap_or("");
            if has_ext
                && (schema.is_empty() || schema.eq_ignore_ascii_case(engine))
                && n.name.eq_ignore_ascii_case(engine)
            {
                abstract_lib_dbs.insert(n.id.clone());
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
        {
            owners_with_concrete_db.insert(e.from_id.clone());
        }
    }

    if owners_with_concrete_db.is_empty() {
        return;
    }

    edges.retain(|e| {
        !(e.kind == RelationshipKind::UsesDb
            && owners_with_concrete_db.contains(&e.from_id)
            && abstract_lib_dbs.contains(&e.to_id))
    });

    let mut still_referenced_abstract: FxHashSet<String> = FxHashSet::default();
    for e in edges.iter() {
        if abstract_lib_dbs.contains(&e.to_id) {
            still_referenced_abstract.insert(e.to_id.clone());
        }
        if abstract_lib_dbs.contains(&e.from_id) {
            still_referenced_abstract.insert(e.from_id.clone());
        }
    }

    nodes.retain(|n| {
        !(abstract_lib_dbs.contains(&n.id) && !still_referenced_abstract.contains(&n.id))
    });
}
