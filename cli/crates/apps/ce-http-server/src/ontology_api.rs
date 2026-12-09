//! `/api/ontology*` and `/api/catalog/*` DTO builders matching C# `CodeExplorer.Server`
//! and `vscode-extension` (`OntologyExplorerView`, `CodeExplorerTreeDataProvider`).

use crate::routes::ServerContext;
use ce_ontology::{
    NodeKind, RelationshipKind, WORKLOAD_CONCRETE_KINDS, decode_node_kind, node_kinds_in_sql,
    rel_kinds_in_sql,
};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

const BUNDLED_ONTOLOGY_JSON: &str = include_str!("ontology_schema.json");

fn cached_ontology_schema() -> &'static Value {
    static SCHEMA: OnceLock<Value> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(BUNDLED_ONTOLOGY_JSON).unwrap_or_else(|_| json!({})))
}

/// `GET /api/ontology`: `{ schema, workspace: { totalNodes, totalEdges, nodeCounts, relationshipCounts } }`.
pub fn build_ontology_schema_response(ctx: &ServerContext) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let (total_nodes, total_edges) = store.get_graph_counts().unwrap_or((0, 0));
    let tax = store.get_taxonomy().map_err(|e| e.to_string())?;

    let mut node_counts = Map::new();
    for nk in tax.node_kinds {
        node_counts.insert(nk.kind, json!(nk.count));
    }
    let mut rel_counts = Map::new();
    for rk in tax.relationship_kinds {
        rel_counts.insert(rk.kind, json!(rk.count));
    }
    let observed_triples: Vec<Value> = tax
        .triples
        .into_iter()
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

    // 1. Load projects ordered by `length(path) DESC` matching `SqliteGraphClient.Intents.cs:47`.
    let proj_rows = store
        .execute_sql(
            &format!(
                "SELECT id, coalesce(name, ''), coalesce(path, ''), \
                 coalesce(json_extract(properties, '$.role'), json_extract(properties, '$.primary_role'), ''), \
                 coalesce(json_extract(properties, '$.is_library'), 'false') \
                 FROM nodes WHERE kind = {} ORDER BY length(coalesce(path, '')) DESC;",
                NodeKind::Project.id()
            ),
            &empty,
        )
        .map(|r| r.rows)
        .unwrap_or_default();

    struct ProjSig {
        name: String,
        path: String,
        role: String,
        is_lib: bool,
    }
    let mut projects: Vec<ProjSig> = Vec::with_capacity(proj_rows.len());
    for r in proj_rows {
        let name = r.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
        let mut path = r.get(2).and_then(Value::as_str).unwrap_or("").to_owned();
        let role = r.get(3).and_then(Value::as_str).unwrap_or("").to_owned();
        let is_lib_str = r.get(4).and_then(Value::as_str).unwrap_or("false");
        let is_lib = is_lib_str == "true" || matches!(role.as_str(), "SharedLibrary" | "Library");
        if path.trim().is_empty() {
            path.clone_from(&name);
        }
        let clean_path = path.replace('\\', "/").trim_matches('/').to_owned();
        projects.push(ProjSig {
            name,
            path: clean_path,
            role,
            is_lib,
        });
    }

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
            .find(|p| path_low.starts_with(&p.path.to_ascii_lowercase()))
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
    }

    let mut group_order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, BcGroup> = HashMap::new();

    for p in &projects {
        if matches!(p.role.as_str(), "Test" | "TestSuite")
            || is_test_or_docs_project_bc(&p.name, &p.path)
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
                },
            );
        }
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
        let proj_count = g.projects.len();
        let file_count = proj_count * 5;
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
            "pureDomainCount": 0,
            "purityPercentage": 0,
            "layers": {},
            "patterns": {},
            "operations": {},
            "targetEntities": entities,
            "capabilities": capabilities,
            "emittedEvents": emitted_events,
            "handledEvents": [],
            "projects": projects_sorted,
            "files": [],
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
        "hasIntents": false,
        "domains": domains,
        "contexts": contexts,
        "interactions": [],
        "totalIntents": 0,
        "totalPureDomains": 0
    }))
}

/// `GET /api/ontology/services`: returns `Vec<ServiceSummaryDto>`.
pub fn build_ontology_services_list(ctx: &ServerContext) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let empty = BTreeMap::new();
    let wk_sql = node_kinds_in_sql(WORKLOAD_CONCRETE_KINDS);
    let rows = store
        .execute_sql(
            &format!(
                "SELECT nid, id, kind, coalesce(name, id), coalesce(path, file_path, ''), json(properties) \
                 FROM nodes WHERE kind IN ({wk_sql}) ORDER BY lower(coalesce(name, id));"
            ),
            &empty,
        )
        .map_err(|e| e.to_string())?
        .rows;

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let nid = row.first().and_then(Value::as_i64).unwrap_or(0);
        let sid = row.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
        let kind_id = row.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
        let kind_str = decode_node_kind(kind_id).unwrap_or("Service");
        let name = row.get(3).and_then(Value::as_str).unwrap_or("").to_owned();
        let path = row.get(4).and_then(Value::as_str).unwrap_or("");
        let props: Value = row
            .get(5)
            .and_then(Value::as_str)
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_else(|| json!({}));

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

        let (ep_cnt, db_cnt, top_cnt, svc_cnt, ext_cnt) =
            count_service_neighbors(&store, nid, path);

        out.push(json!({
            "serviceName": name.to_ascii_lowercase(),
            "serviceId": sid,
            "kind": kind_str,
            "primaryRole": kind_str,
            "secondaryRoles": [],
            "framework": framework,
            "language": language,
            "endpointCount": ep_cnt,
            "databaseCount": db_cnt,
            "topicCount": top_cnt,
            "serviceCount": svc_cnt,
            "externalCount": ext_cnt
        }));
    }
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
                 ORDER BY kind ASC LIMIT 1;"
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
            let props: Value = r
                .get(5)
                .and_then(Value::as_str)
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or_else(|| json!({}));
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
    let svcs = query_service_peer_workloads(&store, nid);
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
    let topics = extract_names("topics");
    let published_topics = if include_out {
        topics.clone()
    } else {
        Vec::new()
    };
    let subscribed_topics = if include_in { topics } else { Vec::new() };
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
            let props: Value = r
                .get(4)
                .and_then(Value::as_str)
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or_else(|| json!({}));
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

fn count_service_neighbors(
    store: &ce_storage::GraphStore,
    nid: i64,
    svc_path: &str,
) -> (usize, usize, usize, usize, usize) {
    let ep_cnt = query_service_group_items(store, nid, svc_path, &[NodeKind::Endpoint]).len();
    let db_cnt = query_service_group_items(store, nid, svc_path, &[NodeKind::Database]).len();
    let top_cnt = query_service_group_items(store, nid, svc_path, &[NodeKind::Topic]).len();
    let svc_cnt = query_service_peer_workloads(store, nid).len();
    let ext_cnt = query_service_group_items(
        store,
        nid,
        svc_path,
        &[NodeKind::ExternalService, NodeKind::CloudService],
    )
    .len();
    (ep_cnt, db_cnt, top_cnt, svc_cnt, ext_cnt)
}

fn query_service_group_items(
    store: &ce_storage::GraphStore,
    nid: i64,
    svc_path: &str,
    kinds: &[NodeKind],
) -> Vec<Value> {
    let k_sql = node_kinds_in_sql(kinds);
    let mut params = BTreeMap::new();
    params.insert("nid".into(), json!(nid));
    params.insert(
        "pref".into(),
        json!(if svc_path.is_empty() {
            "\u{ffff}".to_owned()
        } else {
            format!("{}/%", svc_path.trim_end_matches('/'))
        }),
    );
    let sql = format!(
        "SELECT DISTINCT n.id, n.kind, coalesce(n.name, n.id), coalesce(n.file_path, n.path, ''), json(n.properties) \
         FROM nodes n \
         WHERE n.kind IN ({k_sql}) \
           AND (n.nid IN (SELECT to_id FROM edges WHERE from_id = @nid UNION SELECT from_id FROM edges WHERE to_id = @nid) \
                OR coalesce(n.file_path, n.path, '') LIKE @pref) \
         LIMIT 100;"
    );
    store
        .execute_sql(&sql, &params)
        .map(|r| {
            r.rows
                .into_iter()
                .map(|row| {
                    let raw_id = row.first().and_then(Value::as_str).unwrap_or("");
                    let kid = row.get(1).and_then(Value::as_i64).unwrap_or(0) as i32;
                    let kstr = decode_node_kind(kid).unwrap_or("Node");
                    let id = if kstr == "Database" {
                        raw_id.replacen("workspace:db:", "ws:db:", 1)
                    } else {
                        raw_id.to_owned()
                    };
                    let name = row.get(2).and_then(Value::as_str).unwrap_or("");
                    let fp = row.get(3).and_then(Value::as_str).unwrap_or("");
                    let props: Value = row
                        .get(4)
                        .and_then(Value::as_str)
                        .and_then(|s| serde_json::from_str(s).ok())
                        .unwrap_or_else(|| json!({}));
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
                        "kind": kstr,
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
                    item
                })
                .collect()
        })
        .unwrap_or_default()
}

fn query_service_peer_workloads(store: &ce_storage::GraphStore, nid: i64) -> Vec<Value> {
    if nid <= 0 {
        return Vec::new();
    }
    let wk_sql = node_kinds_in_sql(WORKLOAD_CONCRETE_KINDS);
    let rel_sql = rel_kinds_in_sql(&[RelationshipKind::ServiceCall, RelationshipKind::DependsOn]);
    let mut params = BTreeMap::new();
    params.insert("nid".into(), json!(nid));
    let sql = format!(
        "SELECT DISTINCT n.id, n.kind, coalesce(n.name, n.id), coalesce(n.path, n.file_path, '') \
         FROM edges e JOIN nodes n ON n.nid = e.to_id \
         WHERE e.from_id = @nid AND e.kind IN ({rel_sql}) AND n.kind IN ({wk_sql}) AND n.nid != @nid \
         LIMIT 50;"
    );
    store
        .execute_sql(&sql, &params)
        .map(|r| {
            r.rows
                .into_iter()
                .map(|row| {
                    let kid = row.get(1).and_then(Value::as_i64).unwrap_or(0) as i32;
                    let kstr = decode_node_kind(kid).unwrap_or("Service");
                    json!({
                        "id": row.first().and_then(Value::as_str).unwrap_or(""),
                        "name": row.get(2).and_then(Value::as_str).unwrap_or(""),
                        "kind": kstr,
                        "filePath": row.get(3).and_then(Value::as_str).unwrap_or(""),
                        "details": kstr
                    })
                })
                .collect()
        })
        .unwrap_or_default()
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
