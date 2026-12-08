//! Layer 5 `SemanticTargetGrounder` (`TargetedBy` downward edges from Layer 4 semantic targets
//! to colored Layer 3 `CallArgument` nodes), ported from C# `SemanticTargetGrounder.cs`.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{
    ExtractedEdge, ExtractedNode, ParameterNature, extract_sql_called_procedures,
    extract_sql_table_ops, normalize_http_route,
};
use rustc_hash::{FxHashMap, FxHashSet};

/// Grounds `Table`, `Procedure`, `Endpoint`, `ExternalService`, and `Topic` nodes downward onto
/// colored `CallArgument` nodes via `RelationshipKind::TargetedBy`.
pub(super) fn ground_semantic_targets(
    nodes: &[ExtractedNode],
    existing_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
) -> Vec<ExtractedEdge> {
    type TableEntry<'a> = (&'a str, Option<String>, &'a str);
    let mut tables_by_name: FxHashMap<String, Vec<TableEntry<'_>>> = FxHashMap::default();
    let mut procs_by_name: FxHashMap<String, Vec<&str>> = FxHashMap::default();
    let mut topics_by_name: FxHashMap<String, Vec<&str>> = FxHashMap::default();
    let mut ext_by_host: FxHashMap<String, Vec<&str>> = FxHashMap::default();
    let mut eps_by_route: FxHashMap<String, Vec<&str>> = FxHashMap::default();
    let mut eps_by_shape: FxHashMap<String, Vec<&str>> = FxHashMap::default();

    for n in nodes {
        let id = n.id.as_str();
        match n.kind {
            NodeKind::Table => {
                let leaf = n.name.rsplit('.').next().unwrap_or(&n.name).to_ascii_lowercase();
                if !leaf.is_empty() {
                    let sch = n
                        .prop("schema")
                        .and_then(|v| v.as_str())
                        .map(str::to_ascii_lowercase);
                    let fp = n.file_path.as_deref().or(n.path.as_deref()).unwrap_or_default();
                    tables_by_name.entry(leaf).or_default().push((id, sch, fp));
                }
            }
            NodeKind::Procedure => {
                let leaf = n.name.rsplit('.').next().unwrap_or(&n.name).to_ascii_lowercase();
                if !leaf.is_empty() {
                    procs_by_name.entry(leaf).or_default().push(id);
                }
            }
            NodeKind::Topic => {
                if !n.name.is_empty() {
                    topics_by_name
                        .entry(n.name.to_ascii_lowercase())
                        .or_default()
                        .push(id);
                }
            }
            NodeKind::ExternalService => {
                let host = n
                    .prop("host")
                    .or_else(|| n.prop("domain"))
                    .and_then(|v| v.as_str())
                    .unwrap_or(&n.name)
                    .to_ascii_lowercase();
                if !host.is_empty() {
                    ext_by_host.entry(host).or_default().push(id);
                }
            }
            NodeKind::Endpoint => {
                let raw_route = n
                    .prop("route")
                    .and_then(|v| v.as_str())
                    .or_else(|| n.name.split_once(':').map(|(_, r)| r))
                    .unwrap_or_default();
                let norm = normalize_route_key(raw_route);
                if !norm.is_empty() {
                    let shape = canonical_route_shape(&norm);
                    eps_by_route.entry(norm).or_default().push(id);
                    if !shape.is_empty() {
                        eps_by_shape.entry(shape).or_default().push(id);
                    }
                }
            }
            _ => {}
        }
    }

    let mut out = Vec::new();
    let mut push_edge = |target_id: &str, arg_id: &str| {
        if existing_edges.insert((
            target_id.to_owned(),
            arg_id.to_owned(),
            RelationshipKind::TargetedBy,
        )) {
            out.push(ExtractedEdge::new(
                target_id,
                arg_id,
                RelationshipKind::TargetedBy,
            ));
        }
    };

    for n in nodes {
        if n.kind != NodeKind::CallArgument {
            continue;
        }
        let Some(nature_str) = n.prop("nature").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(raw_val) = n
            .prop("raw_expression")
            .or_else(|| n.prop("value"))
            .and_then(|v| v.as_str())
        else {
            continue;
        };
        let val = trim_quotes(raw_val.trim());
        if val.is_empty() {
            continue;
        }
        let arg_id = n.id.as_str();

        if nature_str == ParameterNature::SqlQuery.as_str() {
            let arg_fp = n.file_path.as_deref().or(n.path.as_deref()).unwrap_or_default();
            let arg_root = arg_fp.split('/').next().unwrap_or_default();
            for op in extract_sql_table_ops(val) {
                let leaf = op
                    .table_name
                    .rsplit('.')
                    .next()
                    .unwrap_or(&op.table_name)
                    .to_ascii_lowercase();
                let op_sch = op.schema.as_deref().map(str::to_ascii_lowercase);
                if let Some(tids) = tables_by_name.get(&leaf) {
                    for &(tid, ref tsch, tfp) in tids {
                        let schema_ok = match (&op_sch, tsch) {
                            (Some(os), Some(ts)) => os == ts,
                            (Some(os), None) => tid.contains(&format!(":ds:{os}:tbl:")),
                            (None, _) => {
                                tid.starts_with("ws:tbl:")
                                    || (!arg_root.is_empty()
                                        && tfp.split('/').next().unwrap_or_default() == arg_root)
                            }
                        };
                        if schema_ok {
                            push_edge(tid, arg_id);
                        }
                    }
                }
            }
            for proc_name in extract_sql_called_procedures(val) {
                let leaf = proc_name
                    .rsplit('.')
                    .next()
                    .unwrap_or(&proc_name)
                    .to_ascii_lowercase();
                if let Some(pids) = procs_by_name.get(&leaf) {
                    for &pid in pids {
                        push_edge(pid, arg_id);
                    }
                }
            }
        } else if nature_str == ParameterNature::UrlOrRoute.as_str() {
            if let Some((host, path)) = split_url_host_and_path(val) {
                if let Some(eids) = ext_by_host.get(&host.to_ascii_lowercase()) {
                    for &eid in eids {
                        push_edge(eid, arg_id);
                    }
                }
                ground_route_to_endpoints(
                    path,
                    arg_id,
                    &eps_by_route,
                    &eps_by_shape,
                    &mut push_edge,
                );
            } else {
                ground_route_to_endpoints(
                    val,
                    arg_id,
                    &eps_by_route,
                    &eps_by_shape,
                    &mut push_edge,
                );
            }
        } else if nature_str == ParameterNature::TopicOrQueue.as_str()
            && let Some(tids) = topics_by_name.get(&val.to_ascii_lowercase())
        {
            for &tid in tids {
                push_edge(tid, arg_id);
            }
        }
    }

    out
}

fn ground_route_to_endpoints(
    raw_route: &str,
    arg_id: &str,
    eps_by_route: &FxHashMap<String, Vec<&str>>,
    eps_by_shape: &FxHashMap<String, Vec<&str>>,
    push_edge: &mut impl FnMut(&str, &str),
) {
    let norm = normalize_route_key(raw_route);
    if norm.is_empty() || norm == "/" {
        return;
    }
    if let Some(exact) = eps_by_route.get(&norm) {
        for &ep_id in exact {
            push_edge(ep_id, arg_id);
        }
        return;
    }
    let shape = canonical_route_shape(&norm);
    if !shape.is_empty()
        && shape != "/*"
        && let Some(cands) = eps_by_shape.get(&shape)
    {
        for &ep_id in cands {
            push_edge(ep_id, arg_id);
        }
    }
}

fn normalize_route_key(raw: &str) -> String {
    let before_query = raw.split('?').next().unwrap_or(raw).trim();
    if before_query.is_empty() || (!before_query.starts_with('/') && !before_query.contains('/')) {
        return String::new();
    }
    normalize_http_route("", before_query).to_ascii_lowercase()
}

fn canonical_route_shape(route: &str) -> String {
    let mut segs = Vec::new();
    for seg in route.split('/') {
        if seg.is_empty() {
            continue;
        }
        let is_param = seg.starts_with(':')
            || (seg.starts_with('{') && seg.ends_with('}'))
            || seg.contains("${")
            || seg.chars().all(|c| c.is_ascii_digit());
        segs.push(if is_param { "*" } else { seg });
    }
    if segs.is_empty() {
        String::new()
    } else {
        format!("/{}", segs.join("/"))
    }
}

fn split_url_host_and_path(val: &str) -> Option<(&str, &str)> {
    let rest = val
        .strip_prefix("https://")
        .or_else(|| val.strip_prefix("http://"))?;
    let (host_port, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let host = host_port.split(':').next().unwrap_or(host_port);
    (!host.is_empty()).then_some((host, path))
}

fn trim_quotes(s: &str) -> &str {
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"'))
            || (s.starts_with('\'') && s.ends_with('\''))
            || (s.starts_with('`') && s.ends_with('`')))
    {
        &s[1..s.len() - 1]
    } else {
        s
    }
}
