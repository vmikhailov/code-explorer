//! `/api/ontology*` and `/api/catalog/*` DTO builders matching C# `CodeExplorer.Server`
//! and `vscode-extension` (`OntologyExplorerView`, `CodeExplorerTreeDataProvider`).

use crate::routes::ServerContext;
use ce_ontology::{
    NodeKind, RelationshipKind, decode_node_kind, node_kinds_in_sql, rel_kinds_in_sql,
};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;

const BUNDLED_ONTOLOGY_JSON: &str = include_str!("ontology_schema.json");

fn cached_ontology_schema() -> &'static Value {
    static SCHEMA: OnceLock<Value> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(BUNDLED_ONTOLOGY_JSON).unwrap_or_else(|_| json!({})))
}

/// `GET /api/ontology`: `{ schema, workspace: { totalNodes, totalEdges, nodeCounts, relationshipCounts } }`.
pub fn build_ontology_schema_response(ctx: &ServerContext) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let (raw_total_nodes, total_edges) = store.get_graph_counts().unwrap_or((0, 0));
    let tax = store.get_taxonomy().map_err(|e| e.to_string())?;

    let is_sys = |label: &str| {
        NodeKind::from_label(label).is_some_and(NodeKind::is_system_node)
    };

    let mut total_nodes: u64 = 0;
    let mut has_any_non_sys = false;
    let mut node_counts = Map::new();
    for nk in tax.node_kinds {
        if is_sys(&nk.kind) {
            continue;
        }
        has_any_non_sys = true;
        total_nodes += nk.count;
        node_counts.insert(nk.kind, json!(nk.count));
    }
    if !has_any_non_sys && node_counts.is_empty() {
        total_nodes = raw_total_nodes;
    }
    let mut rel_counts = Map::new();
    for rk in tax.relationship_kinds {
        rel_counts.insert(rk.kind, json!(rk.count));
    }
    let observed_triples: Vec<Value> = tax
        .triples
        .into_iter()
        .filter(|t| !is_sys(&t.from_kind) && !is_sys(&t.to_kind))
        .map(|t| {
            json!({
                "fromKind": t.from_kind,
                "rel": t.relationship,
                "toKind": t.to_kind,
                "count": t.count
            })
        })
        .collect();

    Ok(json!({
        "schema": cached_ontology_schema(),
        "workspace": {
            "totalNodes": total_nodes,
            "totalEdges": total_edges,
            "nodeCounts": node_counts,
            "relationshipCounts": rel_counts,
            "observedTriples": observed_triples
        }
    }))
}

// (kind, label, icon, skip_when_zero)
type LayerCategoryDef = (&'static str, &'static str, &'static str, bool);
type LayerDef = (
    i32,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static [LayerCategoryDef],
);

const LAYER_1_CATS: &[LayerCategoryDef] = &[
    ("File", "Files", "file-code", false),
    ("Folder", "Folders", "folder", false),
    ("GitSettings", "Git Settings", "git-commit", false),
    ("ScanIssue", "Scan Issues", "warning", false),
];
const LAYER_2_CATS: &[LayerCategoryDef] = &[
    ("Project", "Projects", "project", false),
    ("EntryPoint", "Entry Points", "zap", true),
    ("Package", "Packages & Dependencies", "package", false),
];
const LAYER_3_CATS: &[LayerCategoryDef] = &[
    ("Type", "Types (Classes, Interfaces)", "symbol-class", false),
    ("Function", "Functions & Methods", "symbol-method", false),
    ("Member", "Members & Fields", "symbol-field", false),
    ("Parameter", "Semantic Parameters", "symbol-parameter", false),
    ("CallArgument", "Semantic Arguments", "symbol-variable", false),
    ("CallLiteral", "Call Literals", "quote", false),
    ("Scope", "Control & Resource Scopes", "shield-alert", false),
];
const LAYER_4_CATS: &[LayerCategoryDef] = &[
    ("App", "Applications", "browser", false),
    ("Service", "Services", "server-process", false),
    ("Worker", "Workers", "gear", false),
    ("CliTool", "CLI Tools", "terminal", false),
    ("Library", "Libraries & SDKs", "library", false),
    ("TestSuite", "Test Suites", "beaker", false),
    (
        "Endpoint",
        "API & Message Endpoints (REST, gRPC, WS, MSG)",
        "radio-tower",
        false,
    ),
    ("Topic", "Message Topics & Queues", "mail", false),
    (
        "ExternalService",
        "External Services & Resources",
        "globe",
        false,
    ),
    ("Cloud", "Cloud Platforms & Vendors", "cloud", true),
    (
        "Policy",
        "Authorization Policies & Guards",
        "lock",
        true,
    ),
    ("CloudResource", "Cloud Resources", "cloud-upload", false),
    ("Job", "Scheduled Jobs & Workflows", "clock", true),
    ("Database", "Databases & Storage", "database", false),
    ("DbSchema", "Database Schemas", "symbol-namespace", true),
    ("Table", "Tables & Views", "table", false),
    ("Procedure", "Stored Procedures", "database", true),
    ("Cache", "Caches & Regions", "zap", true),
    (
        "Transaction",
        "Transaction Boundaries",
        "shield-check",
        true,
    ),
    ("Query", "SQL Queries", "search", true),
    ("Message", "CQRS Messages", "comment", true),
];
const LAYER_5_CATS: &[LayerCategoryDef] = &[
    ("Domain", "Domains", "globe", false),
    ("BoundedContext", "Bounded Contexts", "layers", false),
];

const ONTOLOGY_LAYERS: &[LayerDef] = &[
    (
        1,
        "File Structure",
        "Layer 1: File Structure",
        "Files, Folders, and Git configuration",
        "folder-library",
        LAYER_1_CATS,
    ),
    (
        2,
        "Project Structure",
        "Layer 2: Project Structure",
        "Logical compilation scopes, projects, and external packages",
        "project",
        LAYER_2_CATS,
    ),
    (
        3,
        "Syntax Structure",
        "Layer 3: Syntax Structure",
        "Abstract Syntax Tree declarations (Types, Methods, Fields, Variables)",
        "symbol-structure",
        LAYER_3_CATS,
    ),
    (
        4,
        "Semantic Structure",
        "Layer 4: Semantic Structure",
        "Runtime architecture (Services, Endpoints, Databases, Topics, External APIs)",
        "radio-tower",
        LAYER_4_CATS,
    ),
    (
        5,
        "Logical Structure",
        "Layer 5: Logical Structure",
        "Domain-Driven Design architecture (Domains, Bounded Contexts)",
        "globe",
        LAYER_5_CATS,
    ),
];

/// `GET /api/ontology/layers` and WS `GET_ONTOLOGY_LAYERS`.
pub fn build_ontology_layers_dto(ctx: &ServerContext) -> Value {
    let (total_edges, counts): (u64, HashMap<String, u64>) = ctx
        .open_store()
        .ok()
        .map(|s| {
            let (_, e) = s.get_graph_counts().unwrap_or((0, 0));
            let mut m: HashMap<String, u64> = s
                .get_taxonomy()
                .ok()
                .map(|tax| tax.node_kinds.into_iter().map(|nk| (nk.kind, nk.count)).collect())
                .unwrap_or_default();
            // Exclude internal `mediatr` / `in-memory` / `is_internal='true'` topics to match C# `GetMetadataAsync`.
            if let Ok(res) = s.execute_sql(
                &format!(
                    "SELECT count(*) FROM nodes WHERE kind = {} \
                     AND coalesce(json_extract(properties, '$.is_internal'), 'false') <> 'true' \
                     AND coalesce(json_extract(properties, '$.broker_type'), '') NOT IN ('mediatr', 'in-memory');",
                    NodeKind::Topic.id()
                ),
                &BTreeMap::new(),
            ) && let Some(cnt) = res.rows.first().and_then(|r| r.first()).and_then(Value::as_u64)
            {
                m.insert("Topic".to_owned(), cnt);
            }
            if let Some(fe) = m.get("FrontendApp").copied() {
                *m.entry("App".to_owned()).or_insert(0) += fe;
            }
            if let Some(sl) = m.get("SharedLibrary").copied() {
                *m.entry("Library".to_owned()).or_insert(0) += sl;
            }
            if let Some(ts) = m.get("Test").copied() {
                *m.entry("TestSuite".to_owned()).or_insert(0) += ts;
            }
            (e, m)
        })
        .unwrap_or_default();

    let mut grand_total_nodes = 0u64;
    let layers: Vec<Value> = ONTOLOGY_LAYERS
        .iter()
        .map(|(lid, name, title, desc, icon, cats)| {
            let mut total = 0u64;
            let mut cat_vals: Vec<Value> = Vec::with_capacity(cats.len());
            for (kind, label, cicon, skip_zero) in *cats {
                let cnt = counts.get(*kind).copied().unwrap_or(0);
                if *skip_zero && cnt == 0 {
                    continue;
                }
                total += cnt;
                cat_vals.push(json!({
                    "kind": kind,
                    "label": label,
                    "icon": cicon,
                    "count": cnt,
                    "layerId": lid
                }));
            }
            grand_total_nodes += total;
            json!({
                "layerId": lid,
                "name": name,
                "title": title,
                "description": desc,
                "icon": icon,
                "totalCount": total,
                "categories": cat_vals
            })
        })
        .collect();

    json!({
        "layers": layers,
        "totalNodes": grand_total_nodes,
        "totalEdges": total_edges
    })
}

fn dotnet_sort_strings(items: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut v: Vec<String> = items.into_iter().collect();
    v.sort_by(|a, b| {
        // Pass 1 (primary linguistic weight): compare full strings case-insensitively,
        // with non-alphanumeric punctuation sorting before alphanumeric characters.
        let mut ca = a.chars();
        let mut cb = b.chars();
        loop {
            match (ca.next(), cb.next()) {
                (Some(xa), Some(xb)) => {
                    let cat_a = !xa.is_ascii_alphanumeric();
                    let cat_b = !xb.is_ascii_alphanumeric();
                    if cat_a != cat_b {
                        return cat_b.cmp(&cat_a);
                    }
                    let la = xa.to_ascii_lowercase();
                    let lb = xb.to_ascii_lowercase();
                    if la != lb {
                        return la.cmp(&lb);
                    }
                }
                (None, Some(_)) => return std::cmp::Ordering::Less,
                (Some(_), None) => return std::cmp::Ordering::Greater,
                (None, None) => break,
            }
        }
        // Pass 2 (tertiary case weight on case-equal strings): lowercase precedes uppercase ('b' < 'B').
        for (xa, xb) in a.chars().zip(b.chars()) {
            if xa != xb {
                return xb.is_ascii_lowercase().cmp(&xa.is_ascii_lowercase());
            }
        }
        std::cmp::Ordering::Equal
    });
    v
}

/// Serializes a string literal matching `.NET` `System.Text.Json.JsonSerializer.Serialize` (`JavaScriptEncoder.Default`):
/// escapes `&`, `<`, `>`, `'`, `+`, control chars, and all non-ASCII characters as uppercase UTF-16 `\uXXXX`.
pub(crate) fn dotnet_json_str(s: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    let mut utf16_buf = [0u16; 2];
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\u0022"),
            '\\' => out.push_str("\\\\"),
            '\x08' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\x0c' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            '&' => out.push_str("\\u0026"),
            '<' => out.push_str("\\u003C"),
            '>' => out.push_str("\\u003E"),
            '\'' => out.push_str("\\u0027"),
            '+' => out.push_str("\\u002B"),
            c if ('\x20'..='\x7e').contains(&c) => out.push(c),
            c => {
                for &u in c.encode_utf16(&mut utf16_buf).iter() {
                    let _ = write!(out, "\\u{u:04X}");
                }
            }
        }
    }
    out.push('"');
    out
}

pub(crate) fn dotnet_json_str_array(val: Option<&Value>) -> String {
    let Some(arr) = val.and_then(Value::as_array) else {
        return "[]".to_owned();
    };
    let items: Vec<String> = arr
        .iter()
        .filter_map(Value::as_str)
        .map(dotnet_json_str)
        .collect();
    format!("[{}]", items.join(","))
}

fn to_pascal_case_bc(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return "Default".to_owned();
    }
    let mut out = String::with_capacity(trimmed.len());
    for p in trimmed.split(['_', '-', '.', ' ']) {
        let mut chars = p.chars();
        if let Some(first) = chars.next() {
            out.push(first.to_ascii_uppercase());
            out.push_str(chars.as_str());
        }
    }
    if out.is_empty() {
        trimmed.to_owned()
    } else {
        out
    }
}

fn fnv1a_u32(s: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in s.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

fn resolve_bc_colors(key: &str) -> (&'static str, &'static str) {
    match fnv1a_u32(key) % 6 {
        0 => ("#2563eb", "#1d4ed8"),
        1 => ("#059669", "#047857"),
        2 => ("#4f46e5", "#4338ca"),
        3 => ("#0891b2", "#0e7490"),
        4 => ("#d97706", "#b45309"),
        _ => ("#7c3aed", "#6d28d9"),
    }
}

fn resolve_domain_icon_bc(domain_name: &str) -> &'static str {
    const GENERIC_ICONS: &[&str] = &[
        "🏛️", "📦", "⚙️", "🌐", "📊", "🔒", "💬", "💼", "🔄", "🧩", "🎯", "📡", "🚀",
    ];
    if domain_name.trim().is_empty() {
        return "🎯";
    }
    let lower = domain_name.to_ascii_lowercase();
    if lower.contains("billing") || lower.contains("payment") || lower.contains("finance") {
        "💳"
    } else if lower.contains("advert") || lower.contains("marketing") || lower.contains("partner") {
        "📢"
    } else if lower.contains("campaign") || lower.contains("offer") {
        "🎯"
    } else if lower.contains("traffic") || lower.contains("routing") || lower.contains("gateway") {
        "🌐"
    } else if lower.contains("domain") || lower.contains("dns") {
        "🏷️"
    } else if lower.contains("config") || lower.contains("setting") {
        "⚙️"
    } else if lower.contains("analytic")
        || lower.contains("stat")
        || lower.contains("metric")
        || lower.contains("report")
        || lower.contains("log")
    {
        "📊"
    } else if lower.contains("operation")
        || lower.contains("workflow")
        || lower.contains("schedule")
        || lower.contains("process")
    {
        "🔄"
    } else if lower.contains("ident")
        || lower.contains("auth")
        || lower.contains("user")
        || lower.contains("security")
    {
        "🔒"
    } else if lower.contains("ui")
        || lower.contains("interface")
        || lower.contains("presentation")
        || lower.contains("frontend")
    {
        "🖥️"
    } else if lower.contains("shared")
        || lower.contains("kernel")
        || lower.contains("common")
        || lower.contains("library")
    {
        "📚"
    } else if lower.contains("tool") || lower.contains("cli") || lower.contains("dev") {
        "🛠️"
    } else if lower.contains("test") || lower.contains("fixture") {
        "🧪"
    } else {
        GENERIC_ICONS[(fnv1a_u32(domain_name) as usize) % GENERIC_ICONS.len()]
    }
}

fn is_test_or_docs_project_bc(name: &str, rel_path: &str) -> bool {
    let n = name.trim().to_ascii_lowercase();
    let p = rel_path.replace('\\', "/").trim().to_ascii_lowercase();
    let tail = p.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    for s in [
        "-docs",
        "_docs",
        "docs",
        "test",
        "tests",
        "tracetesting",
        "loadgenerator",
        "benchmark",
        "benchmarks",
        "homebrew",
        "scripts",
        "site",
        ".agents",
    ] {
        if n == s || n.ends_with(s) || tail == s || tail.ends_with(s) {
            return true;
        }
    }
    n.contains("tracetesting")
        || n.contains("loadgenerator")
        || n.contains("benchmark")
        || p.contains("/test/")
        || p.contains("/tests/")
        || p.contains("/docs/")
        || p.contains("/benchmarks/")
        || p.contains("/scripts/")
        || p.contains("/site/")
        || p.contains("/.agents/")
}

fn is_domain_type_signal(lower_path: &str, lower_name: &str) -> bool {
    if lower_path.contains("test")
        || lower_path.contains("mock")
        || lower_path.contains("fake")
        || lower_path.contains("benchmark")
        || lower_name.ends_with("tests")
        || lower_name.ends_with("test")
        || lower_name.ends_with("fixture")
        || lower_name.ends_with("mock")
    {
        return false;
    }
    lower_path.contains("domain")
        || lower_path.contains("entities")
        || lower_path.contains("models")
        || lower_path.contains("aggregates")
        || lower_path.contains("services")
        || lower_path.contains("contracts")
        || lower_path.contains("core")
        || lower_name.ends_with("entity")
        || lower_name.ends_with("model")
        || lower_name.ends_with("aggregate")
        || lower_name.ends_with("repository")
        || lower_name.ends_with("service")
        || lower_name.ends_with("handler")
        || lower_name.ends_with("calculator")
        || lower_name.ends_with("rule")
        || lower_name.ends_with("policy")
        || lower_name.ends_with("manager")
        || lower_name.ends_with("engine")
        || lower_name.ends_with("dto")
        || lower_name.ends_with("record")
        || lower_name.ends_with("config")
}

/// `GET /api/ontology/bounded-contexts` and WS `GET_BOUNDED_CONTEXTS_REQUEST`,
/// porting C# `LoadProjectSignaturesAsync` + `BuildAstBoundedContextMapAsync`.
pub fn build_bounded_contexts_dto(ctx: &ServerContext) -> Result<Value, String> {
    use std::collections::HashSet;
    let store = ctx.open_store()?;
    let domains_cfg = crate::mutations::load_domains_config(&ctx.workspace_root);
    let overrides = domains_cfg.get("overrides").and_then(Value::as_object);
    let empty = BTreeMap::new();

    // 1. Load projects & workloads ordered by Project first, then `length(path) DESC`.
    let wk_bc_sql = node_kinds_in_sql(&[
        NodeKind::Project,
        NodeKind::Service,
        NodeKind::App,
        NodeKind::Worker,
        NodeKind::CliTool,
    ]);
    let proj_rows = store
        .execute_sql(
            &format!(
                "SELECT id, coalesce(name, ''), coalesce(path, file_path, ''), \
                 coalesce(json_extract(properties, '$.role'), json_extract(properties, '$.primary_role'), ''), \
                 coalesce(json_extract(properties, '$.is_library'), 'false'), kind \
                 FROM nodes WHERE kind IN ({wk_bc_sql}) \
                 ORDER BY CASE WHEN kind = {} THEN 0 ELSE 1 END, length(coalesce(path, file_path, '')) DESC;",
                NodeKind::Project.id()
            ),
            &empty,
        )
        .map(|r| r.rows)
        .unwrap_or_default();

    struct ProjSig {
        name: String,
        name_low: String,
        dir_low: String,
        role: String,
        is_lib: bool,
    }
    let mut projects: Vec<ProjSig> = Vec::with_capacity(proj_rows.len());
    let mut seen_proj_names: HashSet<String> = HashSet::new();
    for r in proj_rows {
        let name = r.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
        if name.trim().is_empty() || name.to_ascii_lowercase().starts_with("environment.") {
            continue;
        }
        let mut path = r.get(2).and_then(Value::as_str).unwrap_or("").to_owned();
        let role = r.get(3).and_then(Value::as_str).unwrap_or("").to_owned();
        let is_lib =
            json_val_is_true(r.get(4)) || matches!(role.as_str(), "SharedLibrary" | "Library");
        let name_low = name.to_ascii_lowercase();
        if !seen_proj_names.insert(name_low.clone()) {
            continue;
        }
        if path.trim().is_empty() {
            path.clone_from(&name);
        }
        let dir_low = service_dir_prefix(&path).to_ascii_lowercase();
        projects.push(ProjSig {
            name,
            name_low,
            dir_low,
            role,
            is_lib,
        });
    }
    projects.sort_by(|a, b| b.dir_low.len().cmp(&a.dir_low.len()).then_with(|| a.name_low.cmp(&b.name_low)));

    // 2. Load Endpoints, Topics, and domain-signal Types grouped by longest matching project path.
    let arch_kinds = node_kinds_in_sql(&[NodeKind::Endpoint, NodeKind::Topic, NodeKind::Type]);
    let arch_rows = store
        .execute_sql(
            &format!(
                "SELECT kind, coalesce(name, ''), coalesce(path, file_path, ''), \
                 coalesce(json_extract(properties, '$.method'), '') \
                 FROM nodes WHERE kind IN ({arch_kinds});"
            ),
            &empty,
        )
        .map(|r| r.rows)
        .unwrap_or_default();

    let mut endpoints_by_proj: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut topics_by_proj: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut types_by_proj: HashMap<String, Vec<String>> = HashMap::new();
    let mut types_seen_by_proj: HashMap<String, HashSet<String>> = HashMap::new();

    for r in arch_rows {
        let kind_id = r.first().and_then(Value::as_i64).unwrap_or(0) as i32;
        let name = r.get(1).and_then(Value::as_str).unwrap_or("");
        let raw_p = r.get(2).and_then(Value::as_str).unwrap_or("");
        let method = r.get(3).and_then(Value::as_str).unwrap_or("");
        let path = raw_p.replace('\\', "/");
        let path = path.trim_matches('/');
        if name.is_empty() || path.is_empty() {
            continue;
        }
        let path_low = path.to_ascii_lowercase();
        let Some(matched_proj) = projects
            .iter()
            .find(|p| path_matches_dir_prefix(&path_low, &p.dir_low))
            .map(|p| p.name.as_str())
        else {
            continue;
        };

        if kind_id == NodeKind::Endpoint.id() {
            let ep_name = if !method.is_empty() {
                format!("{method} {name}").trim().to_owned()
            } else {
                name.to_owned()
            };
            endpoints_by_proj
                .entry(matched_proj.to_owned())
                .or_default()
                .entry(ep_name.to_ascii_lowercase())
                .or_insert(ep_name);
        } else if kind_id == NodeKind::Topic.id() {
            topics_by_proj
                .entry(matched_proj.to_owned())
                .or_default()
                .entry(name.to_ascii_lowercase())
                .or_insert_with(|| name.to_owned());
        } else if kind_id == NodeKind::Type.id() {
            let lower_name = name.to_ascii_lowercase();
            if is_domain_type_signal(&path_low, &lower_name)
                && types_seen_by_proj
                    .entry(matched_proj.to_owned())
                    .or_default()
                    .insert(lower_name)
            {
                types_by_proj
                    .entry(matched_proj.to_owned())
                    .or_default()
                    .push(name.to_owned());
            }
        }
    }

    // Pull up to 8 domain types from referenced shared libraries (`SqliteGraphClient.Intents.cs:346-354`).
    let dep_rows = store
        .execute_sql(
            &format!(
                "SELECT coalesce(fp.name, ''), coalesce(tp.name, ''), \
                 coalesce(json_extract(tp.properties, '$.role'), json_extract(tp.properties, '$.primary_role'), '') \
                 FROM edges e \
                 JOIN nodes fp ON fp.nid = e.from_id AND fp.kind IN ({}) \
                 JOIN nodes tp ON tp.nid = e.to_id AND tp.kind IN ({}) \
                 WHERE e.kind = {};",
                node_kinds_in_sql(&[
                    NodeKind::Project,
                    NodeKind::Service,
                    NodeKind::App,
                    NodeKind::Worker
                ]),
                node_kinds_in_sql(&[
                    NodeKind::Project,
                    NodeKind::Service,
                    NodeKind::App,
                    NodeKind::Worker,
                    NodeKind::Library
                ]),
                RelationshipKind::DependsOn.id()
            ),
            &empty,
        )
        .map(|r| r.rows)
        .unwrap_or_default();
    let mut libs_by_proj: HashMap<String, HashSet<String>> = HashMap::new();
    for r in dep_rows {
        let fp = r.first().and_then(Value::as_str).unwrap_or("");
        let tp = r.get(1).and_then(Value::as_str).unwrap_or("");
        let tr = r.get(2).and_then(Value::as_str).unwrap_or("");
        let to_is_lib = matches!(tr, "Library" | "SharedLibrary")
            || projects.iter().any(|p| p.name == tp && p.is_lib);
        if !fp.is_empty() && !tp.is_empty() && to_is_lib {
            libs_by_proj
                .entry(fp.to_owned())
                .or_default()
                .insert(tp.to_owned());
        }
    }

    // 3. Group projects into canonical Bounded Contexts (`BuildAstBoundedContextMapAsync`).
    struct BcGroup {
        key: String,
        pascal: String,
        display_name: String,
        dom_id: String,
        dom_display: String,
        summary: String,
        bg_col: &'static str,
        border_col: &'static str,
        projects: Vec<String>,
        entities: HashMap<String, String>,
        capabilities: HashMap<String, String>,
        events: HashMap<String, String>,
        layers: BTreeMap<String, usize>,
        patterns: BTreeMap<String, usize>,
        operations: BTreeMap<String, usize>,
        files: Vec<String>,
        intent_file_count: usize,
        pure_domain_count: usize,
    }

    let mut group_order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, BcGroup> = HashMap::new();
    let mut proj_to_ctx_key: HashMap<String, String> = HashMap::new();

    for p in &projects {
        if matches!(p.role.as_str(), "Test" | "TestSuite")
            || is_test_or_docs_project_bc(&p.name, &p.dir_low)
        {
            continue;
        }
        let configured_dom = overrides
            .and_then(|ov| ov.get(&p.name))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty());

        if p.is_lib && configured_dom.is_none() {
            continue;
        }

        let (key, pascal, display_name, dom_id, dom_display, summary, bg_col, border_col) =
            if let Some(cfg) = configured_dom {
                let cp = to_pascal_case_bc(cfg);
                let ck = cp.to_ascii_lowercase();
                let dname = humanize_title(&cp);
                (
                    ck.clone(),
                    cp,
                    dname.clone(),
                    format!("domain:{ck}"),
                    dname.clone(),
                    format!("Configured bounded context for {dname}."),
                    "#2563eb",
                    "#1d4ed8",
                )
            } else {
                let mut cleaned = p.name.trim().to_owned();
                for pfx in [
                    "internalservice",
                    "internal-service-",
                    "internal-service",
                    "internal-",
                    "service",
                    "worker",
                    "integration-service-",
                    "integration-service",
                    "integration-",
                ] {
                    if cleaned.len() > pfx.len() + 2
                        && cleaned[..pfx.len()].eq_ignore_ascii_case(pfx)
                    {
                        cleaned = cleaned[pfx.len()..]
                            .trim_start_matches(['_', '-', '.'])
                            .to_owned();
                    }
                }
                let lower_norm = cleaned.to_ascii_lowercase().replace(['-', '_'], "");
                if lower_norm.contains("front")
                    || lower_norm.contains("ui")
                    || lower_norm.starts_with("fe")
                {
                    cleaned = "Frontend".to_owned();
                }
                let pascal = to_pascal_case_bc(&cleaned);
                let key = pascal.to_ascii_lowercase();
                let raw_name = p.name.trim().to_owned();
                let dom_pascal = to_pascal_case_bc(&raw_name);
                let dom_key = dom_pascal.to_ascii_lowercase();
                let dom_display = if dom_pascal.eq_ignore_ascii_case(&pascal) {
                    raw_name.clone()
                } else {
                    humanize_title(&dom_pascal)
                };
                let dom_id = format!("domain:{dom_key}");
                let (bg, border) = resolve_bc_colors(&dom_id);
                let summary = format!("Bounded context for {raw_name} (Domain: {dom_display}).");
                (
                    key,
                    pascal,
                    raw_name,
                    dom_id,
                    dom_display,
                    summary,
                    bg,
                    border,
                )
            };

        let mut proj_types: HashMap<String, String> = HashMap::new();
        if let Some(own_types) = types_by_proj.get(&p.name) {
            for t in own_types {
                proj_types
                    .entry(t.to_ascii_lowercase())
                    .or_insert_with(|| t.clone());
            }
        }
        if let Some(ref_libs) = libs_by_proj.get(&p.name) {
            let sorted_libs = dotnet_sort_strings(ref_libs.iter().cloned());
            for lib in sorted_libs {
                if let Some(lt_vec) = types_by_proj.get(&lib) {
                    for lt in lt_vec.iter().take(8) {
                        proj_types
                            .entry(lt.to_ascii_lowercase())
                            .or_insert_with(|| lt.clone());
                    }
                }
            }
        }
        let top_20_types: Vec<String> = dotnet_sort_strings(proj_types.into_values())
            .into_iter()
            .take(20)
            .collect();
        let top_15_eps: Vec<String> = endpoints_by_proj
            .get(&p.name)
            .map(|m| {
                dotnet_sort_strings(m.values().cloned())
                    .into_iter()
                    .take(15)
                    .collect()
            })
            .unwrap_or_default();
        let top_10_topics: Vec<String> = topics_by_proj
            .get(&p.name)
            .map(|m| {
                dotnet_sort_strings(m.values().cloned())
                    .into_iter()
                    .take(10)
                    .collect()
            })
            .unwrap_or_default();

        if !groups.contains_key(&key) {
            group_order.push(key.clone());
            groups.insert(
                key.clone(),
                BcGroup {
                    key: key.clone(),
                    pascal,
                    display_name,
                    dom_id,
                    dom_display,
                    summary,
                    bg_col,
                    border_col,
                    projects: Vec::new(),
                    entities: HashMap::new(),
                    capabilities: HashMap::new(),
                    events: HashMap::new(),
                    layers: BTreeMap::new(),
                    patterns: BTreeMap::new(),
                    operations: BTreeMap::new(),
                    files: Vec::new(),
                    intent_file_count: 0,
                    pure_domain_count: 0,
                },
            );
        }
        proj_to_ctx_key.insert(p.name.to_ascii_lowercase(), key.clone());
        if let Some(g) = groups.get_mut(&key) {
            if !g.projects.iter().any(|x| x.eq_ignore_ascii_case(&p.name)) {
                g.projects.push(p.name.clone());
            }
            for dt in top_20_types {
                g.entities.entry(dt.to_ascii_lowercase()).or_insert(dt);
            }
            for ep in top_15_eps {
                g.capabilities.entry(ep.to_ascii_lowercase()).or_insert(ep);
            }
            for top in top_10_topics {
                g.events.entry(top.to_ascii_lowercase()).or_insert(top);
            }
        }
    }

    // 3b. Merge semantic `intents` table rows when present (`BuildIntentBoundedContextMapAsync`).
    let parse_intent_list = |raw: &str| -> Vec<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        if trimmed.starts_with('[')
            && let Ok(arr) = serde_json::from_str::<Vec<String>>(trimmed)
        {
            return arr
                .into_iter()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect();
        }
        trimmed
            .split([',', ';'])
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect()
    };

    let intent_rows = store
        .execute_sql(
            "SELECT file_path, coalesce(domain, ''), coalesce(layer, ''), coalesce(pattern, ''), \
                    coalesce(operation_type, ''), coalesce(capability_tag, ''), coalesce(intent_summary, ''), \
                    coalesce(target_entities, ''), coalesce(emitted_events, ''), coalesce(is_pure_domain, 0) \
             FROM intents WHERE coalesce(error_count, 0) = 0;",
            &empty,
        )
        .map(|r| r.rows)
        .unwrap_or_default();

    let mut total_intents: usize = 0;
    let mut total_pure_domains: usize = 0;
    for r in intent_rows {
        let fp = r.first().and_then(Value::as_str).unwrap_or("").trim();
        let dom = r.get(1).and_then(Value::as_str).unwrap_or("").trim();
        let layer = r.get(2).and_then(Value::as_str).unwrap_or("").trim();
        let pattern = r.get(3).and_then(Value::as_str).unwrap_or("").trim();
        let op_type = r.get(4).and_then(Value::as_str).unwrap_or("").trim();
        let cap_tag = r.get(5).and_then(Value::as_str).unwrap_or("").trim();
        let _summary = r.get(6).and_then(Value::as_str).unwrap_or("").trim();
        let target_entities = r.get(7).and_then(Value::as_str).unwrap_or("");
        let emitted_events = r.get(8).and_then(Value::as_str).unwrap_or("");
        let is_pure = r.get(9).and_then(Value::as_i64).unwrap_or(0) != 0;

        total_intents += 1;
        if is_pure {
            total_pure_domains += 1;
        }

        let fp_low = fp.replace('\\', "/").trim_matches('/').to_ascii_lowercase();
        let matched_proj_key = projects
            .iter()
            .find(|p| path_matches_dir_prefix(&fp_low, &p.dir_low))
            .and_then(|p| proj_to_ctx_key.get(&p.name_low).cloned());

        let ctx_key = if let Some(pk) = matched_proj_key {
            pk
        } else if !dom.is_empty() {
            to_pascal_case_bc(dom).to_ascii_lowercase()
        } else {
            continue;
        };

        if !groups.contains_key(&ctx_key) {
            let raw_dom = if dom.is_empty() { ctx_key.as_str() } else { dom };
            let pascal = to_pascal_case_bc(raw_dom);
            let display_name = humanize_title(&pascal);
            let dom_id = format!("domain:{}", pascal.to_ascii_lowercase());
            let (bg_col, border_col) = resolve_bc_colors(&dom_id);
            group_order.push(ctx_key.clone());
            groups.insert(
                ctx_key.clone(),
                BcGroup {
                    key: ctx_key.clone(),
                    pascal,
                    display_name: display_name.clone(),
                    dom_id,
                    dom_display: display_name.clone(),
                    summary: format!("Bounded context for {display_name} (derived from semantic intents)."),
                    bg_col,
                    border_col,
                    projects: Vec::new(),
                    entities: HashMap::new(),
                    capabilities: HashMap::new(),
                    events: HashMap::new(),
                    layers: BTreeMap::new(),
                    patterns: BTreeMap::new(),
                    operations: BTreeMap::new(),
                    files: Vec::new(),
                    intent_file_count: 0,
                    pure_domain_count: 0,
                },
            );
        }

        if let Some(g) = groups.get_mut(&ctx_key) {
            g.intent_file_count += 1;
            if is_pure {
                g.pure_domain_count += 1;
            }
            if !fp.is_empty() {
                g.files.push(fp.to_owned());
            }
            if !layer.is_empty() {
                *g.layers.entry(layer.to_owned()).or_insert(0) += 1;
            }
            if !pattern.is_empty() {
                *g.patterns.entry(pattern.to_owned()).or_insert(0) += 1;
            }
            if !op_type.is_empty() {
                *g.operations.entry(op_type.to_owned()).or_insert(0) += 1;
            }
            if !cap_tag.is_empty() {
                g.capabilities
                    .entry(cap_tag.to_ascii_lowercase())
                    .or_insert_with(|| cap_tag.to_owned());
            }
            for ent in parse_intent_list(target_entities) {
                g.entities.entry(ent.to_ascii_lowercase()).or_insert(ent);
            }
            for ev in parse_intent_list(emitted_events) {
                g.events.entry(ev.to_ascii_lowercase()).or_insert(ev);
            }
        }
    }

    // 3c. Compute cross-context interactions from ServiceCall / DependsOn / Pub-Sub Topic edges.
    let mut interactions_acc: BTreeMap<(String, String, String, String), usize> = BTreeMap::new();
    let proj_dir_to_ctx: Vec<(&str, String)> = projects
        .iter()
        .filter(|p| !p.dir_low.is_empty())
        .filter_map(|p| {
            proj_to_ctx_key
                .get(&p.name_low)
                .map(|ck| (p.dir_low.as_str(), format!("context:{ck}")))
        })
        .collect();
    let mut path_ctx_cache: HashMap<String, Option<String>> = HashMap::new();
    let mut resolve_node_ctx = |name: &str, path: &str| -> Option<String> {
        let nl = name.trim().to_ascii_lowercase();
        if let Some(ck) = proj_to_ctx_key.get(&nl) {
            return Some(format!("context:{ck}"));
        }
        if path.is_empty() {
            return None;
        }
        if let Some(cached) = path_ctx_cache.get(path) {
            return cached.clone();
        }
        let pl = path.replace('\\', "/").trim_matches('/').to_ascii_lowercase();
        let resolved = if pl.is_empty() {
            None
        } else {
            proj_dir_to_ctx
                .iter()
                .find(|(dir_low, _)| path_matches_dir_prefix(&pl, dir_low))
                .map(|(_, ctx_id)| ctx_id.clone())
        };
        path_ctx_cache.insert(path.to_owned(), resolved.clone());
        resolved
    };

    let cross_rel_sql = rel_kinds_in_sql(&[
        RelationshipKind::ServiceCall,
        RelationshipKind::DependsOn,
        RelationshipKind::Calls,
    ]);
    let edge_rows = store
        .execute_sql(
            &format!(
                "SELECT e.kind, coalesce(fn.name, ''), coalesce(fn.path, fn.file_path, ''), \
                        coalesce(tn.name, ''), coalesce(tn.path, tn.file_path, '') \
                 FROM edges e \
                 JOIN nodes fn ON fn.nid = e.from_id \
                 JOIN nodes tn ON tn.nid = e.to_id \
                 WHERE e.kind IN ({cross_rel_sql});"
            ),
            &empty,
        )
        .map(|r| r.rows)
        .unwrap_or_default();
    for r in edge_rows {
        let fn_name = r.get(1).and_then(Value::as_str).unwrap_or("");
        let fn_path = r.get(2).and_then(Value::as_str).unwrap_or("");
        let tn_name = r.get(3).and_then(Value::as_str).unwrap_or("");
        let tn_path = r.get(4).and_then(Value::as_str).unwrap_or("");
        if let (Some(c1), Some(c2)) = (
            resolve_node_ctx(fn_name, fn_path),
            resolve_node_ctx(tn_name, tn_path),
        ) && c1 != c2
        {
            *interactions_acc
                .entry((c1, c2, "ServiceCall".to_owned(), "calls".to_owned()))
                .or_insert(0) += 1;
        }
    }

    let topic_rel_sql = rel_kinds_in_sql(&[
        RelationshipKind::PublishesTo,
        RelationshipKind::PublishedBy,
        RelationshipKind::SubscribesTo,
        RelationshipKind::SubscribedBy,
    ]);
    let topic_edge_rows = store
        .execute_sql(
            &format!(
                "SELECT e.kind, fn.nid, coalesce(fn.name, ''), coalesce(fn.path, fn.file_path, ''), \
                        tn.nid, coalesce(tn.name, ''), coalesce(tn.path, tn.file_path, '') \
                 FROM edges e \
                 JOIN nodes fn ON fn.nid = e.from_id \
                 JOIN nodes tn ON tn.nid = e.to_id \
                 WHERE e.kind IN ({topic_rel_sql});"
            ),
            &empty,
        )
        .map(|r| r.rows)
        .unwrap_or_default();
    let mut topic_pubs: HashMap<i64, (String, Vec<String>)> = HashMap::new();
    let mut topic_subs: HashMap<i64, Vec<String>> = HashMap::new();
    for r in topic_edge_rows {
        let ek = r.first().and_then(Value::as_i64).unwrap_or(0) as i32;
        let fn_nid = r.get(1).and_then(Value::as_i64).unwrap_or(0);
        let fn_name = r.get(2).and_then(Value::as_str).unwrap_or("");
        let fn_path = r.get(3).and_then(Value::as_str).unwrap_or("");
        let tn_nid = r.get(4).and_then(Value::as_i64).unwrap_or(0);
        let tn_name = r.get(5).and_then(Value::as_str).unwrap_or("");
        let tn_path = r.get(6).and_then(Value::as_str).unwrap_or("");
        if ek == RelationshipKind::PublishesTo.id() {
            if let Some(ctx_id) = resolve_node_ctx(fn_name, fn_path) {
                let entry = topic_pubs
                    .entry(tn_nid)
                    .or_insert_with(|| (tn_name.to_owned(), Vec::new()));
                entry.1.push(ctx_id);
            }
        } else if ek == RelationshipKind::PublishedBy.id() {
            if let Some(ctx_id) = resolve_node_ctx(tn_name, tn_path) {
                let entry = topic_pubs
                    .entry(fn_nid)
                    .or_insert_with(|| (fn_name.to_owned(), Vec::new()));
                entry.1.push(ctx_id);
            }
        } else if ek == RelationshipKind::SubscribesTo.id() {
            if let Some(ctx_id) = resolve_node_ctx(fn_name, fn_path) {
                topic_subs.entry(tn_nid).or_default().push(ctx_id);
            }
        } else if ek == RelationshipKind::SubscribedBy.id()
            && let Some(ctx_id) = resolve_node_ctx(tn_name, tn_path)
        {
            topic_subs.entry(fn_nid).or_default().push(ctx_id);
        }
    }
    for (t_nid, (t_name, pubs)) in topic_pubs {
        if let Some(subs) = topic_subs.get(&t_nid) {
            for p_ctx in &pubs {
                for s_ctx in subs {
                    if p_ctx != s_ctx {
                        *interactions_acc
                            .entry((
                                p_ctx.clone(),
                                s_ctx.clone(),
                                "Event".to_owned(),
                                t_name.clone(),
                            ))
                            .or_insert(0) += 1;
                    }
                }
            }
        }
    }
    let interactions: Vec<Value> = interactions_acc
        .into_iter()
        .map(|((from_ctx, to_ctx, kind, label), weight)| {
            json!({
                "fromContextId": from_ctx,
                "toContextId": to_ctx,
                "source": from_ctx,
                "target": to_ctx,
                "interactionType": kind,
                "label": label,
                "weight": weight
            })
        })
        .collect();

    // Sort groups descending by `projects.len()`, preserving insertion order on ties (matching LINQ `OrderByDescending`).
    group_order.sort_by(|a, b| {
        let la = groups.get(a).map_or(0, |g| g.projects.len());
        let lb = groups.get(b).map_or(0, |g| g.projects.len());
        lb.cmp(&la)
    });

    let mut contexts: Vec<Value> = Vec::with_capacity(group_order.len());
    let mut domain_order: Vec<String> = Vec::new();
    struct DomAcc {
        id: String,
        name: String,
        display_name: String,
        icon: &'static str,
        description: String,
        bc_ids: Vec<String>,
        total_files: usize,
        total_entities: usize,
    }
    let mut domain_map: HashMap<String, DomAcc> = HashMap::new();

    for key in &group_order {
        let Some(g) = groups.remove(key) else {
            continue;
        };
        let proj_count = g.projects.len().max(1);
        let file_count = if g.intent_file_count > 0 {
            g.intent_file_count
        } else {
            g.projects.len() * 5
        };
        let purity_pct = (g.pure_domain_count * 100)
            .checked_div(g.intent_file_count)
            .unwrap_or(0);
        let size = (60 + (((proj_count * 10) as f64).sqrt() as usize) * 7).clamp(70, 140);
        let entities = dotnet_sort_strings(g.entities.into_values());
        let capabilities = dotnet_sort_strings(g.capabilities.into_values());
        let emitted_events = dotnet_sort_strings(g.events.into_values());
        let projects_sorted = dotnet_sort_strings(g.projects);
        let ctx_id = format!("context:{}", g.key);

        let dom_key_low = g.dom_id.to_ascii_lowercase();
        if !domain_map.contains_key(&dom_key_low) {
            domain_order.push(dom_key_low.clone());
            domain_map.insert(
                dom_key_low.clone(),
                DomAcc {
                    id: g.dom_id.clone(),
                    name: g.dom_display.replace(' ', ""),
                    display_name: g.dom_display.clone(),
                    icon: resolve_domain_icon_bc(&g.dom_display),
                    description: format!(
                        "Domain encompassing {} capabilities and bounded contexts.",
                        g.dom_display
                    ),
                    bc_ids: Vec::new(),
                    total_files: 0,
                    total_entities: 0,
                },
            );
        }
        if let Some(d) = domain_map.get_mut(&dom_key_low) {
            d.bc_ids.push(ctx_id.clone());
            d.total_files += file_count;
            d.total_entities += entities.len();
        }

        contexts.push(json!({
            "id": ctx_id,
            "name": g.pascal,
            "displayName": g.display_name,
            "domainId": g.dom_id,
            "domainName": g.dom_display,
            "domainType": "Core",
            "summary": g.summary,
            "fileCount": file_count,
            "pureDomainCount": g.pure_domain_count,
            "purityPercentage": purity_pct,
            "layers": g.layers,
            "patterns": g.patterns,
            "operations": g.operations,
            "targetEntities": entities,
            "capabilities": capabilities,
            "emittedEvents": emitted_events,
            "handledEvents": [],
            "projects": projects_sorted,
            "files": g.files,
            "bgColor": g.bg_col,
            "borderColor": g.border_col,
            "size": size
        }));
    }

    domain_order.sort_by(|a, b| {
        let fa = domain_map.get(a).map_or(0, |d| d.total_files);
        let fb = domain_map.get(b).map_or(0, |d| d.total_files);
        fb.cmp(&fa)
    });
    let domains: Vec<Value> = domain_order
        .into_iter()
        .filter_map(|k| domain_map.remove(&k))
        .map(|d| {
            json!({
                "id": d.id,
                "name": d.name,
                "displayName": d.display_name,
                "domainType": "Core",
                "description": d.description,
                "icon": d.icon,
                "boundedContextIds": d.bc_ids,
                "totalFiles": d.total_files,
                "totalEntities": d.total_entities
            })
        })
        .collect();

    Ok(json!({
        "hasIntents": total_intents > 0,
        "domains": domains,
        "contexts": contexts,
        "interactions": interactions,
        "totalIntents": total_intents,
        "totalPureDomains": total_pure_domains
    }))
}

/// Serializes `build_bounded_contexts_dto` output to a Mermaid flowchart (`flowchart TB`).
pub fn serialize_bounded_context_map_mermaid(dto: &Value) -> String {
    use std::fmt::Write as _;
    let sanitize = |s: &str| -> String {
        let mut out: String = s
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
            .collect();
        if out.is_empty() {
            out.push('n');
        }
        out
    };
    let mut out = String::from("flowchart TB\n");
    let contexts = dto
        .get("contexts")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let domains = dto
        .get("domains")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let mut ctx_by_id: HashMap<&str, &Value> = HashMap::new();
    for c in contexts {
        if let Some(id) = c.get("id").and_then(Value::as_str) {
            ctx_by_id.insert(id, c);
        }
    }
    let mut emitted_ctx: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for d in domains {
        let d_id = d.get("id").and_then(Value::as_str).unwrap_or("domain");
        let d_name = d
            .get("displayName")
            .or_else(|| d.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("Domain");
        let _ = writeln!(out, "  subgraph {}[\"{}\"]", sanitize(d_id), d_name.replace('"', "'"));
        if let Some(bc_ids) = d.get("boundedContextIds").and_then(Value::as_array) {
            for cid in bc_ids.iter().filter_map(Value::as_str) {
                if let Some(c) = ctx_by_id.get(cid) {
                    let c_name = c
                        .get("displayName")
                        .or_else(|| c.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or(cid);
                    let _ = writeln!(out, "    {}[\"{}\"]", sanitize(cid), c_name.replace('"', "'"));
                    emitted_ctx.insert(cid);
                }
            }
        }
        out.push_str("  end\n");
    }
    for c in contexts {
        if let Some(cid) = c.get("id").and_then(Value::as_str)
            && !emitted_ctx.contains(cid)
        {
            let c_name = c
                .get("displayName")
                .or_else(|| c.get("name"))
                .and_then(Value::as_str)
                .unwrap_or(cid);
            let _ = writeln!(out, "  {}[\"{}\"]", sanitize(cid), c_name.replace('"', "'"));
        }
    }
    if let Some(interactions) = dto.get("interactions").and_then(Value::as_array) {
        for inter in interactions {
            let from = inter.get("fromContextId").and_then(Value::as_str).unwrap_or("");
            let to = inter.get("toContextId").and_then(Value::as_str).unwrap_or("");
            let label = inter
                .get("label")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("interacts");
            if !from.is_empty() && !to.is_empty() {
                let _ = writeln!(
                    out,
                    "  {} -->|{}| {}",
                    sanitize(from),
                    label.replace('|', "/"),
                    sanitize(to)
                );
            }
        }
    }
    out
}

/// `GET /api/ontology/services`: returns `Vec<ServiceSummaryDto>`.
pub fn build_ontology_services_list(ctx: &ServerContext) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let empty = BTreeMap::new();
    let wk_sql = node_kinds_in_sql(&[
        NodeKind::Service,
        NodeKind::App,
        NodeKind::Worker,
        NodeKind::CliTool,
        NodeKind::Project,
    ]);
    let rows = store
        .execute_sql(
            &format!(
                "SELECT nid, id, kind, coalesce(name, id), coalesce(path, file_path, ''), json(properties) \
                 FROM nodes WHERE kind IN ({wk_sql}) \
                 ORDER BY CASE WHEN kind = {} THEN 1 ELSE 0 END, lower(coalesce(name, id));",
                NodeKind::Project.id()
            ),
            &empty,
        )
        .map_err(|e| e.to_string())?
        .rows;

    struct SvcEntry {
        nid: i64,
        sid: String,
        name_low: String,
        kind_str: &'static str,
        language: String,
        framework: String,
        dir_low: String,
    }
    let mut seen_names: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut services: Vec<SvcEntry> = Vec::with_capacity(rows.len());
    for row in rows {
        let nid = row.first().and_then(Value::as_i64).unwrap_or(0);
        let sid = row.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
        let kind_id = row.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
        let raw_kind_str = decode_node_kind(kind_id).unwrap_or("Service");
        let name = row.get(3).and_then(Value::as_str).unwrap_or("").to_owned();
        let path = row.get(4).and_then(Value::as_str).unwrap_or("");
        let props = Value::Object(crate::evidence::parse_props_obj(row.get(5)));

        let name_low = name.to_ascii_lowercase();
        if name_low.is_empty() || name_low.starts_with("environment.") {
            continue;
        }
        let role_str = props
            .get("role")
            .or_else(|| props.get("primary_role"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let is_lib = json_val_is_true(props.get("is_library"))
            || matches!(role_str, "Library" | "SharedLibrary")
            || matches!(kind_id, k if k == NodeKind::Library.id() || k == NodeKind::SharedLibrary.id());
        let is_test = matches!(role_str, "Test" | "TestSuite")
            || matches!(kind_id, k if k == NodeKind::Test.id() || k == NodeKind::TestSuite.id());
        if is_lib || is_test {
            continue;
        }
        if kind_id == NodeKind::Project.id() && is_test_or_docs_project_bc(&name, path) {
            continue;
        }
        if !seen_names.insert(name_low.clone()) {
            continue;
        }
        let kind_str = if kind_id == NodeKind::Project.id() {
            match role_str {
                "App" | "FrontendApp" => "App",
                "Worker" | "DatabaseMigration" => "Worker",
                "CliTool" | "Cli" => "CliTool",
                _ => "Service",
            }
        } else {
            raw_kind_str
        };

        let language = props
            .get("language")
            .or_else(|| props.get("project_type"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let framework = props
            .get("framework")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let dir_low = service_dir_prefix(path).to_ascii_lowercase();

        services.push(SvcEntry {
            nid,
            sid,
            name_low,
            kind_str,
            language,
            framework,
            dir_low,
        });
    }

    // Batch-compute neighbor counts for all services in O(V_arch + E_arch) (avoiding N+1 SQL scans).
    let svc_count = services.len();
    let mut ep_sets: Vec<HashSet<i64>> = vec![HashSet::new(); svc_count];
    let mut db_sets: Vec<HashSet<i64>> = vec![HashSet::new(); svc_count];
    let mut top_sets: Vec<HashSet<i64>> = vec![HashSet::new(); svc_count];
    let mut ext_sets: Vec<HashSet<i64>> = vec![HashSet::new(); svc_count];
    let mut peer_sets: Vec<HashSet<String>> = vec![HashSet::new(); svc_count];

    let mut svc_nid_to_idx: HashMap<i64, usize> = HashMap::with_capacity(svc_count);
    let mut svc_prefixes: Vec<(String, usize)> = Vec::new();
    for (idx, s) in services.iter().enumerate() {
        svc_nid_to_idx.insert(s.nid, idx);
        if !s.dir_low.is_empty() {
            svc_prefixes.push((s.dir_low.clone(), idx));
        }
    }

    let match_services_by_path = |raw_path: &str, out_idxs: &mut Vec<usize>| {
        out_idxs.clear();
        if raw_path.is_empty() {
            return;
        }
        let fp_low = raw_path.replace('\\', "/").trim_matches('/').to_ascii_lowercase();
        for (pref, idx) in &svc_prefixes {
            if fp_low.starts_with(pref.as_str()) && fp_low.as_bytes().get(pref.len()) == Some(&b'/')
            {
                out_idxs.push(*idx);
            }
        }
    };

    if svc_count > 0 {
        let target_kinds_sql = node_kinds_in_sql(&[
            NodeKind::Endpoint,
            NodeKind::Database,
            NodeKind::Topic,
            NodeKind::ExternalService,
            NodeKind::CloudService,
        ]);
        let target_rows = store
            .execute_sql(
                &format!(
                    "SELECT nid, kind, coalesce(name, ''), coalesce(file_path, path, ''), \
                            json_extract(properties, '$.is_internal'), \
                            json_extract(properties, '$.broker_type') \
                     FROM nodes \
                     WHERE kind IN ({target_kinds_sql}) OR lower(coalesce(name, '')) LIKE 'environment.%';"
                ),
                &empty,
            )
            .map(|r| r.rows)
            .unwrap_or_default();

        // Bucket codes: 1=Endpoint, 2=Database, 3=Topic, 4=External
        let mut target_bucket: HashMap<i64, u8> = HashMap::with_capacity(target_rows.len());
        let mut target_nids: Vec<i64> = Vec::with_capacity(target_rows.len());
        let mut matched_idxs: Vec<usize> = Vec::new();

        for r in &target_rows {
            let tnid = r.first().and_then(Value::as_i64).unwrap_or(0);
            let kid = r.get(1).and_then(Value::as_i64).unwrap_or(0) as i32;
            let name = r.get(2).and_then(Value::as_str).unwrap_or("");
            let fp = r.get(3).and_then(Value::as_str).unwrap_or("");
            let is_env = name.to_ascii_lowercase().starts_with("environment.");
            let bucket = if is_env
                || kid == NodeKind::ExternalService.id()
                || kid == NodeKind::CloudService.id()
            {
                4u8
            } else if kid == NodeKind::Endpoint.id() {
                1u8
            } else if kid == NodeKind::Database.id() {
                2u8
            } else if kid == NodeKind::Topic.id() {
                let is_internal = json_val_is_true(r.get(4))
                    || matches!(r.get(5).and_then(Value::as_str), Some("mediatr" | "in-memory"));
                if is_internal {
                    continue;
                }
                3u8
            } else {
                continue;
            };
            target_bucket.insert(tnid, bucket);
            target_nids.push(tnid);

            match_services_by_path(fp, &mut matched_idxs);
            for &sidx in &matched_idxs {
                match bucket {
                    1 => {
                        ep_sets[sidx].insert(tnid);
                    }
                    2 => {
                        db_sets[sidx].insert(tnid);
                    }
                    3 => {
                        top_sets[sidx].insert(tnid);
                    }
                    4 => {
                        ext_sets[sidx].insert(tnid);
                    }
                    _ => {}
                }
            }
        }

        target_nids.sort_unstable();
        for chunk in target_nids.chunks(400) {
            let in_sql = chunk
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(",");
            if let Ok(res) = store.execute_sql(
                &format!(
                    "SELECT e.from_id, e.to_id, coalesce(nf.file_path, nf.path, ''), \
                            coalesce(nt.file_path, nt.path, '') \
                     FROM edges e \
                     JOIN nodes nf ON nf.nid = e.from_id \
                     JOIN nodes nt ON nt.nid = e.to_id \
                     WHERE e.from_id IN ({in_sql}) OR e.to_id IN ({in_sql});"
                ),
                &empty,
            ) {
                for r in res.rows {
                    let fid = r.first().and_then(Value::as_i64).unwrap_or(0);
                    let tid = r.get(1).and_then(Value::as_i64).unwrap_or(0);
                    let f_fp = r.get(2).and_then(Value::as_str).unwrap_or("");
                    let t_fp = r.get(3).and_then(Value::as_str).unwrap_or("");
                    for (other_nid, other_fp, cand_target) in [(fid, f_fp, tid), (tid, t_fp, fid)] {
                        if let Some(&bucket) = target_bucket.get(&cand_target) {
                            match_services_by_path(other_fp, &mut matched_idxs);
                            if let Some(&sidx) = svc_nid_to_idx.get(&other_nid)
                                && !matched_idxs.contains(&sidx)
                            {
                                matched_idxs.push(sidx);
                            }
                            for &sidx in &matched_idxs {
                                match bucket {
                                    1 => {
                                        ep_sets[sidx].insert(cand_target);
                                    }
                                    2 => {
                                        db_sets[sidx].insert(cand_target);
                                    }
                                    3 => {
                                        top_sets[sidx].insert(cand_target);
                                    }
                                    4 => {
                                        ext_sets[sidx].insert(cand_target);
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }
        }

        // Peer workload counts (`ServiceCall` / `DependsOn` / `Calls` to another non-lib workload).
        let peer_rel_sql = rel_kinds_in_sql(&[
            RelationshipKind::ServiceCall,
            RelationshipKind::DependsOn,
            RelationshipKind::Calls,
        ]);
        let mut peer_nids: Vec<i64> = services.iter().map(|s| s.nid).collect();
        peer_nids.sort_unstable();
        for chunk in peer_nids.chunks(400) {
            let in_sql = chunk
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(",");
            if let Ok(res) = store.execute_sql(
                &format!(
                    "SELECT e.from_id, e.to_id, coalesce(src.file_path, src.path, '') \
                     FROM edges e \
                     JOIN nodes src ON src.nid = e.from_id \
                     WHERE e.kind IN ({peer_rel_sql}) AND e.to_id IN ({in_sql});"
                ),
                &empty,
            ) {
                for r in res.rows {
                    let fid = r.first().and_then(Value::as_i64).unwrap_or(0);
                    let tid = r.get(1).and_then(Value::as_i64).unwrap_or(0);
                    let src_fp = r.get(2).and_then(Value::as_str).unwrap_or("");
                    let Some(&tgt_idx) = svc_nid_to_idx.get(&tid) else {
                        continue;
                    };
                    let tgt_name = &services[tgt_idx].name_low;
                    match_services_by_path(src_fp, &mut matched_idxs);
                    if let Some(&src_idx) = svc_nid_to_idx.get(&fid)
                        && !matched_idxs.contains(&src_idx)
                    {
                        matched_idxs.push(src_idx);
                    }
                    for &sidx in &matched_idxs {
                        if services[sidx].nid != tid {
                            peer_sets[sidx].insert(tgt_name.clone());
                        }
                    }
                }
            }
        }
    }

    let mut out = Vec::with_capacity(services.len());
    for (idx, s) in services.into_iter().enumerate() {
        out.push(json!({
            "serviceName": s.name_low,
            "serviceId": s.sid,
            "kind": s.kind_str,
            "primaryRole": s.kind_str,
            "secondaryRoles": [],
            "framework": s.framework,
            "language": s.language,
            "endpointCount": ep_sets[idx].len().min(200),
            "databaseCount": db_sets[idx].len().min(200),
            "topicCount": top_sets[idx].len().min(200),
            "serviceCount": peer_sets[idx].len().min(100),
            "externalCount": ext_sets[idx].len().min(200)
        }));
    }
    out.sort_by(|a, b| {
        let sa = a.get("serviceName").and_then(Value::as_str).unwrap_or("");
        let sb = b.get("serviceName").and_then(Value::as_str).unwrap_or("");
        sa.cmp(sb)
    });
    Ok(Value::Array(out))
}

/// `GET /api/ontology/services/{serviceName}`: returns `ServiceCapabilitiesDto`.
pub fn build_service_capabilities_dto(
    ctx: &ServerContext,
    service_name: &str,
) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let mut params = BTreeMap::new();
    params.insert("q".into(), json!(service_name.to_ascii_lowercase()));
    let wk_sql = node_kinds_in_sql(&[
        NodeKind::Service,
        NodeKind::App,
        NodeKind::Worker,
        NodeKind::CliTool,
        NodeKind::Project,
        NodeKind::Library,
    ]);
    let rows = store
        .execute_sql(
            &format!(
                "SELECT nid, id, kind, coalesce(name, id), coalesce(path, file_path, ''), json(properties) \
                 FROM nodes WHERE kind IN ({wk_sql}) \
                   AND (lower(name) = @q OR lower(id) = @q OR lower(id) LIKE '%' || @q) \
                 ORDER BY CASE WHEN kind = {} THEN 1 WHEN kind = {} THEN 2 ELSE 0 END, kind ASC LIMIT 1;",
                NodeKind::Project.id(),
                NodeKind::Library.id()
            ),
            &params,
        )
        .map_err(|e| e.to_string())?
        .rows;

    let (nid, sid, kind_str, clean_name, svc_path, language, framework) =
        if let Some(r) = rows.first() {
            let nid = r.first().and_then(Value::as_i64).unwrap_or(0);
            let sid = r.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
            let kid = r.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
            let kstr = decode_node_kind(kid).unwrap_or("Service").to_owned();
            let nm = r
                .get(3)
                .and_then(Value::as_str)
                .unwrap_or(service_name)
                .to_ascii_lowercase();
            let sp = r.get(4).and_then(Value::as_str).unwrap_or("").to_owned();
            let props = Value::Object(crate::evidence::parse_props_obj(r.get(5)));
            let lang = props
                .get("language")
                .or_else(|| props.get("project_type"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let fw = props
                .get("framework")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            (nid, sid, kstr, nm, sp, lang, fw)
        } else {
            (
                0,
                format!("workspace:s:{}", service_name.to_ascii_lowercase()),
                "Service".to_owned(),
                service_name.to_ascii_lowercase(),
                service_name.to_owned(),
                String::new(),
                String::new(),
            )
        };

    let eps = query_service_group_items(&store, nid, &svc_path, &[NodeKind::Endpoint]);
    let svcs = query_service_peer_workloads(&store, nid, &svc_path);
    let dbs = query_service_group_items(&store, nid, &svc_path, &[NodeKind::Database]);
    let topics = query_service_group_items(&store, nid, &svc_path, &[NodeKind::Topic]);
    let exts = query_service_group_items(
        &store,
        nid,
        &svc_path,
        &[NodeKind::ExternalService, NodeKind::CloudService],
    );

    Ok(json!({
        "serviceName": clean_name,
        "serviceId": sid,
        "kind": kind_str,
        "framework": framework,
        "language": language,
        "groups": [
            { "categoryKey": "endpoints", "label": "API Endpoints", "icon": "radio-tower", "count": eps.len(), "items": eps },
            { "categoryKey": "services", "label": "Downstream Services", "icon": "zap", "count": svcs.len(), "items": svcs },
            { "categoryKey": "databases", "label": "Databases & Storage", "icon": "database", "count": dbs.len(), "items": dbs },
            { "categoryKey": "topics", "label": "Message Topics & Queues", "icon": "mail", "count": topics.len(), "items": topics },
            { "categoryKey": "external", "label": "External & Cloud APIs", "icon": "cloud", "count": exts.len(), "items": exts }
        ]
    }))
}

/// `GET /api/contracts/{service}?direction=all|inbound|outbound`: returns C# `ServiceContractDto`.
pub fn build_service_contracts_dto(
    ctx: &ServerContext,
    service_name: &str,
    direction: &str,
) -> Result<Value, String> {
    let caps = build_service_capabilities_dto(ctx, service_name)?;
    let dir = direction.trim().to_ascii_lowercase();
    let include_in = dir.is_empty() || dir == "all" || dir == "inbound" || dir == "incoming";
    let include_out = dir.is_empty() || dir == "all" || dir == "outbound" || dir == "outgoing";

    let extract_names = |key: &str| -> Vec<String> {
        caps.get("groups")
            .and_then(Value::as_array)
            .and_then(|groups| {
                groups
                    .iter()
                    .find(|g| g.get("categoryKey").and_then(Value::as_str) == Some(key))
            })
            .and_then(|g| g.get("items").and_then(Value::as_array))
            .map(|items| {
                items
                    .iter()
                    .filter_map(|it| it.get("name").and_then(Value::as_str).map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };

    let ingress_endpoints = if include_in {
        extract_names("endpoints")
    } else {
        Vec::new()
    };
    let outbound_service_calls = if include_out {
        extract_names("services")
    } else {
        Vec::new()
    };
    let databases = if include_out {
        extract_names("databases")
    } else {
        Vec::new()
    };
    let topic_items: Vec<&Value> = caps
        .get("groups")
        .and_then(Value::as_array)
        .and_then(|groups| {
            groups
                .iter()
                .find(|g| g.get("categoryKey").and_then(Value::as_str) == Some("topics"))
        })
        .and_then(|g| g.get("items").and_then(Value::as_array))
        .map(|items| items.iter().collect())
        .unwrap_or_default();
    let mut published_topics = Vec::new();
    let mut subscribed_topics = Vec::new();
    for item in topic_items {
        let Some(name) = item.get("name").and_then(Value::as_str) else {
            continue;
        };
        let details = item
            .get("details")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let is_pub = details.contains("published");
        let is_sub = details.contains("subscribed");
        let is_undirected = !is_pub && !is_sub;
        if include_out && (is_pub || is_undirected) {
            published_topics.push(name.to_owned());
        }
        if include_in && (is_sub || is_undirected) {
            subscribed_topics.push(name.to_owned());
        }
    }
    let external_services = if include_out {
        extract_names("external")
    } else {
        Vec::new()
    };

    let mut out = json!({
        "serviceName": caps.get("serviceName").and_then(Value::as_str).unwrap_or(service_name),
        "kind": caps.get("kind").and_then(Value::as_str).unwrap_or("Service"),
        "ingressEndpoints": ingress_endpoints,
        "subscribedTopics": subscribed_topics,
        "outboundServiceCalls": outbound_service_calls,
        "publishedTopics": published_topics,
        "databases": databases,
        "externalServices": external_services
    });
    if let Some(fw) = caps
        .get("framework")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        out["framework"] = json!(fw);
    }
    if let Some(lang) = caps
        .get("language")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        out["language"] = json!(lang);
    }
    Ok(out)
}

/// `GET /api/catalog/entrypoints` and `GET /api/catalog/databases`: `{ items, count }`.
pub fn build_catalog_dto(ctx: &ServerContext, is_database: bool) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let kinds = if is_database {
        node_kinds_in_sql(&[NodeKind::Database, NodeKind::Table])
    } else {
        node_kinds_in_sql(&[NodeKind::Endpoint, NodeKind::EntryPoint])
    };
    let rows = store
        .execute_sql(
            &format!(
                "SELECT id, kind, coalesce(name, id), coalesce(file_path, path), json(properties) \
                 FROM nodes WHERE kind IN ({kinds}) ORDER BY kind ASC, name ASC LIMIT 500;"
            ),
            &BTreeMap::new(),
        )
        .map_err(|e| e.to_string())?
        .rows;

    let items: Vec<Value> = rows
        .into_iter()
        .map(|r| {
            let id = r.first().and_then(Value::as_str).unwrap_or("");
            let kid = r.get(1).and_then(Value::as_i64).unwrap_or(0) as i32;
            let kind = decode_node_kind(kid).unwrap_or("Node");
            let name = r.get(2).and_then(Value::as_str).unwrap_or(id);
            let fp = r.get(3).and_then(Value::as_str).filter(|s| !s.is_empty());
            let props = Value::Object(crate::evidence::parse_props_obj(r.get(4)));
            let mut item = json!({
                "id": id,
                "kind": kind,
                "name": name,
                "displayName": name,
            });
            if let Some(p) = fp {
                item["filePath"] = json!(p);
            }
            if let Some(ls) = props.get("start_line").and_then(Value::as_i64).filter(|&n| n > 0) {
                item["lineStart"] = json!(ls);
            }
            if is_database {
                let eng = props
                    .get("engine")
                    .and_then(Value::as_str)
                    .unwrap_or("Relational");
                item["properties"] = json!({ "engine": eng });
            }
            item
        })
        .collect();

    let count = items.len();
    Ok(json!({ "items": items, "count": count }))
}

fn service_dir_prefix(svc_path: &str) -> String {
    let norm = svc_path.replace('\\', "/");
    let trimmed = norm.trim_matches('/');
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some((parent, last)) = trimmed.rsplit_once('/')
        && last.contains('.')
        && !parent.is_empty()
    {
        return parent.to_owned();
    }
    trimmed.to_owned()
}

fn json_val_is_true(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().is_some_and(|i| i != 0),
        Some(Value::String(s)) => s.eq_ignore_ascii_case("true") || s == "1",
        _ => false,
    }
}

fn path_matches_dir_prefix(path_low: &str, dir_low: &str) -> bool {
    !dir_low.is_empty()
        && (path_low == dir_low
            || (path_low.starts_with(dir_low)
                && path_low.as_bytes().get(dir_low.len()) == Some(&b'/')))
}

fn query_topic_directions(
    store: &ce_storage::GraphStore,
    nid: i64,
    pref: &str,
) -> HashMap<i64, (bool, bool)> {
    let mut dirs: HashMap<i64, (bool, bool)> = HashMap::new();
    let rel_sql = rel_kinds_in_sql(&[
        RelationshipKind::PublishesTo,
        RelationshipKind::PublishedBy,
        RelationshipKind::SubscribesTo,
        RelationshipKind::SubscribedBy,
    ]);
    let mut params = BTreeMap::new();
    params.insert("nid".into(), json!(nid));
    params.insert("pref".into(), json!(pref));
    let sql = format!(
        "SELECT e.kind, e.from_id, e.to_id \
         FROM edges e \
         LEFT JOIN nodes nf ON nf.nid = e.from_id \
         LEFT JOIN nodes nt ON nt.nid = e.to_id \
         WHERE e.kind IN ({rel_sql}) \
           AND (e.from_id = @nid OR e.to_id = @nid \
                OR lower(coalesce(nf.file_path, nf.path, '')) LIKE @pref \
                OR lower(coalesce(nt.file_path, nt.path, '')) LIKE @pref);"
    );
    if let Ok(res) = store.execute_sql(&sql, &params) {
        for r in res.rows {
            let ek = r.first().and_then(Value::as_i64).unwrap_or(0) as i32;
            let from_id = r.get(1).and_then(Value::as_i64).unwrap_or(0);
            let to_id = r.get(2).and_then(Value::as_i64).unwrap_or(0);
            if ek == RelationshipKind::PublishesTo.id() {
                dirs.entry(to_id).or_insert((false, false)).0 = true;
            } else if ek == RelationshipKind::PublishedBy.id() {
                dirs.entry(from_id).or_insert((false, false)).0 = true;
            } else if ek == RelationshipKind::SubscribesTo.id() {
                dirs.entry(to_id).or_insert((false, false)).1 = true;
            } else if ek == RelationshipKind::SubscribedBy.id() {
                dirs.entry(from_id).or_insert((false, false)).1 = true;
            }
        }
    }
    dirs
}

fn query_service_group_items(
    store: &ce_storage::GraphStore,
    nid: i64,
    svc_path: &str,
    kinds: &[NodeKind],
) -> Vec<Value> {
    let is_external_group = kinds.contains(&NodeKind::ExternalService);
    let is_topic_group = kinds.contains(&NodeKind::Topic);
    let k_sql = node_kinds_in_sql(kinds);
    let dir_prefix = service_dir_prefix(svc_path);
    let pref = if dir_prefix.is_empty() {
        "\u{ffff}".to_owned()
    } else {
        format!("{}/%", dir_prefix.to_ascii_lowercase())
    };
    let topic_dirs = if is_topic_group {
        query_topic_directions(store, nid, &pref)
    } else {
        HashMap::new()
    };

    let mut params = BTreeMap::new();
    params.insert("nid".into(), json!(nid));
    params.insert("pref".into(), json!(&pref));
    let kind_filter = if is_external_group {
        format!("(n.kind IN ({k_sql}) OR lower(coalesce(n.name, '')) LIKE 'environment.%')")
    } else {
        format!("(n.kind IN ({k_sql}) AND lower(coalesce(n.name, '')) NOT LIKE 'environment.%')")
    };
    let sql = format!(
        "SELECT DISTINCT n.nid, n.id, n.kind, coalesce(n.name, n.id), coalesce(n.file_path, n.path, ''), json(n.properties) \
         FROM nodes n \
         WHERE {kind_filter} \
           AND (n.nid IN ( \
                 SELECT to_id FROM edges WHERE from_id = @nid \
                 UNION SELECT from_id FROM edges WHERE to_id = @nid \
                 UNION SELECT e.to_id FROM edges e JOIN nodes s ON s.nid = e.from_id WHERE lower(coalesce(s.file_path, s.path, '')) LIKE @pref \
                 UNION SELECT e.from_id FROM edges e JOIN nodes s ON s.nid = e.to_id WHERE lower(coalesce(s.file_path, s.path, '')) LIKE @pref \
               ) \
               OR lower(coalesce(n.file_path, n.path, '')) LIKE @pref) \
         LIMIT 200;"
    );
    let mut items: Vec<Value> = store
        .execute_sql(&sql, &params)
        .map(|r| {
            r.rows
                .into_iter()
                .filter_map(|row| {
                    let item_nid = row.first().and_then(Value::as_i64).unwrap_or(0);
                    let raw_id = row.get(1).and_then(Value::as_str).unwrap_or("");
                    let kid = row.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
                    let kstr = decode_node_kind(kid).unwrap_or("Node");
                    let id = if kstr == "Database" {
                        raw_id.replacen("workspace:db:", "ws:db:", 1)
                    } else {
                        raw_id.to_owned()
                    };
                    let name = row.get(3).and_then(Value::as_str).unwrap_or("");
                    let fp = row.get(4).and_then(Value::as_str).unwrap_or("");
                    let props: Value = row
                        .get(5)
                        .and_then(Value::as_str)
                        .and_then(|s| serde_json::from_str(s).ok())
                        .unwrap_or_else(|| json!({}));
                    let is_internal = props
                        .get("is_internal")
                        .and_then(|v| v.as_bool().or_else(|| v.as_str().map(|s| s == "true")))
                        .unwrap_or(false)
                        || matches!(
                            props.get("broker_type").and_then(Value::as_str),
                            Some("mediatr" | "in-memory")
                        );
                    if is_topic_group && is_internal {
                        return None;
                    }
                    let protocol = props
                        .get("protocol")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty());
                    let method = props
                        .get("http_method")
                        .or_else(|| props.get("method"))
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty());
                    let route = props
                        .get("route_template")
                        .or_else(|| props.get("route"))
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty());
                    let line = props
                        .get("start_line")
                        .or_else(|| props.get("line"))
                        .and_then(|v| {
                            v.as_i64()
                                .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
                        })
                        .filter(|&n| n > 0);
                    let details = if kstr == "Endpoint" {
                        let proto = protocol.unwrap_or("REST");
                        match (method, route) {
                            (Some(m), Some(r)) => format!("[{proto}] {m} {r}"),
                            (Some(m), None) => format!("[{proto}] {m}"),
                            (None, Some(r)) => format!("[{proto}] {r}"),
                            (None, None) => format!("[{proto}]"),
                        }
                    } else if is_topic_group {
                        match topic_dirs.get(&item_nid).copied() {
                            Some((true, false)) => "Published topic".to_owned(),
                            Some((false, true)) => "Subscribed topic".to_owned(),
                            Some((true, true)) => "Published / Subscribed topic".to_owned(),
                            _ => "Topic".to_owned(),
                        }
                    } else {
                        props
                            .get("engine")
                            .or_else(|| props.get("db_type"))
                            .or_else(|| props.get("route"))
                            .and_then(Value::as_str)
                            .unwrap_or(kstr)
                            .to_owned()
                    };
                    let mut item = json!({
                        "id": id,
                        "name": name,
                        "kind": if name.to_ascii_lowercase().starts_with("environment.") { "ExternalService" } else { kstr },
                        "filePath": fp,
                        "details": details
                    });
                    if let Some(p) = protocol {
                        item["protocol"] = json!(p);
                    }
                    if let Some(m) = method {
                        item["method"] = json!(m);
                    }
                    if let Some(r) = route {
                        item["route"] = json!(r);
                    }
                    if let Some(l) = line {
                        item["line"] = json!(l);
                    }
                    Some(item)
                })
                .collect()
        })
        .unwrap_or_default();
    items.sort_by(|a, b| {
        let na = a.get("name").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
        let nb = b.get("name").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
        na.cmp(&nb).then_with(|| {
            let ia = a.get("id").and_then(Value::as_str).unwrap_or("");
            let ib = b.get("id").and_then(Value::as_str).unwrap_or("");
            ia.cmp(ib)
        })
    });
    items
}

fn query_service_peer_workloads(
    store: &ce_storage::GraphStore,
    nid: i64,
    svc_path: &str,
) -> Vec<Value> {
    let dir_prefix = service_dir_prefix(svc_path);
    let pref = if dir_prefix.is_empty() {
        "\u{ffff}".to_owned()
    } else {
        format!("{}/%", dir_prefix.to_ascii_lowercase())
    };
    if nid <= 0 && dir_prefix.is_empty() {
        return Vec::new();
    }
    let wk_sql = node_kinds_in_sql(&[
        NodeKind::Service,
        NodeKind::App,
        NodeKind::Worker,
        NodeKind::CliTool,
        NodeKind::Project,
    ]);
    let rel_sql = rel_kinds_in_sql(&[
        RelationshipKind::ServiceCall,
        RelationshipKind::DependsOn,
        RelationshipKind::Calls,
    ]);
    let mut params = BTreeMap::new();
    params.insert("nid".into(), json!(nid));
    params.insert("pref".into(), json!(pref));
    let sql = format!(
        "SELECT DISTINCT n.id, n.kind, coalesce(n.name, n.id), coalesce(n.path, n.file_path, ''), json(n.properties) \
         FROM edges e \
         JOIN nodes n ON n.nid = e.to_id \
         LEFT JOIN nodes src ON src.nid = e.from_id \
         WHERE (e.from_id = @nid OR lower(coalesce(src.file_path, src.path, '')) LIKE @pref) \
           AND e.kind IN ({rel_sql}) AND n.kind IN ({wk_sql}) AND n.nid != @nid \
           AND lower(coalesce(n.name, '')) NOT LIKE 'environment.%' \
         LIMIT 100;"
    );
    let mut seen_names = std::collections::HashSet::new();
    let mut items: Vec<Value> = store
        .execute_sql(&sql, &params)
        .map(|r| {
            r.rows
                .into_iter()
                .filter_map(|row| {
                    let kid = row.get(1).and_then(Value::as_i64).unwrap_or(0) as i32;
                    let name = row.get(2).and_then(Value::as_str).unwrap_or("");
                    let fp = row.get(3).and_then(Value::as_str).unwrap_or("");
                    let props = Value::Object(crate::evidence::parse_props_obj(row.get(4)));
                    let role = props
                        .get("role")
                        .or_else(|| props.get("primary_role"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let is_lib = props
                        .get("is_library")
                        .and_then(|v| v.as_bool().or_else(|| v.as_str().map(|s| s == "true")))
                        .unwrap_or(false)
                        || matches!(role, "Library" | "SharedLibrary" | "Test" | "TestSuite");
                    if is_lib || (kid == NodeKind::Project.id() && is_test_or_docs_project_bc(name, fp)) {
                        return None;
                    }
                    if !seen_names.insert(name.to_ascii_lowercase()) {
                        return None;
                    }
                    let kstr = if kid == NodeKind::Project.id() {
                        match role {
                            "App" | "FrontendApp" => "App",
                            "Worker" | "DatabaseMigration" => "Worker",
                            "CliTool" | "Cli" => "CliTool",
                            _ => "Service",
                        }
                    } else {
                        decode_node_kind(kid).unwrap_or("Service")
                    };
                    Some(json!({
                        "id": row.first().and_then(Value::as_str).unwrap_or(""),
                        "name": name,
                        "kind": kstr,
                        "filePath": fp,
                        "details": kstr
                    }))
                })
                .collect()
        })
        .unwrap_or_default();
    items.sort_by(|a, b| {
        let na = a.get("name").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
        let nb = b.get("name").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
        na.cmp(&nb)
    });
    items
}

pub(crate) fn humanize_title(raw: &str) -> String {
    let cleaned = raw.replace(['.', '_', '-'], " ");
    let mut out = String::with_capacity(cleaned.len() + 4);
    for (idx, word) in cleaned.split_whitespace().enumerate() {
        if idx > 0 {
            out.push(' ');
        }
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
    if out.is_empty() {
        raw.to_owned()
    } else {
        out
    }
}
