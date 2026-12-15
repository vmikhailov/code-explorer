//! `ce-diff` — fast native SQLite `graph.db` v7 comparator (ce1 vs ce2).
//! Compares nodes (IDs, kinds, fields, JSONB properties) and edges across two `graph.db` files
//! and exits with code 0 on 100% exact match or code 1 on any discrepancy.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use ce_ontology::{NodeKind, RelationshipKind};
use ce_storage::GraphStore;
use clap::Parser;
use serde::Serialize;
use serde_json::{Map, Value};

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[derive(Parser, Debug)]
#[command(name = "ce-diff", about = "Compare two CodeExplorer graph.db v7 databases")]
struct Args {
    /// Reference database (e.g. ce1 graph.db)
    db1: PathBuf,
    /// Candidate database (e.g. ce2 graph.db)
    db2: PathBuf,
    /// Emit machine-readable JSON output
    #[arg(long, default_value_t = false)]
    json: bool,
    /// Max sample entries per discrepancy category
    #[arg(long, default_value_t = 5)]
    sample: usize,
    /// Restrict comparison to Layer 1-3 node kinds only
    #[arg(long, default_value_t = false)]
    layers_1_3: bool,
    /// Include Workspace.indexed_at wall-clock timestamp in comparison
    #[arg(long, default_value_t = false)]
    include_indexed_at: bool,
    /// Match nodes and edge endpoints by semantic signature (kind + normalized path/name/line) instead of raw node id
    #[arg(long, default_value_t = false)]
    match_by_signature: bool,
}

#[derive(Debug, Clone)]
struct NodeRow {
    id: String,
    kind: i32,
    name: Option<String>,
    path: Option<String>,
    file_path: Option<String>,
    props: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct EdgeKey {
    from_id: String,
    to_id: String,
    kind: i32,
    props_canonical: String,
}

#[derive(Debug, Serialize)]
struct KindDiffReport {
    kind: String,
    db1_count: usize,
    db2_count: usize,
    only_in_db1: usize,
    only_in_db2: usize,
    field_diffs: BTreeMap<String, usize>,
    prop_diffs: BTreeMap<String, usize>,
    only_in_db1_sample: Vec<String>,
    only_in_db2_sample: Vec<String>,
    field_diff_sample: Vec<Value>,
    prop_diff_sample: Vec<Value>,
}

#[derive(Debug, Serialize)]
struct EdgeKindDiffReport {
    rel_kind: String,
    db1_count: usize,
    db2_count: usize,
    only_in_db1: usize,
    only_in_db2: usize,
    only_in_db1_sample: Vec<String>,
    only_in_db2_sample: Vec<String>,
}

#[derive(Debug, Serialize)]
struct DiffReport {
    exact_match: bool,
    db1: String,
    db2: String,
    db1_nodes: usize,
    db2_nodes: usize,
    db1_edges: usize,
    db2_edges: usize,
    node_diffs: Vec<KindDiffReport>,
    edge_diffs: Vec<EdgeKindDiffReport>,
}

fn node_kind_label(code: i32) -> String {
    NodeKind::from_id(code)
        .map(|k| k.label().to_owned())
        .unwrap_or_else(|| format!("Kind({code})"))
}

fn rel_kind_label(code: i32) -> String {
    RelationshipKind::from_id(code)
        .map(|k| k.label().to_owned())
        .unwrap_or_else(|| format!("Rel({code})"))
}

fn is_layer_1_to_3_kind(code: i32) -> bool {
    matches!(
        NodeKind::from_id(code),
        Some(
            NodeKind::Workspace
                | NodeKind::FilesStructure
                | NodeKind::Folder
                | NodeKind::File
                | NodeKind::GitSettings
                | NodeKind::ScanIssue
                | NodeKind::ProjectsStructure
                | NodeKind::Project
                | NodeKind::Package
                | NodeKind::EntryPoint
                | NodeKind::SyntaxStructure
                | NodeKind::ProjectSyntax
                | NodeKind::Type
                | NodeKind::Function
                | NodeKind::Member
                | NodeKind::Parameter
                | NodeKind::Scope
                | NodeKind::CallArgument
                | NodeKind::CallLiteral
        )
    )
}

fn parse_props_map(raw: Option<String>) -> Map<String, Value> {
    let Some(s) = raw else {
        return Map::new();
    };
    if s.is_empty() || s == "{}" {
        return Map::new();
    }
    match serde_json::from_str::<Value>(&s) {
        Ok(Value::Object(m)) => m,
        Ok(other) => {
            let mut m = Map::new();
            m.insert("__value__".to_owned(), other);
            m
        }
        Err(_) => {
            let mut m = Map::new();
            m.insert("__raw__".to_owned(), Value::String(s));
            m
        }
    }
}

fn canonicalize_json(val: &Value) -> Value {
    match val {
        Value::Object(map) => {
            let mut sorted = BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k.clone(), canonicalize_json(v));
            }
            let mut out = Map::new();
            for (k, v) in sorted {
                out.insert(k, v);
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(canonicalize_json).collect()),
        other => other.clone(),
    }
}

fn norm_slash(s: &str) -> String {
    s.replace('\\', "/")
}

fn prop_u64(props: &Map<String, Value>, key: &str) -> Option<u64> {
    props.get(key).and_then(|v| v.as_u64())
}

fn node_signature_base(row: &NodeRow) -> String {
    let nk = NodeKind::from_id(row.kind);
    let label = node_kind_label(row.kind);
    match nk {
        Some(
            NodeKind::Workspace
            | NodeKind::FilesStructure
            | NodeKind::ProjectsStructure
            | NodeKind::SyntaxStructure
            | NodeKind::GitSettings,
        ) => label,
        Some(NodeKind::File) => {
            let p = row
                .path
                .as_deref()
                .or(row.file_path.as_deref())
                .or(row.name.as_deref())
                .unwrap_or(&row.id);
            format!("{label}:{}", norm_slash(p))
        }
        Some(NodeKind::Folder) => {
            let p = row
                .path
                .as_deref()
                .or_else(|| row.props.get("relative_path").and_then(|v| v.as_str()))
                .or(row.name.as_deref())
                .unwrap_or(&row.id);
            format!("{label}:{}", norm_slash(p))
        }
        Some(NodeKind::Project) => {
            let n = row.name.as_deref().unwrap_or(&row.id).to_ascii_lowercase();
            format!("{label}:{n}")
        }
        Some(NodeKind::ProjectSyntax) => {
            let n = row
                .path
                .as_deref()
                .or_else(|| {
                    row.name
                        .as_deref()
                        .map(|s| s.strip_suffix(" syntax").unwrap_or(s))
                })
                .unwrap_or(&row.id)
                .to_ascii_lowercase();
            format!("{label}:{n}")
        }
        Some(NodeKind::Package) => {
            let n = row.name.as_deref().unwrap_or(&row.id).to_ascii_lowercase();
            format!("{label}:{n}")
        }
        _ => {
            let file = row
                .file_path
                .as_deref()
                .or(row.path.as_deref())
                .map(norm_slash)
                .unwrap_or_default();
            let name = row.name.as_deref().unwrap_or("");
            let line = prop_u64(&row.props, "start_line")
                .or_else(|| prop_u64(&row.props, "line"))
                .map(|l| format!("@{l}"))
                .unwrap_or_default();
            let col = prop_u64(&row.props, "start_column")
                .or_else(|| prop_u64(&row.props, "column"))
                .map(|c| format!(":{c}"))
                .unwrap_or_default();
            format!("{label}:{file}:{name}{line}{col}")
        }
    }
}

fn load_db(
    path: &Path,
    layers_1_3: bool,
    match_by_signature: bool,
) -> Result<(BTreeMap<String, NodeRow>, BTreeSet<EdgeKey>), String> {
    let store = GraphStore::open_read_only(path)
        .map_err(|e| format!("Failed to open '{}': {e}", path.display()))?;
    let empty_params = BTreeMap::new();

    let mut nid_to_info: BTreeMap<i64, (String, i32)> = BTreeMap::new();
    let mut nodes: BTreeMap<String, NodeRow> = BTreeMap::new();
    let mut sig_counts: BTreeMap<String, usize> = BTreeMap::new();

    {
        let n_fp = ce_ontology::node_file_path_sql("n");
        let n_path = ce_ontology::node_path_sql("n");
        let nodes_sql = format!(
            "SELECT n.nid, n.id, n.kind, n.name, {n_path}, {n_fp}, json(n.properties) FROM nodes n"
        );
        let res = store
            .execute_sql(&nodes_sql, &empty_params)
            .map_err(|e| format!("Failed to query nodes in '{}': {e}", path.display()))?;

        for row in res.rows {
            let nid = row.first().and_then(|v| v.as_i64()).unwrap_or_default();
            let id = row.get(1).and_then(|v| v.as_str()).unwrap_or_default().to_owned();
            let kind = row.get(2).and_then(|v| v.as_i64()).unwrap_or_default() as i32;
            let name = row.get(3).and_then(|v| v.as_str()).map(str::to_owned);
            let path_col = row.get(4).and_then(|v| v.as_str()).map(str::to_owned);
            let file_path = row.get(5).and_then(|v| v.as_str()).map(str::to_owned);
            let props_json = row.get(6).and_then(|v| v.as_str()).map(str::to_owned);

            let mut node_row = NodeRow {
                id: id.clone(),
                kind,
                name,
                path: path_col,
                file_path,
                props: parse_props_map(props_json),
            };
            let key = if match_by_signature {
                let base = node_signature_base(&node_row);
                let count = sig_counts.entry(base.clone()).or_insert(0);
                *count += 1;
                if *count == 1 {
                    base
                } else {
                    format!("{base}#{}", *count)
                }
            } else {
                id.clone()
            };
            nid_to_info.insert(nid, (key.clone(), kind));
            if layers_1_3 && !is_layer_1_to_3_kind(kind) {
                continue;
            }
            node_row.id = key.clone();
            nodes.insert(key, node_row);
        }
    }

    let mut edges: BTreeSet<EdgeKey> = BTreeSet::new();
    {
        let res = store
            .execute_sql(
                "SELECT from_id, to_id, kind, json(properties) FROM edges",
                &empty_params,
            )
            .map_err(|e| format!("Failed to query edges in '{}': {e}", path.display()))?;

        for row in res.rows {
            let from_nid = row.first().and_then(|v| v.as_i64()).unwrap_or_default();
            let to_nid = row.get(1).and_then(|v| v.as_i64()).unwrap_or_default();
            let kind = row.get(2).and_then(|v| v.as_i64()).unwrap_or_default() as i32;
            let props_json = row.get(3).and_then(|v| v.as_str()).map(str::to_owned);

            let (Some((from_id, from_kind)), Some((to_id, to_kind))) =
                (nid_to_info.get(&from_nid), nid_to_info.get(&to_nid))
            else {
                continue;
            };
            if layers_1_3 && (!is_layer_1_to_3_kind(*from_kind) || !is_layer_1_to_3_kind(*to_kind))
            {
                continue;
            }
            let props_map = parse_props_map(props_json);
            let props_canonical = if props_map.is_empty() {
                "{}".to_owned()
            } else {
                serde_json::to_string(&canonicalize_json(&Value::Object(props_map)))
                    .unwrap_or_else(|_| "{}".to_owned())
            };
            edges.insert(EdgeKey {
                from_id: from_id.clone(),
                to_id: to_id.clone(),
                kind,
                props_canonical,
            });
        }
    }

    Ok((nodes, edges))
}

fn compare_databases(args: &Args) -> Result<DiffReport, String> {
    let (n1, e1) = load_db(&args.db1, args.layers_1_3, args.match_by_signature)?;
    let (n2, e2) = load_db(&args.db2, args.layers_1_3, args.match_by_signature)?;

    let mut all_kinds: BTreeSet<i32> = BTreeSet::new();
    for v in n1.values() {
        all_kinds.insert(v.kind);
    }
    for v in n2.values() {
        all_kinds.insert(v.kind);
    }

    let mut node_diffs = Vec::new();
    let mut exact = true;

    for kind in all_kinds {
        let m1: BTreeMap<&str, &NodeRow> = n1
            .values()
            .filter(|v| v.kind == kind)
            .map(|v| (v.id.as_str(), v))
            .collect();
        let m2: BTreeMap<&str, &NodeRow> = n2
            .values()
            .filter(|v| v.kind == kind)
            .map(|v| (v.id.as_str(), v))
            .collect();

        let mut only1 = Vec::new();
        let mut only2 = Vec::new();
        let mut field_diffs: BTreeMap<String, usize> = BTreeMap::new();
        let mut prop_diffs: BTreeMap<String, usize> = BTreeMap::new();
        let mut field_diff_sample = Vec::new();
        let mut prop_diff_sample = Vec::new();

        for (&id, &a) in &m1 {
            if let Some(&b) = m2.get(id) {
                for (fname, va, vb) in [
                    ("name", &a.name, &b.name),
                    ("path", &a.path, &b.path),
                    ("file_path", &a.file_path, &b.file_path),
                ] {
                    if va != vb {
                        *field_diffs.entry(fname.to_owned()).or_insert(0) += 1;
                        if field_diff_sample.len() < args.sample {
                            field_diff_sample.push(serde_json::json!({
                                "id": id,
                                "field": fname,
                                "db1": va,
                                "db2": vb,
                            }));
                        }
                    }
                }
                let keys: BTreeSet<&str> = a
                    .props
                    .keys()
                    .chain(b.props.keys())
                    .map(String::as_str)
                    .collect();
                for k in keys {
                    if !args.include_indexed_at
                        && kind == NodeKind::Workspace.id()
                        && k == "indexed_at"
                    {
                        continue;
                    }
                    let va = a.props.get(k);
                    let vb = b.props.get(k);
                    if va != vb {
                        *prop_diffs.entry(k.to_owned()).or_insert(0) += 1;
                        if prop_diff_sample.len() < args.sample {
                            prop_diff_sample.push(serde_json::json!({
                                "id": id,
                                "key": k,
                                "db1": va.cloned().unwrap_or(Value::Null),
                                "db2": vb.cloned().unwrap_or(Value::Null),
                            }));
                        }
                    }
                }
            } else {
                only1.push(id.to_owned());
            }
        }
        for &id in m2.keys() {
            if !m1.contains_key(id) {
                only2.push(id.to_owned());
            }
        }

        if !only1.is_empty()
            || !only2.is_empty()
            || !field_diffs.is_empty()
            || !prop_diffs.is_empty()
        {
            exact = false;
        }

        node_diffs.push(KindDiffReport {
            kind: node_kind_label(kind),
            db1_count: m1.len(),
            db2_count: m2.len(),
            only_in_db1: only1.len(),
            only_in_db2: only2.len(),
            field_diffs,
            prop_diffs,
            only_in_db1_sample: only1.into_iter().take(args.sample).collect(),
            only_in_db2_sample: only2.into_iter().take(args.sample).collect(),
            field_diff_sample,
            prop_diff_sample,
        });
    }

    let mut all_rel_kinds: BTreeSet<i32> = BTreeSet::new();
    for e in &e1 {
        all_rel_kinds.insert(e.kind);
    }
    for e in &e2 {
        all_rel_kinds.insert(e.kind);
    }

    let mut edge_diffs = Vec::new();
    for rk in all_rel_kinds {
        let s1: BTreeSet<&EdgeKey> = e1.iter().filter(|e| e.kind == rk).collect();
        let s2: BTreeSet<&EdgeKey> = e2.iter().filter(|e| e.kind == rk).collect();
        let o1: Vec<String> = s1
            .difference(&s2)
            .map(|e| format!("{} -> {} ({})", e.from_id, e.to_id, e.props_canonical))
            .collect();
        let o2: Vec<String> = s2
            .difference(&s1)
            .map(|e| format!("{} -> {} ({})", e.from_id, e.to_id, e.props_canonical))
            .collect();
        if !o1.is_empty() || !o2.is_empty() {
            exact = false;
            edge_diffs.push(EdgeKindDiffReport {
                rel_kind: rel_kind_label(rk),
                db1_count: s1.len(),
                db2_count: s2.len(),
                only_in_db1: o1.len(),
                only_in_db2: o2.len(),
                only_in_db1_sample: o1.into_iter().take(args.sample).collect(),
                only_in_db2_sample: o2.into_iter().take(args.sample).collect(),
            });
        }
    }

    Ok(DiffReport {
        exact_match: exact,
        db1: args.db1.display().to_string(),
        db2: args.db2.display().to_string(),
        db1_nodes: n1.len(),
        db2_nodes: n2.len(),
        db1_edges: e1.len(),
        db2_edges: e2.len(),
        node_diffs,
        edge_diffs,
    })
}

fn print_text_report(r: &DiffReport) {
    println!(
        "ce-diff: {} vs {}",
        r.db1, r.db2
    );
    println!(
        "Status:  {}  (nodes: {} vs {}, edges: {} vs {})",
        if r.exact_match { "EXACT MATCH" } else { "DIFF" },
        r.db1_nodes,
        r.db2_nodes,
        r.db1_edges,
        r.db2_edges
    );
    println!("\nNodes by kind:");
    for k in &r.node_diffs {
        let ok = k.only_in_db1 == 0
            && k.only_in_db2 == 0
            && k.field_diffs.is_empty()
            && k.prop_diffs.is_empty();
        println!(
            "  {:18} {:6} / {:<6} | o1={:<5} o2={:<5} | {}",
            k.kind,
            k.db1_count,
            k.db2_count,
            k.only_in_db1,
            k.only_in_db2,
            if ok {
                "EXACT".to_owned()
            } else {
                format!("fdiff={:?} pdiff={:?}", k.field_diffs, k.prop_diffs)
            }
        );
        if !k.only_in_db1_sample.is_empty() {
            println!("    only_in_db1: {:?}", k.only_in_db1_sample);
        }
        if !k.only_in_db2_sample.is_empty() {
            println!("    only_in_db2: {:?}", k.only_in_db2_sample);
        }
        if !k.field_diff_sample.is_empty() {
            println!("    field_diffs: {:?}", k.field_diff_sample);
        }
        if !k.prop_diff_sample.is_empty() {
            println!("    prop_diffs : {:?}", k.prop_diff_sample);
        }
    }
    if !r.edge_diffs.is_empty() {
        println!("\nEdge diffs by relationship kind:");
        for e in &r.edge_diffs {
            println!(
                "  {:18} {:6} / {:<6} | o1={:<5} o2={:<5}",
                e.rel_kind, e.db1_count, e.db2_count, e.only_in_db1, e.only_in_db2
            );
            if !e.only_in_db1_sample.is_empty() {
                println!("    only_in_db1: {:?}", e.only_in_db1_sample);
            }
            if !e.only_in_db2_sample.is_empty() {
                println!("    only_in_db2: {:?}", e.only_in_db2_sample);
            }
        }
    }
}

fn main() -> ExitCode {
    let args = Args::parse();
    match compare_databases(&args) {
        Ok(report) => {
            if args.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".to_owned())
                );
            } else {
                print_text_report(&report);
            }
            if report.exact_match {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::from(2)
        }
    }
}
