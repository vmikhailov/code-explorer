//! Extended MCP tool handlers achieving 100% parity with the C# MCP server:
//! - `fetch_code_snippets`
//! - `get_file_outline`
//! - `get_service_contracts`
//! - `get_workspace_clusters`
//! - saved Cypher query loading & structural anomaly checks (`check_semantic_gates`)

use crate::protocol::CallToolResult;
use crate::workspace::WorkspacePaths;
use ce_parser_sdk::ParserRegistry;
use ce_storage::GraphStore;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Deserialize)]
struct SnippetRequest {
    file_path: String,
    start_line: usize,
    end_line: usize,
}

/// Fetches exact 1-based inclusive line ranges from workspace files,
/// formatted identically to C# `fetch_code_snippets` markdown blocks.
pub fn fetch_code_snippets(
    paths: &WorkspacePaths,
    registry: &ParserRegistry,
    nodes_yaml: &str,
) -> CallToolResult {
    let requests: Vec<SnippetRequest> = match serde_yaml::from_str(nodes_yaml) {
        Ok(v) => v,
        Err(e) => {
            return CallToolResult::error(format!(
                "Invalid 'nodes' YAML list (expected items with file_path, start_line, end_line): {e}"
            ));
        }
    };

    if requests.is_empty() {
        return CallToolResult::text("No snippet requests provided.");
    }

    let root_canon = std::fs::canonicalize(&paths.root).unwrap_or_else(|_| paths.root.clone());
    let mut out = String::new();

    for req in requests.into_iter().take(50) {
        let candidate = resolve_safe_path(&root_canon, &req.file_path);
        let Some(full_path) = candidate else {
            out.push_str(&format!(
                "### File: `{}` (Lines {}-{})\nError: Path escapes workspace root or is invalid.\n\n",
                req.file_path, req.start_line, req.end_line
            ));
            continue;
        };

        let content = match std::fs::read_to_string(&full_path) {
            Ok(c) => c,
            Err(e) => {
                out.push_str(&format!(
                    "### File: `{}` (Lines {}-{})\nError: Failed to read file: {e}\n\n",
                    req.file_path, req.start_line, req.end_line
                ));
                continue;
            }
        };

        let lines: Vec<&str> = content.lines().collect();
        let total = lines.len();
        let start = req.start_line.max(1).min(total.max(1));
        let end = req.end_line.max(start).min(total.max(1));
        let lang = fence_lang_for_path(registry, &req.file_path);
        out.push_str(&format!(
            "### File: `{}` (Lines {}-{})\n```{lang}\n",
            req.file_path, start, end
        ));
        if total > 0 {
            for line in &lines[start - 1..end] {
                out.push_str(line);
                out.push('\n');
            }
        }
        out.push_str("```\n");
    }

    CallToolResult::text(out.trim_end().to_owned())
}

fn fence_lang_for_path(registry: &ParserRegistry, path: &str) -> &'static str {
    let Some(parser) = registry.get_for_path(path) else {
        return "";
    };
    let id = parser.id().as_str();
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    match id {
        "typescript" if ext.eq_ignore_ascii_case("tsx") => "tsx",
        "typescript" if ext.eq_ignore_ascii_case("jsx") => "jsx",
        "typescript"
            if ext.eq_ignore_ascii_case("js")
                || ext.eq_ignore_ascii_case("mjs")
                || ext.eq_ignore_ascii_case("cjs") =>
        {
            "javascript"
        }
        "terraform" => "hcl",
        "shell" if ext.eq_ignore_ascii_case("ps1") => "powershell",
        "shell" => "bash",
        _ => id,
    }
}

/// Returns a structural AST outline in compact tabular YAML (`columns` + `rows`)
/// matching C# `get_file_outline`.
pub fn get_file_outline(
    store: &GraphStore,
    paths: &WorkspacePaths,
    raw_path: &str,
) -> CallToolResult {
    let norm = normalize_rel_path(&paths.root, raw_path);
    let empty_params = BTreeMap::new();
    let has_files = store
        .query_node_count_by_kind(ce_ontology::NodeKind::File)
        .unwrap_or(0)
        > 0;
    let res = if has_files && !norm.is_empty() && norm != "." {
        let escaped = norm.replace('\'', "''");
        let exact_cypher = format!(
            "MATCH (f:File)<-[:DECLARED_IN]-(n) \
             WHERE f.path = '{escaped}' \
               AND (n:Type OR n:Function OR n:Member OR n:Endpoint) \
             RETURN n.name AS name, labels(n) AS type, \
                    coalesce(n.start_line, n.line, 0) AS startLine, coalesce(n.end_line, n.line, 0) AS endLine, \
                    n.id AS symbol, coalesce(n.sub_kind, n.kind, '') AS subKind \
             ORDER BY startLine LIMIT 500"
        );
        match store.execute_cypher(&exact_cypher, &empty_params) {
            Ok(r) if !r.rows.is_empty() => r,
            Ok(_) => {
                let dir_cypher = format!(
                    "MATCH (f:File)<-[:DECLARED_IN]-(n) \
                     WHERE f.path STARTS WITH '{escaped}/' \
                       AND (n:Type OR n:Function OR n:Member OR n:Endpoint) \
                     RETURN n.name AS name, labels(n) AS type, \
                            coalesce(n.start_line, n.line, 0) AS startLine, coalesce(n.end_line, n.line, 0) AS endLine, \
                            n.id AS symbol, coalesce(n.sub_kind, n.kind, '') AS subKind \
                     ORDER BY f.path, startLine LIMIT 500"
                );
                match store.execute_cypher(&dir_cypher, &empty_params) {
                    Ok(r) => r,
                    Err(e) => return CallToolResult::error(format!("Failed to query outline: {e}")),
                }
            }
            Err(e) => return CallToolResult::error(format!("Failed to query outline: {e}")),
        }
    } else {
        let cypher = if has_files {
            "MATCH (f:File)<-[:DECLARED_IN]-(n) \
             WHERE n:Type OR n:Function OR n:Member OR n:Endpoint \
             RETURN n.name AS name, labels(n) AS type, \
                    coalesce(n.start_line, n.line, 0) AS startLine, coalesce(n.end_line, n.line, 0) AS endLine, \
                    n.id AS symbol, coalesce(n.sub_kind, n.kind, '') AS subKind \
             ORDER BY f.path, startLine LIMIT 500"
                .to_owned()
        } else if norm.is_empty() || norm == "." {
            "MATCH (n) WHERE (n:Type OR n:Function OR n:Member OR n:Endpoint) \
             AND n.file_path IS NOT NULL \
             RETURN n.name AS name, labels(n) AS type, \
                    coalesce(n.start_line, n.line, 0) AS startLine, coalesce(n.end_line, n.line, 0) AS endLine, \
                    n.id AS symbol, coalesce(n.sub_kind, n.kind, '') AS subKind \
             ORDER BY n.file_path, startLine LIMIT 500"
                .to_owned()
        } else {
            let escaped = norm.replace('\'', "''");
            format!(
                "MATCH (n) WHERE (n:Type OR n:Function OR n:Member OR n:Endpoint) \
                 AND (n.file_path = '{escaped}' OR n.file_path STARTS WITH '{escaped}/') \
                 RETURN n.name AS name, labels(n) AS type, \
                        coalesce(n.start_line, n.line, 0) AS startLine, coalesce(n.end_line, n.line, 0) AS endLine, \
                        n.id AS symbol, coalesce(n.sub_kind, n.kind, '') AS subKind \
                 ORDER BY n.file_path, startLine LIMIT 500"
            )
        };
        match store.execute_cypher(&cypher, &empty_params) {
            Ok(r) => r,
            Err(e) => return CallToolResult::error(format!("Failed to query outline: {e}")),
        }
    };

    let rows: Vec<Vec<Value>> = res
        .rows
        .into_iter()
        .map(|row| {
            let name = row.first().cloned().unwrap_or(Value::Null);
            let raw_kind = match row.get(1) {
                Some(Value::Array(arr)) => arr.first().and_then(Value::as_str).unwrap_or(""),
                Some(Value::String(s)) => s.as_str(),
                _ => "",
            };
            let sub_kind = row.get(5).and_then(Value::as_str).unwrap_or("");
            let kind = Value::String(format_outline_kind(raw_kind, sub_kind));
            let start_line = row.get(2).cloned().unwrap_or(json!(0));
            let end_line = row.get(3).cloned().unwrap_or(json!(0));
            let symbol = row.get(4).cloned().unwrap_or(Value::Null);
            vec![name, kind, start_line, end_line, symbol]
        })
        .collect();

    format_yaml_val(&json!({
        "columns": ["name", "type", "startLine", "endLine", "symbol"],
        "rows": rows
    }))
}

/// Inspects service contracts (ingress endpoints/topics, egress external services, entry points, and flows).
pub fn get_service_contracts(
    store: &GraphStore,
    service_name: &str,
    direction: &str,
    entry_point: Option<&str>,
    max_depth: usize,
) -> CallToolResult {
    get_service_contracts_inner(store, None, service_name, direction, entry_point, max_depth)
}

/// Registry-backed variant of [`get_service_contracts`] using [`ParserRegistry::match_manifest_parser`].
pub fn get_service_contracts_with_registry(
    store: &GraphStore,
    registry: &ParserRegistry,
    service_name: &str,
    direction: &str,
    entry_point: Option<&str>,
    max_depth: usize,
) -> CallToolResult {
    get_service_contracts_inner(
        store,
        Some(registry),
        service_name,
        direction,
        entry_point,
        max_depth,
    )
}

fn get_service_contracts_inner(
    store: &GraphStore,
    registry: Option<&ParserRegistry>,
    service_name: &str,
    direction: &str,
    entry_point: Option<&str>,
    max_depth: usize,
) -> CallToolResult {
    let escaped = service_name.replace('\'', "''").to_ascii_lowercase();
    let proj_q = format!(
        "MATCH (p) WHERE (p:Project OR p:Service OR p:App OR p:Worker OR p:CliTool) \
         AND toLower(p.name) CONTAINS '{escaped}' \
         RETURN p.id AS id, p.name AS name, coalesce(p.language, p.project_type, '') AS language, \
                coalesce(p.path, '') AS path LIMIT 20"
    );
    let empty_params = BTreeMap::new();
    let proj_res = match store.execute_cypher(&proj_q, &empty_params) {
        Ok(r) => r,
        Err(e) => return CallToolResult::error(format!("Service lookup failed: {e}")),
    };

    if proj_res.rows.is_empty() {
        return format_yaml_val(&json!({
            "service": service_name,
            "direction": direction,
            "matched_projects": [],
            "ingress": [],
            "egress": [],
            "databases": [],
            "subscribed_topics": [],
            "published_topics": [],
            "entry_points": [],
            "flows": []
        }));
    }

    let mut seen_proj_ids = BTreeSet::new();
    let matched_projects: Vec<Value> = proj_res
        .rows
        .iter()
        .filter_map(|r| {
            let id = r.first().and_then(Value::as_str).unwrap_or("");
            if !seen_proj_ids.insert(id.to_owned()) {
                return None;
            }
            Some(json!({
                "id": id,
                "name": r.get(1).and_then(Value::as_str).unwrap_or(""),
                "language": r.get(2).and_then(Value::as_str).unwrap_or(""),
                "path": r.get(3).and_then(Value::as_str).unwrap_or(""),
            }))
        })
        .collect();

    let project_paths: Vec<String> = proj_res
        .rows
        .iter()
        .filter_map(|r| r.get(3).and_then(Value::as_str))
        .filter(|s| !s.is_empty())
        .map(|s| {
            let norm = s.replace('\\', "/");
            let trimmed = norm.trim_end_matches('/');
            // If `p.path` points to a manifest file (e.g. `bff/package.json` or `src/App/App.csproj`),
            // strip only genuine manifest filenames — never strip dotted project directory names
            // like `src/Basket.API` or `src/Ordering.Domain`.
            let looks_like_manifest_file =
                registry.is_some_and(|r| r.match_manifest_parser(trimmed).is_some());
            if looks_like_manifest_file {
                trimmed
                    .rsplit_once('/')
                    .map_or("", |(dir, _)| dir)
                    .to_owned()
            } else {
                trimmed.to_owned()
            }
        })
        .filter(|s| !s.is_empty())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();

    let mut ingress = Vec::new();
    let mut egress = Vec::new();
    let mut entry_points = Vec::new();
    let mut flows = Vec::new();
    let mut databases = BTreeSet::new();
    let mut subscribed_topics = BTreeSet::new();
    let mut published_topics = BTreeSet::new();
    let mut outbound_service_calls = BTreeSet::new();
    let mut external_services = BTreeSet::new();

    if matches!(direction, "all" | "ingress" | "entry_points" | "flow") {
        let ep_q = format!(
            "MATCH (s)-[:EXPOSES|CONTAINS]->(e:Endpoint) \
             WHERE (s:Project OR s:Service OR s:App OR s:Worker OR s:CliTool) \
               AND toLower(s.name) CONTAINS '{escaped}' \
             RETURN DISTINCT e.name AS name, e.http_method AS method, \
                    coalesce(e.route_template, e.route, '') AS route, \
                    coalesce(e.file_path, e.path, '') AS file, \
                    coalesce(e.start_line, e.line, 0) AS line \
             ORDER BY name LIMIT 500"
        );
        if let Ok(r) = store.execute_cypher(&ep_q, &empty_params) {
            for row in r.rows {
                let file = row.get(3).and_then(Value::as_str).unwrap_or("");
                let name = row.first().and_then(Value::as_str).unwrap_or("");
                let route = row.get(2).and_then(Value::as_str).unwrap_or("");
                if let Some(ep_filter) = entry_point {
                    let f_low = ep_filter.to_ascii_lowercase();
                    if !name.to_ascii_lowercase().contains(&f_low)
                        && !route.to_ascii_lowercase().contains(&f_low)
                    {
                        continue;
                    }
                }
                let item = json!({
                    "kind": "Endpoint",
                    "name": name,
                    "method": row.get(1).cloned().unwrap_or(Value::Null),
                    "route": route,
                    "file": file,
                    "line": row.get(4).cloned().unwrap_or(Value::Null),
                });
                if direction == "entry_points" {
                    entry_points.push(item);
                } else {
                    ingress.push(item);
                }
            }
        }

        let entry_q = "MATCH (ep:EntryPoint) RETURN ep.name AS name, \
                       coalesce(ep.kind, ep.entry_type, '') AS entry_type, \
                       coalesce(ep.file_path, ep.path, '') AS file, \
                       coalesce(ep.start_line, ep.line, 0) AS line LIMIT 200";
        if let Ok(r) = store.execute_cypher(entry_q, &empty_params) {
            for row in r.rows {
                let file = row.get(2).and_then(Value::as_str).unwrap_or("");
                if !path_matches_any(file, &project_paths) {
                    continue;
                }
                entry_points.push(json!({
                    "kind": "EntryPoint",
                    "name": row.first().and_then(Value::as_str).unwrap_or(""),
                    "entry_type": row.get(1).and_then(Value::as_str).unwrap_or(""),
                    "file": file,
                    "line": row.get(3).cloned().unwrap_or(Value::Null),
                }));
            }
        }

        let sub_q = format!(
            "MATCH (s)-[:SUBSCRIBES_TO]->(t:Topic) WHERE toLower(s.name) CONTAINS '{escaped}' \
             RETURN t.name LIMIT 200"
        );
        if let Ok(r) = store.execute_cypher(&sub_q, &empty_params) {
            for row in r.rows {
                if let Some(name) = row.first().and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    subscribed_topics.insert(name.to_owned());
                }
            }
        }
        let sub_rev_q = format!(
            "MATCH (t:Topic)-[:SUBSCRIBED_BY]->(s) WHERE toLower(s.name) CONTAINS '{escaped}' \
             RETURN t.name LIMIT 200"
        );
        if let Ok(r) = store.execute_cypher(&sub_rev_q, &empty_params) {
            for row in r.rows {
                if let Some(name) = row.first().and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    subscribed_topics.insert(name.to_owned());
                }
            }
        }
    }

    if matches!(direction, "all" | "egress" | "flow") {
        let eg_q = "MATCH (fn:Function)-[:SERVICE_CALL]->(es:ExternalService) \
                    RETURN fn.name AS caller, fn.file_path AS file, es.name AS service, \
                           es.scheme AS scheme, es.host AS host LIMIT 500";
        if let Ok(r) = store.execute_cypher(eg_q, &empty_params) {
            for row in r.rows {
                let file = row.get(1).and_then(Value::as_str).unwrap_or("");
                if !path_matches_any(file, &project_paths) {
                    continue;
                }
                egress.push(json!({
                    "kind": "ExternalService",
                    "caller": row.first().and_then(Value::as_str).unwrap_or(""),
                    "file": file,
                    "service": row.get(2).and_then(Value::as_str).unwrap_or(""),
                    "scheme": row.get(3).cloned().unwrap_or(Value::Null),
                    "host": row.get(4).cloned().unwrap_or(Value::Null),
                }));
            }
        }

        let svc_call_q = format!(
            "MATCH (s)-[:SERVICE_CALL]->(t) \
             WHERE (s:Project OR s:Service OR s:App OR s:Worker OR s:CliTool) \
               AND toLower(s.name) CONTAINS '{escaped}' \
             RETURN labels(t)[0] AS t_kind, t.name AS t_name LIMIT 200"
        );
        if let Ok(r) = store.execute_cypher(&svc_call_q, &empty_params) {
            for row in r.rows {
                let t_kind = row.first().and_then(Value::as_str).unwrap_or("");
                let t_name = row.get(1).and_then(Value::as_str).unwrap_or("");
                if t_name.is_empty() {
                    continue;
                }
                if t_kind == "ExternalService" {
                    if t_name != "ArbitraryInternetResource" {
                        external_services.insert(t_name.to_owned());
                    }
                } else {
                    outbound_service_calls.insert(t_name.to_owned());
                }
            }
        }

        let db_q = format!(
            "MATCH (s)-[:USES_DB|QUERIES_DB]->(d:Database) \
             WHERE toLower(s.name) CONTAINS '{escaped}' RETURN d.name LIMIT 200"
        );
        if let Ok(r) = store.execute_cypher(&db_q, &empty_params) {
            for row in r.rows {
                if let Some(name) = row.first().and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    databases.insert(name.to_owned());
                }
            }
        }

        let pub_q = format!(
            "MATCH (s)-[:PUBLISHES_TO]->(t:Topic) WHERE toLower(s.name) CONTAINS '{escaped}' \
             RETURN t.name LIMIT 200"
        );
        if let Ok(r) = store.execute_cypher(&pub_q, &empty_params) {
            for row in r.rows {
                if let Some(name) = row.first().and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    published_topics.insert(name.to_owned());
                }
            }
        }
        let pub_rev_q = format!(
            "MATCH (t:Topic)-[:PUBLISHED_BY]->(s) WHERE toLower(s.name) CONTAINS '{escaped}' \
             RETURN t.name LIMIT 200"
        );
        if let Ok(r) = store.execute_cypher(&pub_rev_q, &empty_params) {
            for row in r.rows {
                if let Some(name) = row.first().and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    published_topics.insert(name.to_owned());
                }
            }
        }
    }

    if direction == "flow" {
        let dep_q = "MATCH (a:Project)-[:DEPENDS_ON]->(b:Project) RETURN a.name, b.name LIMIT 1000";
        if let Ok(r) = store.execute_cypher(dep_q, &empty_params) {
            let mut adj: HashMap<String, Vec<String>> = HashMap::new();
            for row in r.rows {
                if let (Some(a), Some(b)) = (
                    row.first().and_then(Value::as_str),
                    row.get(1).and_then(Value::as_str),
                ) {
                    adj.entry(a.to_owned()).or_default().push(b.to_owned());
                }
            }
            let seeds: Vec<String> = proj_res
                .rows
                .iter()
                .filter_map(|r| r.get(1).and_then(Value::as_str).map(str::to_owned))
                .collect();
            let mut visited: BTreeSet<String> = BTreeSet::new();
            let mut queue: VecDeque<(String, usize)> = VecDeque::new();
            for s in seeds {
                visited.insert(s.clone());
                queue.push_back((s, 0));
            }
            while let Some((cur, depth)) = queue.pop_front() {
                if depth >= max_depth {
                    continue;
                }
                if let Some(nexts) = adj.get(&cur) {
                    for nxt in nexts {
                        flows.push(json!({ "from": cur, "to": nxt, "hop": depth + 1 }));
                        if visited.insert(nxt.clone()) {
                            queue.push_back((nxt.clone(), depth + 1));
                        }
                    }
                }
            }
        }
    }

    format_yaml_val(&json!({
        "service": service_name,
        "direction": direction,
        "matched_projects": matched_projects,
        "ingress": ingress,
        "egress": egress,
        "outbound_service_calls": outbound_service_calls.into_iter().collect::<Vec<_>>(),
        "external_services": external_services.into_iter().collect::<Vec<_>>(),
        "databases": databases.into_iter().collect::<Vec<_>>(),
        "subscribed_topics": subscribed_topics.into_iter().collect::<Vec<_>>(),
        "published_topics": published_topics.into_iter().collect::<Vec<_>>(),
        "entry_points": entry_points,
        "flows": flows
    }))
}

/// Partitions workspace projects into Leiden modularity clusters & shared-library hubs,
/// or extracts a Personalized PageRank (`alpha = 0.85`) neighborhood slice around `seeds`.
pub fn get_workspace_clusters(
    store: &GraphStore,
    workspace_root: Option<&Path>,
    cluster_name: Option<&str>,
    seeds: &[String],
    resolution: f64,
    hub_threshold: f64,
    max_units: usize,
) -> CallToolResult {
    let svc = ce_analysis::AnalysisService::new(store);
    if !seeds.is_empty() {
        return match svc.slice_workspace_subgraph(seeds, max_units, 0.85) {
            Ok(report) => match serde_yaml::to_string(&report) {
                Ok(s) => CallToolResult::text(s),
                Err(e) => CallToolResult::error(e.to_string()),
            },
            Err(e) => CallToolResult::error(e.to_string()),
        };
    }

    let manual_cfg: Option<Value> = workspace_root.and_then(|root| {
        let path = ce_storage::resolve_ce_data_dir(root).join("clusters.json");
        std::fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
    });

    match svc.partition_workspace_clusters(
        cluster_name,
        resolution,
        hub_threshold,
        manual_cfg.as_ref(),
    ) {
        Ok(report) => match serde_yaml::to_string(&report) {
            Ok(s) => CallToolResult::text(s),
            Err(e) => CallToolResult::error(e.to_string()),
        },
        Err(e) => CallToolResult::error(e.to_string()),
    }
}

/// Lists saved `.cypher` queries under `.ce/queries/`.
pub fn list_saved_queries(paths: &WorkspacePaths) -> CallToolResult {
    let mut queries = Vec::new();
    let dir = ce_storage::resolve_ce_data_dir(&paths.root).join("queries");
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) == Some("cypher")
                && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
            {
                queries.push(json!({
                    "name": stem,
                    "path": p.display().to_string()
                }));
            }
        }
    }
    format_yaml_val(&json!({
        "saved_queries_count": queries.len(),
        "saved_queries": queries
    }))
}

/// Loads a saved Cypher query by name from `.ce/queries/`.
pub fn load_saved_query(paths: &WorkspacePaths, name: &str) -> Result<String, String> {
    let clean = name.trim().trim_end_matches(".cypher");
    if clean.is_empty() || clean.contains('/') || clean.contains('\\') || clean.contains("..") {
        return Err(format!("Invalid savedQuery name '{name}'."));
    }
    let p = ce_storage::resolve_ce_data_dir(&paths.root)
        .join("queries")
        .join(format!("{clean}.cypher"));
    if p.is_file() {
        return std::fs::read_to_string(&p)
            .map_err(|e| format!("Failed to read {}: {e}", p.display()));
    }
    Err(format!(
        "Saved query '{clean}' not found in .ce/queries/."
    ))
}

/// Parses `parameters` from either a JSON object or a YAML/JSON string mapping.
pub fn parse_cypher_parameters(val: Option<&Value>) -> Map<String, Value> {
    match val {
        Some(Value::Object(map)) => map.clone(),
        Some(Value::String(s)) if !s.trim().is_empty() => {
            serde_yaml::from_str::<Map<String, Value>>(s).unwrap_or_default()
        }
        _ => Map::new(),
    }
}

/// Runs structural anomaly detection (`dead_code`, `god_objects`, `empty_catches`, or `all`).
pub fn check_structural_anomalies(
    store: &GraphStore,
    mode: &str,
    project_name: Option<&str>,
    limit: usize,
) -> CallToolResult {
    let proj_opt = project_name.map(str::trim).filter(|s| !s.is_empty());
    let mut params = BTreeMap::new();
    let proj_where = if let Some(proj) = proj_opt {
        params.insert("proj".to_owned(), Value::String(proj.to_ascii_lowercase()));
        "toLower(p.name) CONTAINS $proj AND "
    } else {
        ""
    };
    let mut out = Map::new();
    if let Some(proj) = proj_opt {
        out.insert("project".into(), Value::String(proj.to_owned()));
    }
    out.insert("mode".into(), Value::String(mode.to_owned()));

    if matches!(mode, "all" | "god_objects") {
        let q = format!(
            "MATCH (p:Project)-[:CONTAINS]->(file:File)<-[:DECLARED_IN]-(n) \
             WHERE {proj_where}(n:Type OR n:Function) \
               AND NOT coalesce(n.is_test, false) \
               AND (coalesce(n.end_line, 0) - coalesce(n.start_line, 0)) >= 300 \
             RETURN labels(n) AS kind, coalesce(n.file_path, file.file_path) AS file, \
                    n.start_line AS line, n.name AS symbol, \
                    (coalesce(n.end_line, 0) - coalesce(n.start_line, 0)) AS loc \
             ORDER BY loc DESC LIMIT {limit}"
        );
        if let Ok(r) = store.execute_cypher(&q, &params) {
            out.insert("god_objects".into(), rows_to_json(&r.columns, &r.rows));
        }
    }

    if matches!(mode, "all" | "empty_catches") {
        let q = format!(
            "MATCH (p:Project)-[:CONTAINS]->(file:File)<-[:DECLARED_IN]-(fn:Function)-[:DECLARES|CONTAINS*1..6]->(s:Scope) \
             WHERE {proj_where}s.scope_kind = 'catch' AND coalesce(s.is_empty, false) = true \
               AND NOT coalesce(s.is_test, false) \
             RETURN coalesce(s.file_path, file.file_path) AS file, \
                    coalesce(s.start_line, s.line) AS line, s.name AS symbol LIMIT {limit}"
        );
        if let Ok(r) = store.execute_cypher(&q, &params) {
            out.insert("empty_catches".into(), rows_to_json(&r.columns, &r.rows));
        }
    }

    if matches!(mode, "all" | "dead_code") {
        let q = format!(
            "MATCH (p:Project)-[:CONTAINS]->(file:File)<-[:DECLARED_IN]-(f:Function) \
             WHERE {proj_where}NOT coalesce(f.is_test, false) \
               AND NOT coalesce(file.is_test, false) \
               AND f.name <> '<module_init>' \
               AND NOT coalesce(f.is_module_init, false) \
               AND NOT coalesce(f.language, file.language, '') IN [\
                   'ci_pipeline', 'docker', 'ansible', 'systemd', 'reverse_proxy', \
                   'openapi', 'graphql', 'proto', 'thrift', 'avro', 'wsdl', \
                   'gherkin', 'http_file', 'make', 'helm_tpl'\
               ] \
               AND NOT ()-[:CALLS|TRIGGERS|EXPOSED_BY|IMPLEMENTED_BY]->(f) \
               AND NOT (f)-[:HANDLES|HANDLES_COMMAND|HANDLES_QUERY|HANDLES_EVENT]->() \
             RETURN coalesce(f.file_path, file.file_path) AS file, \
                    f.start_line AS line, f.name AS symbol LIMIT {limit}"
        );
        if let Ok(r) = store.execute_cypher(&q, &params) {
            out.insert("dead_code".into(), rows_to_json(&r.columns, &r.rows));
        }
    }

    format_yaml_val(&Value::Object(out))
}

/// Extracts modified file paths from a unified `git diff` string (`+++ b/<path>`).
pub fn extract_paths_from_git_diff(diff: &str) -> Vec<String> {
    let mut paths = Vec::new();
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("+++ b/") {
            let trimmed = rest.trim();
            if !trimmed.is_empty() && trimmed != "/dev/null" {
                paths.push(trimmed.to_owned());
            }
        }
    }
    paths
}

fn rows_to_json(cols: &[String], rows: &[Vec<Value>]) -> Value {
    let items: Vec<Value> = rows
        .iter()
        .map(|row| {
            let mut m = Map::new();
            for (i, col) in cols.iter().enumerate() {
                m.insert(col.clone(), row.get(i).cloned().unwrap_or(Value::Null));
            }
            Value::Object(m)
        })
        .collect();
    Value::Array(items)
}

fn resolve_safe_path(workspace_root: &Path, raw: &str) -> Option<PathBuf> {
    let p = Path::new(raw);
    let candidate = if p.is_absolute() {
        p.to_path_buf()
    } else {
        // Reject explicit parent-dir escapes before canonicalize.
        if p.components().any(|c| matches!(c, Component::ParentDir)) {
            return None;
        }
        workspace_root.join(p)
    };
    let canon = std::fs::canonicalize(&candidate).ok()?;
    if canon.starts_with(workspace_root) {
        Some(canon)
    } else {
        None
    }
}

fn normalize_rel_path(workspace_root: &Path, raw: &str) -> String {
    let p = Path::new(raw.trim());
    let rel = if p.is_absolute() {
        p.strip_prefix(workspace_root).unwrap_or(p)
    } else {
        p
    };
    rel.to_string_lossy()
        .replace('\\', "/")
        .trim_start_matches("./")
        .trim_end_matches('/')
        .to_owned()
}

fn path_matches_any(file: &str, prefixes: &[String]) -> bool {
    if prefixes.is_empty() {
        return true;
    }
    let norm = file.replace('\\', "/");
    prefixes
        .iter()
        .any(|p| p == "." || norm == *p || norm.starts_with(&format!("{p}/")))
}

fn format_outline_kind(raw_kind: &str, sub_kind: &str) -> String {
    if raw_kind == "Type" && !sub_kind.is_empty() {
        let lower = sub_kind.to_ascii_lowercase();
        match lower.as_str() {
            "class" => "Class".to_owned(),
            "interface" => "Interface".to_owned(),
            "struct" => "Struct".to_owned(),
            "enum" => "Enum".to_owned(),
            "record" => "Record".to_owned(),
            "trait" => "Trait".to_owned(),
            _ => sub_kind.to_owned(),
        }
    } else {
        raw_kind.to_owned()
    }
}

fn format_yaml_val(v: &Value) -> CallToolResult {
    match serde_yaml::to_string(v) {
        Ok(s) => CallToolResult::text(s),
        Err(e) => CallToolResult::error(format!("YAML serialization error: {e}")),
    }
}
