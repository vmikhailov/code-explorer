mod template;
use template::*;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::time::Instant;

use ce_ontology::NodeKind;
use ce_storage::GraphStore;
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::{Map, Value};

use crate::error::GateResult;
use crate::fingerprint::GateFingerprintGenerator;
use crate::models::{
    GateCategory, GateCheckReport, GateCheckResult, GateCheckStatus, GateViolation,
    InvariantDimension, InvariantScope, SemanticGate,
};
use crate::ratchet::RatchetService;
use crate::repository::FileGateRepository;

/// Executes Semantic Invariant Gates (SIG) against a `GraphStore` (`graph.db`).
pub struct GateExecutionEngine<'a> {
    store: &'a GraphStore,
    repo: FileGateRepository,
}

impl<'a> GateExecutionEngine<'a> {
    pub fn new(store: &'a GraphStore, workspace_root: impl AsRef<Path>) -> Self {
        Self {
            store,
            repo: FileGateRepository::new(workspace_root),
        }
    }

    pub fn with_repository(store: &'a GraphStore, repo: FileGateRepository) -> Self {
        Self { store, repo }
    }

    pub fn repository(&self) -> &FileGateRepository {
        &self.repo
    }

    /// Loads all workspace gates from `<workspace_root>/.ce/gates/` and evaluates them
    /// read-only against `store`, applying monotonic ratchet baselines.
    pub fn check_all(
        store: &'a GraphStore,
        workspace_root: impl AsRef<Path>,
    ) -> GateResult<GateCheckReport> {
        Self::new(store, workspace_root).check_suite(None, None)
    }

    /// Loads workspace gates matching `filter` and evaluates them read-only against `store`.
    pub fn check_all_filtered(
        store: &'a GraphStore,
        workspace_root: impl AsRef<Path>,
        filter: &GateFilter,
    ) -> GateResult<GateCheckReport> {
        Self::new(store, workspace_root).check_suite(None, Some(filter))
    }

    /// Evaluates a single Semantic Invariant Gate against `self.store`.
    pub fn check_gate(&self, gate: &SemanticGate) -> GateCheckResult {
        let start = Instant::now();

        let mut params: BTreeMap<String, Value> = BTreeMap::new();
        for (k, v) in &gate.parameters {
            params.insert(k.clone(), Value::String(v.clone()));
        }

        let query_res = match self.store.execute_cypher(&gate.query, &params) {
            Ok(res) => res,
            Err(err) => {
                return GateCheckResult {
                    gate: gate.clone(),
                    status: GateCheckStatus::Error,
                    violations: Vec::new(),
                    new_violations: Vec::new(),
                    tolerated_violations: Vec::new(),
                    baseline_count: 0,
                    duration_ms: start.elapsed().as_millis() as u64,
                    error_message: Some(err.to_string()),
                };
            }
        };

        let violations = parse_violations(
            &gate.id,
            &query_res.columns,
            &query_res.rows,
            gate.message.as_deref(),
            gate.target.as_deref(),
        );

        let baseline = self.repo.load_baseline(gate).ok().flatten();
        let eval = RatchetService::evaluate(gate, &violations, baseline.as_ref());

        GateCheckResult {
            gate: gate.clone(),
            status: eval.status,
            violations,
            new_violations: eval.new_violations,
            tolerated_violations: eval.tolerated_violations,
            baseline_count: eval.baseline_count,
            duration_ms: start.elapsed().as_millis() as u64,
            error_message: None,
        }
    }

    /// Evaluates a suite of gates (or all workspace gates if `gates` is `None`), optionally filtered.
    pub fn check_suite(
        &self,
        gates: Option<&[SemanticGate]>,
        filter: Option<&GateFilter>,
    ) -> GateResult<GateCheckReport> {
        let start = Instant::now();
        let owned_gates;
        let slice: &[SemanticGate] = match gates {
            Some(g) => g,
            None => {
                owned_gates = self.repo.get_all_gates()?;
                &owned_gates
            }
        };

        let matching: Vec<&SemanticGate> = slice
            .iter()
            .filter(|gate| filter.is_none_or(|f| f.matches(gate)))
            .collect();

        let results = if matching.len() > 1
            && let Some(db_path) = self.store.db_path()
        {
            let workers = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4)
                .clamp(1, 8)
                .min(matching.len());

            if workers > 1 {
                use std::sync::Mutex;
                use std::sync::atomic::{AtomicUsize, Ordering};

                let next_idx = AtomicUsize::new(0);
                let slots: Vec<Mutex<Option<GateCheckResult>>> =
                    (0..matching.len()).map(|_| Mutex::new(None)).collect();

                std::thread::scope(|s| {
                    for _ in 0..workers {
                        let matching_ref = &matching;
                        let next_ref = &next_idx;
                        let slots_ref = &slots;
                        let repo = self.repo.clone();
                        let fallback_store = self.store;
                        s.spawn(move || {
                            let local_store = GraphStore::open_read_only(db_path).ok();
                            let store_ref = local_store.as_ref().unwrap_or(fallback_store);
                            let worker_engine = GateExecutionEngine::with_repository(store_ref, repo);
                            loop {
                                let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                                if idx >= matching_ref.len() {
                                    break;
                                }
                                let res = worker_engine.check_gate(matching_ref[idx]);
                                if let Ok(mut guard) = slots_ref[idx].lock() {
                                    *guard = Some(res);
                                }
                            }
                        });
                    }
                });

                slots
                    .into_iter()
                    .filter_map(|m| m.into_inner().ok().flatten())
                    .collect()
            } else {
                matching.iter().map(|g| self.check_gate(g)).collect()
            }
        } else {
            matching.iter().map(|g| self.check_gate(g)).collect()
        };

        Ok(GateCheckReport::from_results(results, start.elapsed()))
    }
}

/// Optional filter criteria when running a suite of Semantic Invariant Gates.
#[derive(Debug, Clone, Default)]
pub struct GateFilter {
    pub scope: Option<InvariantScope>,
    pub dimension: Option<InvariantDimension>,
    pub category: Option<GateCategory>,
    pub platform: Option<String>,
}

impl GateFilter {
    pub fn matches(&self, gate: &SemanticGate) -> bool {
        if let Some(scope) = self.scope
            && gate.scope != scope {
                return false;
            }
        if let Some(dim) = self.dimension
            && gate.dimension != dim {
                return false;
            }
        if let Some(cat) = self.category
            && gate.category != cat {
                return false;
            }
        if let Some(ref plat) = self.platform {
            let trimmed = plat.trim();
            if !trimmed.is_empty() && !gate.platform.eq_ignore_ascii_case(trimmed) {
                return false;
            }
        }
        true
    }
}

struct GraphNodeRef<'a> {
    prop_name: &'a str,
    id: Option<String>,
    kind: NodeKind,
    obj: &'a Map<String, Value>,
    properties: &'a Map<String, Value>,
}

impl<'a> GraphNodeRef<'a> {
    /// Extracts a string property from `properties`, falling back to top-level node object fields
    /// (for promoted SQLite columns) and [`ce_ontology::Urn`] parsing.
    fn get_string(&self, keys: &[&str]) -> Option<String> {
        let parsed_urn = self
            .id
            .as_deref()
            .and_then(ce_ontology::Urn::try_parse)
            .filter(|u| u.has_declaring_file_path())
            .or_else(|| {
                get_map_value_ci(self.properties, "symbol")
                    .and_then(Value::as_str)
                    .and_then(ce_ontology::Urn::try_parse)
                    .filter(|u| u.has_declaring_file_path())
            });

        for &k in keys {
            if let Some(v) = get_map_value_ci(self.properties, k)
                && let Some(s) = value_to_scalar_string(v)
            {
                return Some(s);
            }
            if let Some(v) = get_map_value_ci(self.obj, k)
                && let Some(s) = value_to_scalar_string(v)
            {
                return Some(s);
            }
            if let Some(urn) = parsed_urn {
                if k.eq_ignore_ascii_case("file_path")
                    || k.eq_ignore_ascii_case("path")
                    || k.eq_ignore_ascii_case("filePath")
                {
                    if let Some(path) = urn.declaring_file_path() {
                        return Some(path);
                    }
                } else if (k.eq_ignore_ascii_case("name") || k.eq_ignore_ascii_case("full_name"))
                    && urn.is_symbol()
                    && let Some(raw_sym) = urn.name
                {
                    let sym_name = strip_overload_suffix(raw_sym);
                    if !sym_name.is_empty() {
                        return Some(sym_name.to_owned());
                    }
                }
            }
        }
        None
    }
}

/// Strips trailing overload disambiguation suffix (`#2`, `#3`, ...) from symbol names.
fn strip_overload_suffix(raw_sym: &str) -> &str {
    match raw_sym.rsplit_once('#') {
        Some((base, suffix))
            if !base.is_empty()
                && !suffix.is_empty()
                && suffix.bytes().all(|b| b.is_ascii_digit()) =>
        {
            base
        }
        _ => raw_sym,
    }
}

struct GraphEdgeRef<'a> {
    prop_name: &'a str,
    from_id: Option<String>,
    to_id: Option<String>,
    rel_type: Option<String>,
    properties: &'a Map<String, Value>,
}

const COL_FILE_KEYS: &[&str] = &["file", "filePath", "path"];
const COL_LINE_KEYS: &[&str] = &["line", "startLine", "row", "startRow"];
const COL_COLUMN_KEYS: &[&str] = &["column", "col", "startCol", "startColumn", "char"];
const COL_SYMBOL_KEYS: &[&str] = &["symbol", "name", "source"];
const COL_TARGET_KEYS: &[&str] = &[
    "target",
    "destination",
    "illegal_dependency",
    "dependency",
    "blocking_target",
    "callee",
];
const COL_MESSAGE_KEYS: &[&str] = &["message", "description", "details"];
const NODE_FILE_PROPS: &[&str] = &["file_path", "path", "filePath"];
const NODE_LINE_PROPS: &[&str] = &["start_line", "startLine", "line", "line_number", "row"];
const NODE_COL_PROPS: &[&str] = &["start_col", "startCol", "column", "col", "char"];
const NODE_SYMBOL_PROPS: &[&str] = &["name", "exception_type", "symbol", "id"];
const NODE_TARGET_PROPS: &[&str] = &["name", "full_name", "symbol", "path", "id"];
const LIT_LINE_PROPS: &[&str] = &["line", "start_line"];
const LIT_COL_PROPS: &[&str] = &["column", "col", "start_col"];
const LIT_TARGET_PROPS: &[&str] = &["callee", "value", "name"];
const FILE_NODE_PROPS: &[&str] = &["path", "file_path", "name"];
const FALLBACK_FILE_PROPS: &[&str] = &["symbol", "name"];

struct RowResolvedFields {
    file: Option<String>,
    line: i32,
    column: i32,
    symbol: Option<String>,
    target: Option<String>,
    node_id: Option<String>,
    target_node_id: Option<String>,
}

/// Parses Cypher query rows into line-shift-immune `GateViolation` records.
pub fn parse_violations(
    gate_id: &str,
    columns: &[String],
    rows: &[Vec<Value>],
    message_template: Option<&str>,
    target_template: Option<&str>,
) -> Vec<GateViolation> {
    if rows.is_empty() {
        return Vec::new();
    }

    let mut violations = Vec::with_capacity(rows.len());
    let mut occurrence_counts: FxHashMap<String, usize> = FxHashMap::default();
    let mut seen_exact_locations: FxHashSet<String> = FxHashSet::default();

    for row in rows {
        let explicit_line = extract_row_int(columns, row, COL_LINE_KEYS);
        let explicit_column = extract_row_int(columns, row, COL_COLUMN_KEYS);
        let message = extract_row_string(columns, row, COL_MESSAGE_KEYS);
        let mut resolved = RowResolvedFields {
            file: extract_row_string(columns, row, COL_FILE_KEYS),
            line: explicit_line,
            column: explicit_column,
            symbol: extract_row_string(columns, row, COL_SYMBOL_KEYS),
            target: extract_row_string(columns, row, COL_TARGET_KEYS),
            node_id: None,
            target_node_id: None,
        };

        let mut graph_nodes: Vec<GraphNodeRef<'_>> = Vec::new();
        let mut graph_edges: Vec<GraphEdgeRef<'_>> = Vec::new();
        let col_count = columns.len().min(row.len());
        for i in 0..col_count {
            let prop_name = columns[i].as_str();
            let prop_val = &row[i];
            if let Some(edge) = try_get_graph_relationship(prop_name, prop_val) {
                graph_edges.push(edge);
            } else if let Some(node) = try_get_graph_node(prop_name, prop_val) {
                graph_nodes.push(node);
            }
        }

        if !graph_nodes.is_empty() {
            backfill_row_from_graph_roles(
                &mut resolved,
                explicit_line,
                explicit_column,
                &graph_nodes,
                &graph_edges,
            );
        }

        let mut call_site_locations: Vec<(i32, i32)> = Vec::new();
        if !graph_edges.is_empty() && explicit_line == 0 {
            let rel_edge = select_primary_relationship_edge(&graph_edges);
            if does_edge_belong_to_source_location(
                rel_edge.from_id.as_deref(),
                resolved.node_id.as_deref(),
                resolved.file.as_deref(),
                &graph_nodes,
            ) {
                extract_edge_call_sites(rel_edge.properties, &mut call_site_locations);
            }
        }

        if call_site_locations.is_empty() {
            call_site_locations.push((resolved.line, resolved.column));
        }

        for &(site_line, site_col) in &call_site_locations {
            let resolved_target = match target_template.map(str::trim).filter(|s| !s.is_empty()) {
                Some(tmpl) => Some(interpolate_template(
                    tmpl,
                    columns,
                    row,
                    &graph_nodes,
                    &graph_edges,
                    resolved.file.as_deref(),
                    site_line,
                    site_col,
                    resolved.symbol.as_deref(),
                    resolved.target.as_deref(),
                )),
                None => resolved.target.clone(),
            };

            let resolved_message = match message_template.map(str::trim).filter(|s| !s.is_empty()) {
                Some(tmpl) => interpolate_template(
                    tmpl,
                    columns,
                    row,
                    &graph_nodes,
                    &graph_edges,
                    resolved.file.as_deref(),
                    site_line,
                    site_col,
                    resolved.symbol.as_deref(),
                    resolved_target.as_deref(),
                ),
                None => match message.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    Some(m) => m.to_owned(),
                    None => build_default_message(
                        resolved.symbol.as_deref(),
                        resolved.file.as_deref(),
                        resolved_target.as_deref(),
                    ),
                },
            };

            let norm_file = GateFingerprintGenerator::normalize_file_path(resolved.file.as_deref());
            let sym_trimmed = resolved.symbol.as_deref().unwrap_or_default().trim();
            let tgt_trimmed = resolved_target.as_deref().unwrap_or_default().trim();
            let msg_trimmed = resolved_message.trim();

            let exact_key = build_exact_location_key(
                &norm_file,
                site_line,
                site_col,
                sym_trimmed,
                tgt_trimmed,
                msg_trimmed,
            );
            if !seen_exact_locations.insert(exact_key) {
                continue;
            }

            let tuple_key = build_tuple_key(&norm_file, sym_trimmed, tgt_trimmed);
            let occurrence = occurrence_counts
                .entry(tuple_key)
                .and_modify(|c| *c += 1)
                .or_insert(1);
            let fp = GateFingerprintGenerator::generate(
                gate_id,
                resolved.file.as_deref(),
                resolved.symbol.as_deref(),
                resolved_target.as_deref(),
                *occurrence,
            );

            violations.push(GateViolation {
                gate_id: gate_id.to_owned(),
                file: resolved.file.clone(),
                line: site_line,
                column: site_col,
                symbol: resolved.symbol.clone(),
                target: resolved_target,
                message: Some(resolved_message),
                node_id: resolved.node_id.clone(),
                target_node_id: resolved.target_node_id.clone(),
                fingerprint: fp,
            });
        }
    }

    violations
}

fn backfill_row_from_graph_roles(
    out: &mut RowResolvedFields,
    explicit_line: i32,
    explicit_column: i32,
    graph_nodes: &[GraphNodeRef<'_>],
    graph_edges: &[GraphEdgeRef<'_>],
) {
    let (src_idx, lit_idx, file_idx, tgt_idx) = resolve_row_graph_roles(graph_nodes, graph_edges);

    if let Some(si) = src_idx {
        let src = &graph_nodes[si];
        if out.file.is_none() {
            out.file = src.get_string(NODE_FILE_PROPS);
        }
        if out.line == 0 {
            out.line = extract_map_int(src.properties, NODE_LINE_PROPS);
        }
        if out.column == 0 {
            out.column = extract_map_int(src.properties, NODE_COL_PROPS);
        }
        if out.symbol.is_none() {
            out.symbol = src
                .get_string(NODE_SYMBOL_PROPS)
                .or_else(|| src.id.clone());
        }
        out.node_id = src.id.clone();
    }

    if let Some(li) = lit_idx {
        let lit = &graph_nodes[li];
        if out.file.is_none() {
            out.file = lit.get_string(NODE_FILE_PROPS);
        }
        if explicit_line == 0 {
            let lit_line = extract_map_int(lit.properties, LIT_LINE_PROPS);
            if lit_line > 0 {
                out.line = lit_line;
            }
        }
        if explicit_column == 0 {
            let lit_col = extract_map_int(lit.properties, LIT_COL_PROPS);
            if lit_col > 0 {
                out.column = lit_col;
            }
        }
    }

    if out.file.is_none()
        && let Some(fi) = file_idx
    {
        out.file = graph_nodes[fi].get_string(FILE_NODE_PROPS);
    }
    if out.file.is_none()
        && let Some(si) = src_idx
    {
        out.file = graph_nodes[si].get_string(FALLBACK_FILE_PROPS);
    }

    if let Some(ti) = tgt_idx {
        let tgt = &graph_nodes[ti];
        if out.target.is_none() {
            out.target = tgt
                .get_string(NODE_TARGET_PROPS)
                .or_else(|| tgt.id.clone());
        }
        out.target_node_id = tgt.id.clone();
    } else if let Some(li) = lit_idx
        && out.target.is_none()
    {
        let lit = &graph_nodes[li];
        out.target = lit.get_string(LIT_TARGET_PROPS);
        out.target_node_id = lit.id.clone();
    }
}

fn build_default_message(
    symbol: Option<&str>,
    file: Option<&str>,
    target: Option<&str>,
) -> String {
    if let Some(tgt) = target.filter(|s| !s.is_empty()) {
        let sym = symbol.unwrap_or("element");
        let mut s = String::with_capacity(34 + sym.len() + tgt.len());
        s.push_str("Invariant violation: ");
        s.push_str(sym);
        s.push_str(" references ");
        s.push_str(tgt);
        s
    } else {
        let who = symbol.or(file).unwrap_or("element");
        let mut s = String::with_capacity(24 + who.len());
        s.push_str("Invariant violation in ");
        s.push_str(who);
        s
    }
}

fn build_exact_location_key(
    norm_file: &str,
    line: i32,
    col: i32,
    sym: &str,
    tgt: &str,
    msg: &str,
) -> String {
    let mut key = String::with_capacity(norm_file.len() + sym.len() + tgt.len() + msg.len() + 24);
    key.push_str(norm_file);
    key.push('|');
    let _ = write!(key, "{line}|{col}");
    key.push('|');
    key.push_str(sym);
    key.push('|');
    key.push_str(tgt);
    key.push('|');
    key.push_str(msg);
    key.make_ascii_lowercase();
    key
}

fn build_tuple_key(norm_file: &str, sym: &str, tgt: &str) -> String {
    let mut key = String::with_capacity(norm_file.len() + sym.len() + tgt.len() + 4);
    key.push_str(norm_file);
    key.push('|');
    key.push_str(sym);
    key.push('|');
    key.push_str(tgt);
    key.make_ascii_lowercase();
    key
}

fn resolve_row_graph_roles(
    graph_nodes: &[GraphNodeRef<'_>],
    graph_edges: &[GraphEdgeRef<'_>],
) -> (Option<usize>, Option<usize>, Option<usize>, Option<usize>) {
    let has_non_literal = graph_nodes
        .iter()
        .any(|n| !is_literal_evidence_node(n.prop_name, n.kind));

    let primary_edge = if graph_edges.is_empty() {
        None
    } else {
        Some(select_primary_relationship_edge(graph_edges))
    };

    let mut src_idx: Option<usize> = None;
    let mut fallback_with_location: Option<usize> = None;
    let mut fallback_first: Option<usize> = None;

    if let Some(edge) = primary_edge
        && let Some(from_id) = edge.from_id.as_deref()
    {
        src_idx = graph_nodes
            .iter()
            .position(|n| n.id.as_deref() == Some(from_id));
    }

    for (i, n) in graph_nodes.iter().enumerate() {
        if has_non_literal && is_literal_evidence_node(n.prop_name, n.kind) {
            continue;
        }
        if fallback_first.is_none() {
            fallback_first = Some(i);
        }
        if src_idx.is_none() && is_source_node_role(n.prop_name, n.kind) {
            src_idx = Some(i);
            break;
        }
        if fallback_with_location.is_none()
            && (extract_map_string(n.properties, &["file_path", "path", "filePath"]).is_some()
                || extract_map_int(n.properties, &["start_line", "startLine", "line"]) > 0)
        {
            fallback_with_location = Some(i);
        }
    }

    if src_idx.is_none() {
        src_idx = fallback_with_location.or(fallback_first);
    }

    let mut lit_idx: Option<usize> = None;
    let mut file_idx: Option<usize> = None;
    let mut tgt_idx: Option<usize> = None;
    let mut first_target_candidate: Option<usize> = None;

    if let Some(edge) = primary_edge
        && let Some(to_id) = edge.to_id.as_deref()
    {
        tgt_idx = graph_nodes
            .iter()
            .enumerate()
            .find(|&(i, n)| src_idx != Some(i) && n.id.as_deref() == Some(to_id))
            .map(|(i, _)| i);
    }

    for (i, n) in graph_nodes.iter().enumerate() {
        if src_idx == Some(i) {
            continue;
        }
        if is_literal_evidence_node(n.prop_name, n.kind) {
            if lit_idx.is_none() {
                lit_idx = Some(i);
            }
            continue;
        }
        if n.kind == NodeKind::File {
            if file_idx.is_none() {
                file_idx = Some(i);
            }
            continue;
        }
        if first_target_candidate.is_none() {
            first_target_candidate = Some(i);
        }
        if tgt_idx.is_none() && is_target_node_role(n.prop_name) {
            tgt_idx = Some(i);
        }
    }

    if tgt_idx.is_none() {
        tgt_idx = first_target_candidate;
    }

    (src_idx, lit_idx, file_idx, tgt_idx)
}

fn select_primary_relationship_edge<'a>(edges: &'a [GraphEdgeRef<'a>]) -> &'a GraphEdgeRef<'a> {
    for edge in edges {
        if is_relationship_alias(edge.prop_name) {
            return edge;
        }
    }
    &edges[0]
}

fn does_edge_belong_to_source_location(
    edge_from_id: Option<&str>,
    source_node_id: Option<&str>,
    source_file: Option<&str>,
    graph_nodes: &[GraphNodeRef<'_>],
) -> bool {
    let Some(from_id) = edge_from_id.filter(|s| !s.is_empty()) else {
        return true;
    };
    if source_node_id == Some(from_id) {
        return true;
    }

    if let Some(origin) = graph_nodes
        .iter()
        .find(|n| n.id.as_deref() == Some(from_id))
        && let Some(src_file) = source_file.filter(|s| !s.is_empty()) {
            let origin_file =
                extract_map_string(origin.properties, &["file_path", "path", "filePath"]);
            let norm_origin = GateFingerprintGenerator::normalize_file_path(origin_file.as_deref());
            let norm_source = GateFingerprintGenerator::normalize_file_path(Some(src_file));
            return norm_origin.eq_ignore_ascii_case(&norm_source);
        }

    graph_nodes.len() <= 2
}

fn extract_edge_call_sites(edge_props: &Map<String, Value>, destinations: &mut Vec<(i32, i32)>) {
    if let Some(cs_elem) = get_map_value_ci(edge_props, "call_sites") {
        match cs_elem {
            Value::Array(arr) => {
                for item in arr {
                    if let Some(s) = item.as_str()
                        && let Some(pair) = try_parse_site(s) {
                            destinations.push(pair);
                        }
                }
            }
            Value::String(raw) if !raw.trim().is_empty() => {
                if let Ok(list) = serde_json::from_str::<Vec<String>>(raw) {
                    for site in list {
                        if let Some(pair) = try_parse_site(&site) {
                            destinations.push(pair);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    if destinations.is_empty() {
        let e_line = extract_map_int(edge_props, &["line", "start_line", "row"]);
        let e_col = extract_map_int(edge_props, &["column", "col", "start_col"]);
        if e_line > 0 {
            destinations.push((e_line, e_col));
        }
    }
}

fn try_parse_site(site: &str) -> Option<(i32, i32)> {
    let trimmed = site.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some((l_str, c_str)) = trimmed.split_once(':') {
        let line = l_str.parse::<i32>().ok()?;
        if line <= 0 {
            return None;
        }
        let col = c_str.parse::<i32>().ok().filter(|&c| c > 0).unwrap_or(1);
        Some((line, col))
    } else {
        let line = trimmed.parse::<i32>().ok()?;
        (line > 0).then_some((line, 1))
    }
}

const EDGE_FROM_KEYS: &[&str] = &["from", "source", "from_id"];
const EDGE_TO_KEYS: &[&str] = &["to", "target", "to_id"];
const EDGE_TYPE_KEYS: &[&str] = &["type", "kind"];

fn try_get_graph_relationship<'a>(prop_name: &'a str, val: &'a Value) -> Option<GraphEdgeRef<'a>> {
    let obj = val.as_object()?;
    let props = obj.get("properties")?.as_object()?;
    if obj.contains_key("id") {
        return None;
    }
    let from_id = extract_map_string(obj, EDGE_FROM_KEYS);
    let to_id = extract_map_string(obj, EDGE_TO_KEYS);
    if from_id.is_none() && to_id.is_none() {
        return None;
    }
    let rel_type = extract_map_string(obj, EDGE_TYPE_KEYS);
    Some(GraphEdgeRef {
        prop_name,
        from_id,
        to_id,
        rel_type,
        properties: props,
    })
}

fn try_get_graph_node<'a>(prop_name: &'a str, val: &'a Value) -> Option<GraphNodeRef<'a>> {
    let obj = val.as_object()?;
    let props = obj.get("properties")?.as_object()?;
    if obj.contains_key("from") || obj.contains_key("to") {
        return None;
    }
    let id = obj
        .get("id")
        .or_else(|| obj.get("nid"))
        .and_then(value_to_scalar_string);
    let kind = obj
        .get("kind")
        .and_then(|v| match v {
            Value::Number(n) => n.as_i64().and_then(|id| NodeKind::from_id(id as i32)),
            Value::String(s) => NodeKind::from_label(s),
            _ => None,
        })
        .unwrap_or(NodeKind::Unspecified);
    Some(GraphNodeRef {
        prop_name,
        id,
        kind,
        obj,
        properties: props,
    })
}

#[cfg(test)]
mod urn_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn graph_node_ref_uses_urn_and_strips_overload_suffix() {
        let val = json!({
            "id": "ws:sym:src/Calc.cs:Function:Add#2",
            "kind": "Function",
            "properties": {}
        });
        let node = try_get_graph_node("fn", &val).expect("graph node");
        assert_eq!(
            node.get_string(&["file_path", "path"]).as_deref(),
            Some("src/Calc.cs")
        );
        assert_eq!(node.get_string(&["name"]).as_deref(), Some("Add"));

        let win_val = json!({
            "id": "ws:sym:C:/Work/Calc.cs:Function:Compute#14",
            "kind": "Function",
            "properties": {}
        });
        let win_node = try_get_graph_node("fn", &win_val).expect("win graph node");
        assert_eq!(
            win_node.get_string(&["file_path"]).as_deref(),
            Some("C:/Work/Calc.cs")
        );
        assert_eq!(win_node.get_string(&["name"]).as_deref(), Some("Compute"));
    }

    #[test]
    fn clean_file_path_parses_urns_and_ast_qualifiers() {
        assert_eq!(
            GateViolation::clean_file_path(Some("ws:sym:src/Foo.cs:Function:Bar#2")).as_ref(),
            "src/Foo.cs"
        );
        assert_eq!(
            GateViolation::clean_file_path(Some("ws:file:src\\Bar.cs")).as_ref(),
            "src/Bar.cs"
        );
        assert_eq!(
            GateViolation::clean_file_path(Some("src/Baz.cs:Function:Run")).as_ref(),
            "src/Baz.cs"
        );
    }
}

