//! Layer 5 cross-file `ConstantRegistry` (ported from C# `ConstantRegistry` + `SemanticArgumentPropagator`).
//!
//! Indexes string-valued `Member` nodes (`const`, `static readonly`, class fields, enum/object constants)
//! across the workspace and folds constant identifiers, member accesses (`Routes.Users`, `this.sql`),
//! string concatenations (`BASE + "/users"`), and `${CONST}/path` interpolations inside `CallSliceSignal`s
//! and `ServiceCall` URLs.

use ce_ontology::{NodeKind, ParameterNature, RelationshipKind};
use ce_parsers_shared::{CallSliceSignal, ExtractedEdge, ExtractedNode, extract_sql_table_ops, ids};
use rustc_hash::{FxHashMap, FxHashSet};

pub(crate) struct ConstantRegistry<'a> {
    by_file_and_name: FxHashMap<(&'a str, &'a str), Vec<(u32, &'a str)>>,
    by_qualified: FxHashMap<&'a str, &'a str>,
    by_global_const: FxHashMap<&'a str, Option<&'a str>>,
}

impl<'a> ConstantRegistry<'a> {
    pub(crate) fn build(nodes: &'a [ExtractedNode]) -> Self {
        let mut by_file_and_name: FxHashMap<(&'a str, &'a str), Vec<(u32, &'a str)>> =
            FxHashMap::default();
        let mut by_qualified: FxHashMap<&'a str, &'a str> = FxHashMap::default();
        let mut by_global_const: FxHashMap<&'a str, Option<&'a str>> = FxHashMap::default();

        for n in nodes {
            if n.kind != NodeKind::Member || n.name.is_empty() {
                continue;
            }
            let Some(val) = n
                .prop("value")
                .or_else(|| n.prop("initializer"))
                .and_then(|v| v.as_str())
                .map(trim_quotes)
                .filter(|s| !s.is_empty() && s.len() <= 4096)
            else {
                continue;
            };

            let fp = n.file_path.as_deref().or(n.path.as_deref()).unwrap_or("");
            let line_start = n
                .prop("line_start")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as u32;
            if !fp.is_empty() {
                by_file_and_name
                    .entry((fp, n.name.as_str()))
                    .or_default()
                    .push((line_start, val));
            }
            if let Some(sym) = n.prop("symbol").and_then(|v| v.as_str())
                && sym.contains('.')
            {
                by_qualified.entry(sym).or_insert(val);
            }
            if is_global_const_candidate(&n.name, n) {
                by_global_const
                    .entry(n.name.as_str())
                    .and_modify(|slot| {
                        if *slot != Some(val) {
                            *slot = None;
                        }
                    })
                    .or_insert(Some(val));
            }
        }

        for list in by_file_and_name.values_mut() {
            list.sort_unstable_by_key(|(line, _)| *line);
        }

        Self {
            by_file_and_name,
            by_qualified,
            by_global_const,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.by_file_and_name.is_empty()
            && self.by_qualified.is_empty()
            && self.by_global_const.is_empty()
    }

    pub(crate) fn resolve_expr_at_line(
        &self,
        raw_expr: &str,
        file_path: &str,
        call_line: u32,
    ) -> Option<String> {
        let trimmed = raw_expr.trim();
        if trimmed.is_empty() {
            return None;
        }
        if is_plain_string_literal(trimmed) {
            let unquoted = trim_quotes(trimmed);
            if is_route_dictionary_key_token(unquoted)
                && let Some(v) = self.lookup_atom_at_line(unquoted, file_path, call_line)
                && v.starts_with('/')
            {
                return Some(v.to_owned());
            }
            return None;
        }
        if is_route_dictionary_key_token(trimmed)
            && let Some(v) = self.lookup_atom_at_line(trimmed, file_path, call_line)
            && v.starts_with('/')
        {
            return Some(v.to_owned());
        }

        // Template string with `${...}` interpolation
        if trimmed.starts_with('`') && trimmed.ends_with('`') && trimmed.contains("${") {
            return self.fold_template(&trimmed[1..trimmed.len() - 1], file_path, call_line);
        }
        if trimmed.contains("${")
            && !trimmed.starts_with('`')
            && let Some(folded) = self.fold_template(trimmed, file_path, call_line)
        {
            return Some(folded);
        }

        // Binary `+` concatenation (`BASE_URL + '/api/users'`)
        if trimmed.contains('+') && !trimmed.contains('(') {
            let mut out = String::new();
            let mut any_resolved = false;
            for part in trimmed.split('+') {
                let p = part.trim();
                if is_plain_string_literal(p) {
                    out.push_str(trim_quotes(p));
                } else {
                    let v = self.lookup_atom_at_line(p, file_path, call_line)?;
                    out.push_str(v);
                    any_resolved = true;
                }
            }
            return any_resolved.then_some(out);
        }

        self.lookup_atom_at_line(trimmed, file_path, call_line)
            .map(str::to_owned)
    }

    fn fold_template(&self, inner: &str, file_path: &str, call_line: u32) -> Option<String> {
        let mut out = String::with_capacity(inner.len());
        let mut rest = inner;
        let mut any_resolved = false;
        while let Some(open) = rest.find("${") {
            out.push_str(&rest[..open]);
            let after_open = &rest[open + 2..];
            let close = after_open.find('}')?;
            let expr = after_open[..close].trim();
            if let Some(val) = self.lookup_atom_at_line(expr, file_path, call_line) {
                out.push_str(val);
                any_resolved = true;
            } else {
                out.push_str("${");
                out.push_str(expr);
                out.push('}');
            }
            rest = &after_open[close + 1..];
        }
        out.push_str(rest);
        any_resolved.then_some(out)
    }

    fn lookup_atom_at_line(&self, atom: &str, file_path: &str, call_line: u32) -> Option<&'a str> {
        let clean = atom
            .strip_prefix("this.")
            .or_else(|| atom.strip_prefix("self."))
            .or_else(|| atom.strip_prefix("Self::"))
            .unwrap_or(atom)
            .trim();
        if clean.is_empty() {
            return None;
        }
        if !file_path.is_empty()
            && let Some(entries) = self.by_file_and_name.get(&(file_path, clean))
            && !entries.is_empty()
        {
            if call_line > 0
                && let Some((_, v)) = entries.iter().rev().find(|(ln, _)| *ln <= call_line)
            {
                return Some(*v);
            }
            return Some(entries[0].1);
        }
        if let Some(&v) = self.by_qualified.get(clean) {
            return Some(v);
        }
        if let Some(&Some(v)) = self.by_global_const.get(clean) {
            return Some(v);
        }
        None
    }
}

const SYMBOLIC_HTTP_EXT_PREFIX: &str = "ws:es:http-symbol:";

/// Folds constant URLs on `ExternalService` / `ServiceCall` edges and `CallSliceSignal`s,
/// prunes unresolved symbolic `http-symbol:*` placeholder edges/nodes, and materializes SQL
/// `ReadsFrom` / `WritesTo` table lineage from constant-folded SQL queries.
pub(crate) fn fold_workspace_constants(
    nodes: &mut Vec<ExtractedNode>,
    edges: &mut Vec<ExtractedEdge>,
    call_slices: &mut [CallSliceSignal],
) {
    let mut folded_symbol_names: FxHashMap<String, String> = FxHashMap::default();
    let resolved_slices: Vec<(usize, String)> = {
        let reg = ConstantRegistry::build(nodes);
        if !reg.is_empty() {
            fold_service_call_edges(&reg, nodes, edges, &mut folded_symbol_names);
            call_slices
                .iter()
                .enumerate()
                .filter_map(|(i, s)| {
                    reg.resolve_expr_at_line(&s.raw_expr, &s.file_path, s.line)
                        .map(|v| (i, v))
                })
                .collect()
        } else {
            Vec::new()
        }
    };

    prune_unresolved_symbolic_http_calls(nodes, edges, &folded_symbol_names);

    if resolved_slices.is_empty() {
        return;
    }

    let mut seen_tables: FxHashSet<String> = nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Table)
        .map(|n| n.id.clone())
        .collect();
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();

    for (idx, folded) in resolved_slices {
        let s = &mut call_slices[idx];
        if s.nature == Some(ParameterNature::SqlQuery) && !s.is_test {
            for op in extract_sql_table_ops(&folded) {
                let tid = ids::table_id(&op.table_name);
                if seen_tables.insert(tid.clone()) {
                    nodes.push(
                        ExtractedNode::new(&tid, NodeKind::Table, &op.table_name)
                            .with_path(&s.file_path)
                            .with_file_path(&s.file_path),
                    );
                }
                let rel = if op.is_write {
                    RelationshipKind::WritesTo
                } else {
                    RelationshipKind::ReadsFrom
                };
                if seen_edges.insert((s.caller_id.clone(), tid.clone(), rel)) {
                    edges.push(ExtractedEdge::new(&s.caller_id, &tid, rel));
                }
            }
        }
        s.raw_expr = folded;
    }
}

fn fold_service_call_edges(
    reg: &ConstantRegistry<'_>,
    nodes: &[ExtractedNode],
    edges: &mut [ExtractedEdge],
    folded_symbol_names: &mut FxHashMap<String, String>,
) {
    let mut file_by_node: FxHashMap<&str, &str> = FxHashMap::default();
    for n in nodes {
        if let Some(fp) = n.file_path.as_deref().or(n.path.as_deref()) {
            file_by_node.insert(n.id.as_str(), fp);
        }
    }
    for e in edges.iter_mut() {
        if e.kind == RelationshipKind::ServiceCall {
            let fp = file_by_node.get(e.from_id.as_str()).copied().unwrap_or("");
            let call_line = e
                .properties
                .iter()
                .find(|(k, _)| k == "line")
                .and_then(|(_, v)| v.as_u64())
                .unwrap_or(0) as u32;
            if let Some((_, val)) = e.properties.iter_mut().find(|(k, _)| k == "url")
                && let Some(raw_u) = val.as_str()
                && let Some(folded) = reg.resolve_expr_at_line(raw_u, fp, call_line)
            {
                if e.to_id.starts_with(SYMBOLIC_HTTP_EXT_PREFIX) && folded.contains('/') {
                    folded_symbol_names
                        .entry(e.to_id.clone())
                        .or_insert_with(|| format!("http-route:{folded}"));
                }
                *val = serde_json::Value::String(folded);
            }
        }
    }
}

fn prune_unresolved_symbolic_http_calls(
    nodes: &mut Vec<ExtractedNode>,
    edges: &mut Vec<ExtractedEdge>,
    folded_symbol_names: &FxHashMap<String, String>,
) {
    let mut active_symbol_ext_ids: FxHashSet<String> = FxHashSet::default();
    edges.retain(|e| {
        if e.kind == RelationshipKind::ServiceCall && e.to_id.starts_with(SYMBOLIC_HTTP_EXT_PREFIX) {
            let has_resolved_path = e
                .properties
                .iter()
                .find(|(k, _)| k == "url")
                .and_then(|(_, v)| v.as_str())
                .is_some_and(|u| u.contains('/'));
            if has_resolved_path {
                active_symbol_ext_ids.insert(e.to_id.clone());
            }
            return has_resolved_path;
        }
        true
    });
    nodes.retain_mut(|n| {
        if n.kind == NodeKind::ExternalService && n.id.starts_with(SYMBOLIC_HTTP_EXT_PREFIX) {
            if !active_symbol_ext_ids.contains(&n.id) {
                return false;
            }
            if let Some(new_name) = folded_symbol_names.get(&n.id) {
                n.name = new_name.clone();
                n.set_prop("scheme", serde_json::json!("http-route"));
            }
        }
        true
    });
}

fn is_global_const_candidate(name: &str, node: &ExtractedNode) -> bool {
    let is_const = node
        .prop("is_const")
        .or_else(|| node.prop("is_constant"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let is_exported = node
        .prop("is_exported")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let is_upper = name.len() >= 4
        && name
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
    is_upper || (is_const && is_exported && name.len() >= 5)
}

fn is_plain_string_literal(s: &str) -> bool {
    ((s.starts_with('"') && s.ends_with('"'))
        || (s.starts_with('\'') && s.ends_with('\''))
        || (s.starts_with('`') && s.ends_with('`') && !s.contains("${")))
        && s.len() >= 2
}

fn is_route_dictionary_key_token(s: &str) -> bool {
    s.len() >= 4
        && s.len() <= 96
        && !s.contains('/')
        && !s.contains(' ')
        && s.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        && s.bytes().any(|b| b.is_ascii_uppercase())
}

fn trim_quotes(s: &str) -> &str {
    s.trim().trim_matches(|c| matches!(c, '"' | '\'' | '`'))
}
