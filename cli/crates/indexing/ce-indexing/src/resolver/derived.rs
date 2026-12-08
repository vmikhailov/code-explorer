use std::collections::VecDeque;

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{ExtractedEdge, ExtractedNode};
use rustc_hash::{FxHashMap, FxHashSet};

/// Post-pass over extracted nodes and edges to materialize derived & reverse structural edges
/// matching C# `graph.db`:
/// - `HAS_METHOD` (`Type -> Function`)
/// - `HAS_MEMBER` (`Type -> Member`)
/// - `DECLARED_IN` (`Type`/`Function`/`Member`/`Scope`/etc. -> `File`, and `Function`/`Member` -> enclosing `Type`)
/// - `DECLARES` (`Project`/`File`/`Type`/`Function` -> declared children)
/// - `USES_TYPE` (from resolved `OF_TYPE`/`INSTANTIATES`/`INHERITS_FROM`/`IMPLEMENTS` edges)
/// - `ACCESSED_BY` (reverse of `READS_FROM`/`WRITES_TO`/`ACCESSES_TABLE`)
/// - `IMPLEMENTED_BY` (reverse of `IMPLEMENTS`)
/// - `TRANSITIVELY_CALLS` (bounded 2..=3 hop transitive closure of `CALLS`)
pub fn materialize_derived_edges(
    nodes: &[ExtractedNode],
    edges: &[ExtractedEdge],
) -> Vec<ExtractedEdge> {
    const MAX_SINK_REVERSE_DEPTH: u8 = 15;

    let mut node_kind: FxHashMap<&str, NodeKind> =
        FxHashMap::with_capacity_and_hasher(nodes.len(), Default::default());
    let mut node_file: FxHashMap<&str, &str> = FxHashMap::default();
    let mut file_by_path: FxHashMap<&str, &str> = FxHashMap::default();
    let mut project_dirs: Vec<(&str, &str)> = Vec::new();

    for node in nodes {
        let id = node.id.as_str();
        node_kind.entry(id).or_insert(node.kind);
        if let Some(fp) = node.file_path.as_deref().or(node.path.as_deref())
            && !fp.is_empty()
        {
            node_file.entry(id).or_insert(fp);
        }
        if node.kind == NodeKind::File
            && let Some(p) = node.path.as_deref().or(node.file_path.as_deref())
        {
            file_by_path.entry(p).or_insert(id);
        } else if node.kind == NodeKind::Project
            && let Some(p) = node.path.as_deref()
        {
            project_dirs.push((p.trim_end_matches('/'), id));
        }
    }
    project_dirs.sort_by_key(|(dir, _)| std::cmp::Reverse(dir.len()));

    let mut existing: FxHashSet<(&str, &str, RelationshipKind)> =
        FxHashSet::with_capacity_and_hasher(edges.len() * 2 + 16, Default::default());
    let mut file_owner_project: FxHashMap<&str, &str> = FxHashMap::default();
    let mut proj_syntax_by_proj: FxHashMap<&str, &str> = FxHashMap::default();
    let mut proj_to_workload: FxHashMap<&str, (&str, NodeKind)> = FxHashMap::default();
    let mut parent_container_of: FxHashMap<&str, &str> = FxHashMap::default();
    let mut rev_calls: FxHashMap<&str, Vec<&str>> = FxHashMap::default();
    let mut fn_exposes_eps: FxHashMap<&str, Vec<&str>> = FxHashMap::default();
    let mut ep_owner_service: FxHashMap<&str, &str> = FxHashMap::default();

    for edge in edges {
        let from = edge.from_id.as_str();
        let to = edge.to_id.as_str();
        existing.insert((from, to, edge.kind));

        let fk = node_kind.get(from).copied();
        let tk = node_kind.get(to).copied();

        if edge.kind == RelationshipKind::Contains
            && fk == Some(NodeKind::Project)
            && tk == Some(NodeKind::File)
        {
            file_owner_project.entry(to).or_insert(from);
        }
        if edge.kind == RelationshipKind::BelongsTo && tk == Some(NodeKind::Project) {
            if fk == Some(NodeKind::ProjectSyntax) {
                proj_syntax_by_proj.entry(to).or_insert(from);
            } else if let Some(wkind) = fk
                && matches!(
                    wkind,
                    NodeKind::Service
                        | NodeKind::Library
                        | NodeKind::Worker
                        | NodeKind::App
                        | NodeKind::CliTool
                        | NodeKind::TestSuite
                )
            {
                proj_to_workload.entry(to).or_insert((from, wkind));
            }
        }

        if matches!(fk, Some(NodeKind::Type | NodeKind::Function))
            && matches!(
                edge.kind,
                RelationshipKind::Contains
                    | RelationshipKind::HasMethod
                    | RelationshipKind::HasMember
                    | RelationshipKind::Declares
            )
            && matches!(tk, Some(NodeKind::Function | NodeKind::Member | NodeKind::Type))
        {
            parent_container_of.entry(to).or_insert(from);
        }

        if from != to {
            match edge.kind {
                RelationshipKind::Calls
                | RelationshipKind::QueriesDb
                | RelationshipKind::UsesDb
                | RelationshipKind::ServiceCall => {
                    rev_calls.entry(to).or_default().push(from);
                }
                RelationshipKind::AccessedBy | RelationshipKind::CalledBy => {
                    rev_calls.entry(from).or_default().push(to);
                }
                _ => {}
            }
        }

        if matches!(edge.kind, RelationshipKind::Exposes | RelationshipKind::ExposesEndpoint) {
            if fk == Some(NodeKind::Function) && tk == Some(NodeKind::Endpoint) {
                fn_exposes_eps.entry(from).or_default().push(to);
            } else if fk == Some(NodeKind::Service) && tk == Some(NodeKind::Endpoint) {
                ep_owner_service.entry(to).or_insert(from);
            }
        }
    }

    let mut derived: Vec<ExtractedEdge> = Vec::with_capacity(edges.len());

    macro_rules! emit {
        ($from:expr, $to:expr, $kind:expr) => {{
            let f: &str = $from;
            let t: &str = $to;
            let k: RelationshipKind = $kind;
            if f != t && existing.insert((f, t, k)) {
                derived.push(ExtractedEdge::new(f, t, k));
            }
        }};
    }

    // 1. Structural & reverse edges derived from existing edges.
    for edge in edges {
        let from = edge.from_id.as_str();
        let to = edge.to_id.as_str();
        let Some(&fk) = node_kind.get(from) else {
            continue;
        };
        let Some(&tk) = node_kind.get(to) else {
            continue;
        };

        match edge.kind {
            RelationshipKind::Contains => match fk {
                NodeKind::Type => match tk {
                    NodeKind::Function => {
                        emit!(from, to, RelationshipKind::HasMethod);
                        emit!(to, from, RelationshipKind::DeclaredIn);
                    }
                    NodeKind::Member => {
                        emit!(from, to, RelationshipKind::HasMember);
                        emit!(to, from, RelationshipKind::DeclaredIn);
                    }
                    NodeKind::Type => {
                        emit!(from, to, RelationshipKind::Declares);
                        emit!(to, from, RelationshipKind::DeclaredIn);
                    }
                    _ => {}
                },
                NodeKind::File => {
                    if matches!(
                        tk,
                        NodeKind::Type
                            | NodeKind::Function
                            | NodeKind::Endpoint
                            | NodeKind::EntryPoint
                            | NodeKind::Query
                            | NodeKind::Message
                    ) {
                        emit!(to, from, RelationshipKind::DeclaredIn);
                    }
                }
                NodeKind::Function => {
                    if matches!(tk, NodeKind::Function | NodeKind::Type | NodeKind::Member) {
                        emit!(from, to, RelationshipKind::Declares);
                    }
                }
                _ => {}
            },
            RelationshipKind::HasMethod if fk == NodeKind::Type && tk == NodeKind::Function => {
                emit!(to, from, RelationshipKind::DeclaredIn);
            }
            RelationshipKind::HasMember if fk == NodeKind::Type && tk == NodeKind::Member => {
                emit!(to, from, RelationshipKind::DeclaredIn);
            }
            RelationshipKind::ReadsFrom
            | RelationshipKind::WritesTo
            | RelationshipKind::AccessesTable => {
                emit!(to, from, RelationshipKind::AccessedBy);
                if edge.kind == RelationshipKind::WritesTo
                    && tk == NodeKind::Table
                    && let Some(&fp) = node_file.get(from)
                    && let Some(&fid) = file_by_path.get(fp)
                    && let Some(&proj_id) = file_owner_project.get(fid)
                    && let Some(&(wl_id, wkind)) = proj_to_workload.get(proj_id)
                    && matches!(
                        wkind,
                        NodeKind::Service | NodeKind::Library | NodeKind::Worker | NodeKind::App
                    )
                {
                    emit!(wl_id, to, RelationshipKind::Owns);
                }
            }
            RelationshipKind::Exposes | RelationshipKind::ExposesEndpoint
                if !matches!(
                    fk,
                    NodeKind::Service
                        | NodeKind::App
                        | NodeKind::Worker
                        | NodeKind::CliTool
                        | NodeKind::Library
                        | NodeKind::SharedLibrary
                        | NodeKind::TestSuite
                ) =>
            {
                emit!(to, from, RelationshipKind::ExposedBy);
            }
            RelationshipKind::ImplementedBy
                if fk == NodeKind::EntryPoint && tk == NodeKind::Function =>
            {
                emit!(to, from, RelationshipKind::Implements);
            }
            RelationshipKind::ServiceCall
                if fk == NodeKind::Function && tk == NodeKind::ExternalService =>
            {
                emit!(to, from, RelationshipKind::CalledBy);
            }
            RelationshipKind::CallsEndpoint
                if fk == NodeKind::Function && tk == NodeKind::Endpoint =>
            {
                if let Some(&svc_id) = ep_owner_service.get(to) {
                    emit!(svc_id, from, RelationshipKind::CalledBy);
                }
            }
            RelationshipKind::Calls
                if matches!(
                    tk,
                    NodeKind::Endpoint | NodeKind::EntryPoint | NodeKind::Procedure
                ) =>
            {
                emit!(to, from, RelationshipKind::CalledBy);
            }
            _ => {}
        }
    }

    let has_sem_struct = node_kind.contains_key("ws:sem");

    // 2. `DECLARED_IN` -> `File`, `ProjectSyntax -[:CONTAINS]->` top-level symbols,
    //    `SemanticStructure -[:CONTAINS]->` semantic entities, and `EntryPoint -[:BELONGS_TO]-> Project`.
    for node in nodes {
        let id = node.id.as_str();
        if has_sem_struct
            && matches!(
                node.kind,
                NodeKind::Query
                    | NodeKind::Table
                    | NodeKind::CloudResource
                    | NodeKind::ExternalService
                    | NodeKind::Cloud
                    | NodeKind::DataSet
            )
        {
            emit!("ws:sem", id, RelationshipKind::Contains);
        }

        if !matches!(
            node.kind,
            NodeKind::Type
                | NodeKind::Function
                | NodeKind::Member
                | NodeKind::Query
                | NodeKind::Endpoint
                | NodeKind::EntryPoint
                | NodeKind::Message
        ) {
            continue;
        }
        let fp = node.file_path.as_deref().or(node.path.as_deref());
        if node.kind == NodeKind::EntryPoint {
            if let Some(file_id) = fp.and_then(|p| file_by_path.get(p).copied()) {
                emit!(id, file_id, RelationshipKind::DeclaredIn);
            }
            let owner_proj = fp
                .and_then(|p| file_by_path.get(p).copied())
                .and_then(|fid| file_owner_project.get(fid).copied())
                .or_else(|| {
                    let p = fp?;
                    project_dirs
                        .iter()
                        .find(|(dir, _)| {
                            dir.is_empty()
                                || p == *dir
                                || (p.len() > dir.len()
                                    && p.starts_with(*dir)
                                    && p.as_bytes()[dir.len()] == b'/')
                        })
                        .map(|(_, pid)| *pid)
                });
            if let Some(proj_id) = owner_proj {
                emit!(id, proj_id, RelationshipKind::BelongsTo);
                emit!(proj_id, id, RelationshipKind::HasEntrypoint);
            }
            continue;
        }
        let Some(file_id) = fp.and_then(|p| file_by_path.get(p).copied()) else {
            continue;
        };
        let is_nested = parent_container_of.contains_key(id);
        if !matches!(node.kind, NodeKind::Member | NodeKind::Type) || !is_nested {
            emit!(id, file_id, RelationshipKind::DeclaredIn);
        }

        if let Some(&proj_id) = file_owner_project.get(file_id)
            && matches!(node.kind, NodeKind::Type | NodeKind::Function | NodeKind::Member)
            && !is_nested
            && let Some(&ps_id) = proj_syntax_by_proj.get(proj_id)
        {
            emit!(ps_id, id, RelationshipKind::Contains);
        }
    }

    // 2.5 Implicit Go interface resolution (mirroring C# `Layer5GoSymbolHelper.ResolveImplicitGoInterfaces`):
    // Any Go struct/type whose `HasMethod` set is a superset of a non-empty Go interface's method set
    // implicitly `Implements` that interface.
    {
        let mut go_interfaces: Vec<(&str, Vec<&str>)> = Vec::new();
        let mut go_type_methods: FxHashMap<&str, FxHashSet<&str>> = FxHashMap::default();
        let mut fn_name_by_id: FxHashMap<&str, &str> = FxHashMap::default();
        let mut go_concrete_types: FxHashSet<&str> = FxHashSet::default();

        for node in nodes {
            if node.kind == NodeKind::Function && !node.name.is_empty() {
                fn_name_by_id.insert(node.id.as_str(), node.name.as_str());
            } else if node.kind == NodeKind::Type
                && node.prop("language").and_then(|v| v.as_str()) == Some("go")
            {
                if let Some(arr) = node.prop("interface_methods").and_then(|v| v.as_array()) {
                    let methods: Vec<&str> = arr.iter().filter_map(|v| v.as_str()).collect();
                    if !methods.is_empty() {
                        go_interfaces.push((node.id.as_str(), methods));
                    }
                } else if node.prop("type_kind").and_then(|v| v.as_str()) != Some("interface") {
                    go_concrete_types.insert(node.id.as_str());
                }
            }
        }

        if !go_interfaces.is_empty() && !go_concrete_types.is_empty() {
            for edge in edges.iter().chain(derived.iter()) {
                if edge.kind == RelationshipKind::HasMethod
                    && let Some(&struct_id) = go_concrete_types.get(edge.from_id.as_str())
                    && let Some(&mname) = fn_name_by_id.get(edge.to_id.as_str())
                {
                    go_type_methods
                        .entry(struct_id)
                        .or_default()
                        .insert(mname);
                }
            }
            for (iface_id, req_methods) in &go_interfaces {
                for (&struct_id, struct_methods) in &go_type_methods {
                    if struct_id != *iface_id
                        && req_methods.iter().all(|m| struct_methods.contains(m))
                    {
                        emit!(struct_id, *iface_id, RelationshipKind::Implements);
                    }
                }
            }
        }
    }

    // 3. `LOCATED_IN` for Projects + C# 15-hop reverse BFS from downstream sinks
    // (`Query`, `Database`, `ExternalService`, `CloudResource`) to upstream `Function` callers
    // emitting `Sink -[:TRANSITIVELY_CALLS]-> Function` and `Endpoint -[:ATTRIBUTED_TO]-> Sink`.
    let ws_root_norm: Option<String> = nodes.iter().find_map(|n| {
        if n.kind == NodeKind::Workspace {
            n.path
                .as_deref()
                .map(|p| p.replace('\\', "/").trim_end_matches('/').to_owned())
        } else {
            None
        }
    });
    let mut folder_by_path: FxHashMap<String, &str> = FxHashMap::default();
    let mut sink_ids: Vec<&str> = Vec::new();
    for node in nodes {
        match node.kind {
            NodeKind::Folder => {
                if let Some(p) = node.path.as_deref().or(node.file_path.as_deref()) {
                    folder_by_path.insert(p.to_owned(), node.id.as_str());
                } else if let Some(rest) = node.id.strip_prefix("ws:dir:") {
                    if let Some(ref root_p) = ws_root_norm
                        && let Some(rel) = rest
                            .strip_prefix(root_p.as_str())
                            .and_then(|s| s.strip_prefix('/'))
                    {
                        folder_by_path.insert(rel.to_owned(), node.id.as_str());
                    } else {
                        folder_by_path.insert(rest.to_owned(), node.id.as_str());
                    }
                }
            }
            NodeKind::Query
            | NodeKind::Database
            | NodeKind::ExternalService
            | NodeKind::CloudResource => {
                sink_ids.push(node.id.as_str());
            }
            _ => {}
        }
    }
    for node in nodes {
        if node.kind == NodeKind::Project
            && let Some(p) = node.path.as_deref()
            && let Some(&folder_id) = folder_by_path.get(p)
        {
            emit!(node.id.as_str(), folder_id, RelationshipKind::LocatedIn);
        }
    }

    let mut visited: FxHashSet<&str> = FxHashSet::default();
    let mut queue: VecDeque<(&str, u8)> = VecDeque::new();

    for sink_id in sink_ids {
        if !rev_calls.contains_key(sink_id) {
            continue;
        }
        visited.clear();
        queue.clear();
        visited.insert(sink_id);
        queue.push_back((sink_id, 0));

        while let Some((curr, depth)) = queue.pop_front() {
            if depth > 0 && node_kind.get(curr) == Some(&NodeKind::Function) {
                emit!(sink_id, curr, RelationshipKind::TransitivelyCalls);
                if let Some(eps) = fn_exposes_eps.get(curr) {
                    for &ep_id in eps {
                        emit!(ep_id, sink_id, RelationshipKind::AttributedTo);
                    }
                }
            }
            if depth >= MAX_SINK_REVERSE_DEPTH {
                continue;
            }
            if let Some(callers) = rev_calls.get(curr) {
                for &caller in callers {
                    if visited.insert(caller) {
                        queue.push_back((caller, depth + 1));
                    }
                }
            }
        }
    }

    derived
}

/// Deduplicates overlapping `Query` nodes emitted at the exact same `(file_path, start_line)`
/// by multiple declarative DB/ORM extensions (e.g. TypeORM + PostgreSQL + raw SQL),
/// redirecting all edges referencing duplicate query IDs to the canonical kept node.
pub fn deduplicate_query_nodes(nodes: &mut Vec<ExtractedNode>, edges: &mut [ExtractedEdge]) {
    let mut kept_by_loc: FxHashMap<(String, u64), String> = FxHashMap::default();
    let mut redirect: FxHashMap<String, String> = FxHashMap::default();

    nodes.retain(|node| {
        if node.kind != NodeKind::Query {
            return true;
        }
        let fp = node
            .file_path
            .as_deref()
            .or(node.path.as_deref())
            .unwrap_or("");
        let line = node
            .prop("start_line")
            .or_else(|| node.prop("line"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        if fp.is_empty() || line == 0 {
            return true;
        }
        let is_standalone = node
            .prop("is_standalone_sql")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let key = (fp.to_owned(), line);
        if let Some(canonical_id) = kept_by_loc.get(&key) {
            if canonical_id == &node.id || is_standalone {
                if canonical_id != &node.id {
                    redirect.insert(node.id.clone(), canonical_id.clone());
                    return false;
                }
                return true;
            }
            return true;
        }
        if !is_standalone {
            kept_by_loc.insert(key, node.id.clone());
        }
        true
    });

    if !redirect.is_empty() {
        for edge in edges.iter_mut() {
            if let Some(canon) = redirect.get(&edge.from_id) {
                edge.from_id = canon.clone();
            }
            if let Some(canon) = redirect.get(&edge.to_id) {
                edge.to_id = canon.clone();
            }
        }
    }
}

/// Normalizes structural edges matching C# `PostIndexAnalyzer.EdgeNormalization`:
/// - Removes redundant `CONTAINS` edges (`Type -> Function|Member`, `Function -> Member|CallArgument`,
///   `File -> Type|Function|Member`) where canonical typed edges (`HAS_METHOD`, `HAS_MEMBER`,
///   `PASSES_ARGUMENT`, `DECLARES`, `DECLARED_IN`) already exist.
/// - Removes redundant `Function|Member -[:DECLARED_IN]-> Type` edges.
/// - Materializes `CallLiteral|Scope|CallArgument|Parameter -[:DECLARED_IN]-> File` edges.
pub fn normalize_structural_edges(nodes: &[ExtractedNode], edges: &mut Vec<ExtractedEdge>) {
    let mut node_kind: FxHashMap<&str, NodeKind> =
        FxHashMap::with_capacity_and_hasher(nodes.len(), Default::default());
    let mut file_by_path: FxHashMap<&str, &str> = FxHashMap::default();
    let mut member_or_fn_has_parent_type: FxHashSet<String> = FxHashSet::default();

    for node in nodes {
        let id = node.id.as_str();
        node_kind.entry(id).or_insert(node.kind);
        if node.kind == NodeKind::File
            && let Some(p) = node.path.as_deref().or(node.file_path.as_deref()) {
                file_by_path.entry(p).or_insert(id);
            }
    }

    for edge in edges.iter() {
        let fk = node_kind.get(edge.from_id.as_str()).copied();
        let tk = node_kind.get(edge.to_id.as_str()).copied();
        if matches!(
            edge.kind,
            RelationshipKind::HasMethod | RelationshipKind::HasMember
        ) || (matches!(edge.kind, RelationshipKind::Contains | RelationshipKind::Declares)
            && fk == Some(NodeKind::Function)
            && matches!(tk, Some(NodeKind::Member | NodeKind::Function)))
        {
            member_or_fn_has_parent_type.insert(edge.to_id.clone());
        }
    }

    edges.retain(|edge| {
        let fk = node_kind.get(edge.from_id.as_str()).copied();
        let tk = node_kind.get(edge.to_id.as_str()).copied();
        match edge.kind {
            RelationshipKind::Contains => {
                if fk == Some(NodeKind::Type)
                    && matches!(tk, Some(NodeKind::Function | NodeKind::Member))
                {
                    return false;
                }
                if fk == Some(NodeKind::Function)
                    && matches!(
                        tk,
                        Some(
                            NodeKind::Function
                                | NodeKind::Member
                                | NodeKind::CallArgument
                                | NodeKind::Parameter
                                | NodeKind::CallLiteral
                        )
                    )
                {
                    return false;
                }
                if fk == Some(NodeKind::File)
                    && matches!(
                        tk,
                        Some(NodeKind::Type | NodeKind::Function | NodeKind::Member)
                    )
                {
                    return false;
                }
                true
            }
            RelationshipKind::DeclaredIn => {
                if matches!(fk, Some(NodeKind::Function | NodeKind::Member))
                    && tk == Some(NodeKind::Type)
                {
                    return false;
                }
                if matches!(fk, Some(NodeKind::Function | NodeKind::Member))
                    && tk == Some(NodeKind::File)
                    && member_or_fn_has_parent_type.contains(edge.from_id.as_str())
                {
                    return false;
                }
                true
            }
            _ => true,
        }
    });

    let mut extra: Vec<ExtractedEdge> = Vec::new();
    for node in nodes {
        if matches!(
            node.kind,
            NodeKind::CallLiteral | NodeKind::Scope | NodeKind::CallArgument | NodeKind::Parameter
        )
            && let Some(fp) = node.file_path.as_deref().or(node.path.as_deref())
                && let Some(&file_id) = file_by_path.get(fp) {
                    extra.push(ExtractedEdge::new(
                        node.id.as_str(),
                        file_id,
                        RelationshipKind::DeclaredIn,
                    ));
                }
    }
    edges.append(&mut extra);
}

