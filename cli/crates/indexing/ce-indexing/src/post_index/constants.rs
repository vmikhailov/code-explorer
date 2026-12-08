//! Layer 5 cross-file `ConstantRegistry` (ported from C# `ConstantRegistry` + `SemanticArgumentPropagator`).
//!
//! Indexes string-valued `Member` nodes (`const`, `static readonly`, class fields, enum/object constants)
//! across the workspace and folds constant identifiers, member accesses (`Routes.Users`, `this.sql`),
//! string concatenations (`BASE + "/users"`), and `${CONST}/path` interpolations inside `CallSliceSignal`s
//! and `ServiceCall` URLs.

use ce_ontology::{NodeKind, ParameterNature, RelationshipKind};
use ce_parsers_shared::{
    CallSliceSignal, ExtractedEdge, ExtractedNode, extract_sql_called_procedures,
    extract_sql_table_ops, ids,
};
use rustc_hash::{FxHashMap, FxHashSet};

pub(crate) struct ConstantRegistry<'a> {
    by_file_and_name: FxHashMap<(&'a str, &'a str), Vec<(u32, &'a str)>>,
    by_qualified: FxHashMap<&'a str, &'a str>,
    by_global_const: FxHashMap<&'a str, Option<&'a str>>,
    by_proj_env: FxHashMap<(&'a str, &'a str), &'a str>,
    by_unique_config_key: FxHashMap<&'a str, Option<&'a str>>,
    by_proj_leaf: FxHashMap<(&'a str, &'a str), Option<&'a str>>,
    proj_dirs: Vec<(&'a str, &'a str)>,
}

const PROP_CONFIG_KV: &str = "config_kv";
const PROP_PROJECT_ID: &str = "project_id";
const PROP_VALUE: &str = "value";
const PROP_INITIALIZER: &str = "initializer";
const PROP_LINE_START: &str = "line_start";
const PROP_SYMBOL: &str = "symbol";
const PROP_LINE: &str = "line";
const PROP_URL: &str = "url";
const PROP_SCHEME: &str = "scheme";
const PROP_HOST: &str = "host";

impl<'a> ConstantRegistry<'a> {
    pub(crate) fn build(nodes: &'a [ExtractedNode]) -> Self {
        let mut by_file_and_name: FxHashMap<(&'a str, &'a str), Vec<(u32, &'a str)>> =
            FxHashMap::default();
        let mut by_qualified: FxHashMap<&'a str, &'a str> = FxHashMap::default();
        let mut by_global_const: FxHashMap<&'a str, Option<&'a str>> = FxHashMap::default();
        let mut by_proj_env: FxHashMap<(&'a str, &'a str), &'a str> = FxHashMap::default();
        let mut by_unique_config_key: FxHashMap<&'a str, Option<&'a str>> = FxHashMap::default();
        let mut by_proj_leaf: FxHashMap<(&'a str, &'a str), Option<&'a str>> = FxHashMap::default();
        let mut proj_dirs: Vec<(&'a str, &'a str)> = Vec::new();

        for n in nodes {
            if n.kind == NodeKind::Project
                && let Some(p) = n.path.as_deref()
                && !p.is_empty()
                && !p.starts_with("../")
            {
                proj_dirs.push((p.trim_end_matches('/'), n.id.as_str()));
            }
        }
        proj_dirs.sort_by_key(|a| std::cmp::Reverse(a.0.len()));

        for n in nodes {
            if n.kind == NodeKind::File {
                ingest_config_file_kv(
                    n,
                    &proj_dirs,
                    &mut by_file_and_name,
                    &mut by_qualified,
                    &mut by_proj_env,
                    &mut by_unique_config_key,
                    &mut by_proj_leaf,
                    &mut by_global_const,
                );
                continue;
            }
            if n.kind != NodeKind::Member || n.name.is_empty() {
                continue;
            }
            let Some(val) = n
                .prop(PROP_VALUE)
                .or_else(|| n.prop(PROP_INITIALIZER))
                .and_then(|v| v.as_str())
                .map(trim_quotes)
                .filter(|s| !s.is_empty() && s.len() <= 4096)
            else {
                continue;
            };

            let fp = n.file_path.as_deref().or(n.path.as_deref()).unwrap_or_default();
            let line_start = n
                .prop(PROP_LINE_START)
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as u32;
            if !fp.is_empty() {
                by_file_and_name
                    .entry((fp, n.name.as_str()))
                    .or_default()
                    .push((line_start, val));
                if let Some(pid) = find_proj_for_path(fp, &proj_dirs) {
                    record_proj_leaf(&mut by_proj_leaf, pid, n.name.as_str(), val);
                }
            }
            if let Some(sym) = n.prop(PROP_SYMBOL).and_then(|v| v.as_str())
                && sym.contains('.')
                && !sym.starts_with("this.")
                && !sym.starts_with("self.")
                && !sym.starts_with("Self::")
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
            by_proj_env,
            by_unique_config_key,
            by_proj_leaf,
            proj_dirs,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.by_file_and_name.is_empty()
            && self.by_qualified.is_empty()
            && self.by_global_const.is_empty()
            && self.by_proj_env.is_empty()
            && self.by_proj_leaf.is_empty()
    }

    pub(crate) fn resolve_expr_at_line(
        &self,
        raw_expr: &str,
        file_path: &str,
        call_line: u32,
    ) -> Option<String> {
        self.resolve_expr_depth(raw_expr, file_path, call_line, 0)
    }

    fn resolve_expr_depth(
        &self,
        raw_expr: &str,
        file_path: &str,
        call_line: u32,
        depth: u8,
    ) -> Option<String> {
        if depth >= 6 {
            return None;
        }
        let trimmed = raw_expr.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(inner) = trimmed
            .strip_prefix("String(")
            .and_then(|s| s.strip_suffix(')'))
        {
            return self.resolve_expr_depth(inner, file_path, call_line, depth + 1);
        }
        if is_plain_string_literal(trimmed) {
            let unquoted = trim_quotes(trimmed);
            if is_route_dictionary_key_token(unquoted)
                && let Some(v) = self.lookup_atom_at_line(unquoted, file_path, call_line, depth)
                && v.starts_with('/')
            {
                return Some(v.to_owned());
            }
            return (depth > 0).then(|| unquoted.to_owned());
        }
        if is_route_dictionary_key_token(trimmed)
            && let Some(v) = self.lookup_atom_at_line(trimmed, file_path, call_line, depth)
            && v.starts_with('/')
        {
            return Some(v.to_owned());
        }

        // Nullish / logical-OR fallback (`process.env.TOPIC || 'default-topic'`)
        for sep in ["??", "||"] {
            if let Some((lhs, rhs)) = trimmed.split_once(sep) {
                if let Some(env_key) = extract_subscription_env_key(lhs) {
                    return Some(env_key.to_owned());
                }
                if let Some(v) = self.resolve_expr_depth(lhs, file_path, call_line, depth + 1) {
                    return Some(v);
                }
                return self.resolve_expr_depth(rhs, file_path, call_line, depth + 1);
            }
        }

        // Template string with `${...}` interpolation
        if trimmed.starts_with('`') && trimmed.ends_with('`') && trimmed.contains("${") {
            return self.fold_template(&trimmed[1..trimmed.len() - 1], file_path, call_line, depth);
        }
        if trimmed.contains("${")
            && !trimmed.starts_with('`')
            && let Some(folded) = self.fold_template(trimmed, file_path, call_line, depth)
        {
            return Some(folded);
        }

        // Binary `+` concatenation (`BASE_URL + '/api/users'`, `this.baseUrl + externalUrl`)
        if trimmed.contains('+') && !trimmed.contains('(') {
            return self.fold_plus_concat(trimmed, file_path, call_line, depth);
        }

        let v = self.lookup_atom_at_line(trimmed, file_path, call_line, depth)?;
        if depth < 5
            && v != trimmed
            && (v.contains("${")
                || v.contains('+')
                || v.contains("||")
                || v.contains("??")
                || is_ident_chain(v))
            && let Some(deeper) = self.resolve_expr_depth(v, file_path, call_line, depth + 1)
        {
            return Some(deeper);
        }
        Some(v.to_owned())
    }

    fn fold_plus_concat(
        &self,
        trimmed: &str,
        file_path: &str,
        call_line: u32,
        depth: u8,
    ) -> Option<String> {
        let mut out = String::new();
        let mut any_resolved = false;
        for (part_idx, part) in trimmed.split('+').enumerate() {
            let p = part.trim();
            let next_depth = if depth == 0 && part_idx == 0 && p.starts_with("this.") {
                0
            } else {
                depth + 1
            };
            if is_plain_string_literal(p) {
                out.push_str(trim_quotes(p));
            } else if let Some(v) = self.resolve_expr_depth(p, file_path, call_line, next_depth) {
                out.push_str(&v);
                any_resolved = true;
            } else if any_resolved || out.contains("://") || out.starts_with("CALL ") {
                if out.contains("://") && !out.ends_with('/') {
                    out.push('/');
                }
                out.push_str("${");
                out.push_str(p);
                out.push('}');
            } else {
                return None;
            }
        }
        any_resolved.then_some(out)
    }

    fn fold_template(
        &self,
        inner: &str,
        file_path: &str,
        call_line: u32,
        depth: u8,
    ) -> Option<String> {
        let mut out = String::with_capacity(inner.len());
        let mut rest = inner;
        let mut any_resolved = false;
        while let Some(open) = rest.find("${") {
            out.push_str(&rest[..open]);
            let after_open = &rest[open + 2..];
            let close = after_open.find('}')?;
            let expr = after_open[..close].trim();
            let next_depth = if depth == 0 && expr.starts_with("this.") {
                0
            } else {
                depth + 1
            };
            if let Some(val) = self.resolve_expr_depth(expr, file_path, call_line, next_depth) {
                out.push_str(&val);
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

    fn lookup_atom_at_line(
        &self,
        atom: &str,
        file_path: &str,
        call_line: u32,
        _depth: u8,
    ) -> Option<&'a str> {
        let raw_trimmed = atom.trim();
        let is_this_prefixed = raw_trimmed.starts_with("this.")
            || raw_trimmed.starts_with("self.")
            || raw_trimmed.starts_with("Self::");
        if is_this_prefixed
            && let Some(v) = self.lookup_same_file_only(raw_trimmed, file_path, call_line)
        {
            return Some(v);
        }
        let clean = raw_trimmed
            .strip_prefix("this.")
            .or_else(|| raw_trimmed.strip_prefix("self."))
            .or_else(|| raw_trimmed.strip_prefix("Self::"))
            .unwrap_or(raw_trimmed)
            .trim();
        if clean.is_empty() {
            return None;
        }
        if is_this_prefixed
            && !clean.contains('.')
            && let Some(entries) = self.by_file_and_name.get(&(file_path, clean))
            && let Some((_, first_v)) = entries.first()
            && !first_v.is_empty()
            && !first_v.starts_with("$call_origin:")
        {
            return Some(*first_v);
        }
        if let Some(v) = self.lookup_exact_key(clean, file_path, call_line) {
            return Some(v);
        }
        if let Some(pid) = find_proj_for_path(file_path, &self.proj_dirs)
            && !clean.contains('.')
            && clean.len() >= 5
            && !is_ambiguous_leaf_name(clean)
            && let Some(&Some(v)) = self.by_proj_leaf.get(&(pid, clean))
        {
            return Some(v);
        }
        if clean.contains('.') {
            let leaf = clean.rsplit('.').next().unwrap_or("").trim();
            if leaf.len() >= 3 && !is_ambiguous_leaf_name(leaf) {
                if let Some(v) = self.lookup_exact_key(leaf, file_path, call_line) {
                    return Some(v);
                }
                if let Some(pid) = find_proj_for_path(file_path, &self.proj_dirs)
                    && let Some(&Some(v)) = self.by_proj_leaf.get(&(pid, leaf))
                {
                    return Some(v);
                }
            }
        }
        None
    }

    fn lookup_same_file_only(
        &self,
        clean: &str,
        file_path: &str,
        call_line: u32,
    ) -> Option<&'a str> {
        if file_path.is_empty() {
            return None;
        }
        let entries = self.by_file_and_name.get(&(file_path, clean))?;
        if entries.is_empty() {
            return None;
        }
        let matched = if call_line > 0 {
            entries
                .iter()
                .rev()
                .find(|(ln, _)| *ln <= call_line)
                .map(|(_, v)| *v)
                .or_else(|| clean.starts_with("this.").then_some(entries[0].1))
        } else {
            Some(entries[0].1)
        }?;
        (!matched.is_empty() && !matched.starts_with("$call_origin:")).then_some(matched)
    }

    fn lookup_exact_key(&self, clean: &str, file_path: &str, call_line: u32) -> Option<&'a str> {
        if !file_path.is_empty()
            && let Some(entries) = self.by_file_and_name.get(&(file_path, clean))
            && !entries.is_empty()
        {
            let matched = if call_line > 0 {
                entries
                    .iter()
                    .rev()
                    .find(|(ln, _)| *ln <= call_line)
                    .map(|(_, v)| *v)
                    .or_else(|| clean.starts_with("this.").then_some(entries[0].1))
            } else {
                Some(entries[0].1)
            };
            if let Some(v) = matched {
                return (!v.is_empty() && !v.starts_with("$call_origin:")).then_some(v);
            }
        }
        if is_subscription_env_expr(clean) {
            return None;
        }
        if let Some(env_key) = clean
            .strip_prefix("process.env.")
            .or_else(|| clean.strip_prefix("import.meta.env."))
        {
            if is_subscription_env_expr(env_key) {
                return None;
            }
            if let Some(pid) = find_proj_for_path(file_path, &self.proj_dirs)
                && let Some(&v) = self.by_proj_env.get(&(pid, env_key))
            {
                return Some(v);
            }
            if let Some(&Some(v)) = self.by_global_const.get(env_key) {
                return Some(v);
            }
            if let Some(&Some(v)) = self.by_unique_config_key.get(env_key) {
                return Some(v);
            }
        }
        if let Some(pid) = find_proj_for_path(file_path, &self.proj_dirs)
            && let Some(&v) = self.by_proj_env.get(&(pid, clean))
        {
            return Some(v);
        }
        if let Some(&v) = self.by_qualified.get(clean) {
            return Some(v);
        }
        if let Some(&Some(v)) = self.by_global_const.get(clean) {
            return Some(v);
        }
        if let Some(&Some(v)) = self.by_unique_config_key.get(clean) {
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
    let mut new_ext_nodes: Vec<ExtractedNode> = Vec::new();
    let mut new_topic_nodes: Vec<ExtractedNode> = Vec::new();
    let mut new_topic_edges: Vec<ExtractedEdge> = Vec::new();
    let mut topic_rewrites: FxHashMap<String, (String, String, String, String)> =
        FxHashMap::default();
    let mut query_rewrites: Vec<(String, String, String, String)> = Vec::new();
    let resolved_slices: Vec<(usize, String)> = {
        let reg = ConstantRegistry::build(nodes);
        if !reg.is_empty() {
            fold_service_call_edges(&reg, nodes, edges, &mut folded_symbol_names, &mut new_ext_nodes);
            query_rewrites = collect_query_constant_rewrites(&reg, nodes);
            let slices: Vec<(usize, String)> = call_slices
                .iter()
                .enumerate()
                .filter_map(|(i, s)| {
                    reg.resolve_expr_at_line(&s.raw_expr, &s.file_path, s.line)
                        .map(|v| (i, v))
                })
                .collect();
            collect_symbolic_topic_rewrites(
                &reg,
                nodes,
                edges,
                call_slices,
                &slices,
                &mut topic_rewrites,
                &mut new_topic_nodes,
                &mut new_topic_edges,
            );
            slices
        } else {
            Vec::new()
        }
    };

    if !new_ext_nodes.is_empty() {
        nodes.append(&mut new_ext_nodes);
    }
    if !new_topic_nodes.is_empty() {
        nodes.append(&mut new_topic_nodes);
    }
    if !new_topic_edges.is_empty() {
        edges.append(&mut new_topic_edges);
    }
    prune_unresolved_symbolic_http_calls(nodes, edges, &folded_symbol_names);
    apply_and_prune_symbolic_topics(nodes, edges, &topic_rewrites);
    if !query_rewrites.is_empty() {
        apply_query_constant_rewrites(nodes, edges, query_rewrites);
    }

    if resolved_slices.is_empty() {
        return;
    }

    let mut seen_tables: FxHashSet<String> = nodes
        .iter()
        .filter(|n| matches!(n.kind, NodeKind::Table | NodeKind::Procedure))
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
                let tid = ids::table_id_with_schema(op.schema.as_deref(), &op.table_name);
                if seen_tables.insert(tid.clone()) {
                    let mut tbl_node = ExtractedNode::new(&tid, NodeKind::Table, &op.table_name)
                        .with_path(&s.file_path)
                        .with_file_path(&s.file_path);
                    if let Some(ref sch) = op.schema {
                        tbl_node = tbl_node.with_prop("schema", serde_json::json!(sch));
                    }
                    nodes.push(tbl_node);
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
            if !folded.contains("\\`")
                && s.raw_expr
                    .split('(')
                    .next()
                    .is_some_and(|head| head.contains("${"))
            {
                for proc_name in extract_sql_called_procedures(&folded) {
                    let pid = ids::procedure_id(&proc_name);
                    if seen_tables.insert(pid.clone()) {
                        nodes.push(
                            ExtractedNode::new(&pid, NodeKind::Procedure, &proc_name)
                                .with_path(&s.file_path)
                                .with_file_path(&s.file_path),
                        );
                    }
                    if seen_edges.insert((s.caller_id.clone(), pid.clone(), RelationshipKind::Calls)) {
                        edges.push(ExtractedEdge::new(&s.caller_id, &pid, RelationshipKind::Calls));
                    }
                }
            }
        }
        s.raw_expr = format!("\"{folded}\"");
    }
}

#[allow(clippy::too_many_arguments)]
fn ingest_config_file_kv<'a>(
    n: &'a ExtractedNode,
    proj_dirs: &[(&'a str, &'a str)],
    by_file_and_name: &mut FxHashMap<(&'a str, &'a str), Vec<(u32, &'a str)>>,
    by_qualified: &mut FxHashMap<&'a str, &'a str>,
    by_proj_env: &mut FxHashMap<(&'a str, &'a str), &'a str>,
    by_unique_config_key: &mut FxHashMap<&'a str, Option<&'a str>>,
    by_proj_leaf: &mut FxHashMap<(&'a str, &'a str), Option<&'a str>>,
    by_global_const: &mut FxHashMap<&'a str, Option<&'a str>>,
) {
    let fp = n.file_path.as_deref().or(n.path.as_deref()).unwrap_or_default();
    let pid = n
        .prop(PROP_PROJECT_ID)
        .and_then(|v| v.as_str())
        .or_else(|| find_proj_for_path(fp, proj_dirs))
        .unwrap_or_default();
    if let Some(const_arr) = n.prop("const_list").and_then(|v| v.as_array()) {
        for item in const_arr {
            let Some(tuple) = item.as_array() else {
                continue;
            };
            let (Some(k), Some(ln), Some(sv)) = (
                tuple.first().and_then(|v| v.as_str()),
                tuple.get(1).and_then(|v| v.as_u64()),
                tuple.get(2).and_then(|v| v.as_str()),
            ) else {
                continue;
            };
            if !fp.is_empty() {
                by_file_and_name
                    .entry((fp, k))
                    .or_default()
                    .push((ln as u32, sv));
            }
            if !pid.is_empty() && !sv.is_empty() && !sv.starts_with("$call_origin:") {
                if k.contains('.')
                    && !k.starts_with("this.")
                    && !k.starts_with("self.")
                    && !k.starts_with("Self::")
                {
                    by_qualified.entry(k).or_insert(sv);
                }
                let leaf = k.rsplit('.').next().unwrap_or(k);
                if !matches!(leaf, "baseUrl" | "apiUrl" | "url") {
                    record_proj_leaf(by_proj_leaf, pid, leaf, sv);
                }
            }
        }
    }
    if let Some(const_obj) = n.prop("const_kv").and_then(|v| v.as_object()) {
        for (k, v) in const_obj {
            if let Some(sv) = v.as_str() {
                if !fp.is_empty() {
                    by_file_and_name
                        .entry((fp, k.as_str()))
                        .or_default()
                        .push((0, sv));
                }
                if !pid.is_empty() {
                    let leaf = k.rsplit('.').next().unwrap_or(k.as_str());
                    record_proj_leaf(by_proj_leaf, pid, leaf, sv);
                }
                if k.contains('.')
                    && !k.starts_with("this.")
                    && !k.starts_with("self.")
                    && !k.starts_with("Self::")
                {
                    by_qualified.entry(k.as_str()).or_insert(sv);
                } else if !k.contains('.') {
                    by_global_const
                        .entry(k.as_str())
                        .and_modify(|slot| {
                            if *slot != Some(sv) {
                                *slot = None;
                            }
                        })
                        .or_insert(Some(sv));
                }
            }
        }
    }
    let Some(kv_obj) = n.prop(PROP_CONFIG_KV).and_then(|v| v.as_object()) else {
        return;
    };
    for (k, v) in kv_obj {
        if let Some(sv) = v.as_str() {
            if sv.starts_with('_') && &sv[1..] == k.as_str() {
                continue;
            }
            if !pid.is_empty() {
                by_proj_env.entry((pid, k.as_str())).or_insert(sv);
            }
            if !is_subscription_env_expr(k) {
                by_unique_config_key
                    .entry(k.as_str())
                    .and_modify(|slot| {
                        if *slot != Some(sv) {
                            *slot = None;
                        }
                    })
                    .or_insert(Some(sv));
            }
        }
    }
}

fn collect_query_constant_rewrites(
    reg: &ConstantRegistry<'_>,
    nodes: &[ExtractedNode],
) -> Vec<(String, String, String, String)> {
    let mut out = Vec::new();
    for n in nodes {
        if n.kind != NodeKind::Query {
            continue;
        }
        let fp = n.file_path.as_deref().or(n.path.as_deref()).unwrap_or("");
        if fp.is_empty() || fp.ends_with(".sql") {
            continue;
        }
        let Some(raw_sql) = n.prop("raw_sql").and_then(|v| v.as_str()) else {
            continue;
        };
        if !raw_sql.contains("${") {
            continue;
        }
        let Some(substituted) = substitute_sql_template_constants(raw_sql, reg) else {
            continue;
        };
        let new_name = ce_parsers_shared::format_sql_query_name(&substituted);
        if new_name == n.name {
            continue;
        }
        let new_id = ids::query_id(fp, &new_name);
        out.push((n.id.clone(), new_id, new_name, substituted));
    }
    out
}

fn substitute_sql_template_constants(sql: &str, reg: &ConstantRegistry<'_>) -> Option<String> {
    let mut changed = false;
    let mut out = String::with_capacity(sql.len());
    let bytes = sql.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'$' && bytes.get(i + 1) == Some(&b'{')
            && let Some(rel_end) = sql[i + 2..].find('}')
        {
            let inner = sql[i + 2..i + 2 + rel_end].trim();
            if !inner.is_empty()
                && inner
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.'))
                && let Some(&val) = reg.by_qualified.get(inner).or_else(|| {
                    reg.by_global_const
                        .get(inner)
                        .and_then(|opt| opt.as_ref())
                })
            {
                out.push_str(val);
                changed = true;
                i += 2 + rel_end + 1;
                continue;
            }
        }
        let ch = sql[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    changed.then_some(out)
}

fn apply_query_constant_rewrites(
    nodes: &mut Vec<ExtractedNode>,
    edges: &mut [ExtractedEdge],
    rewrites: Vec<(String, String, String, String)>,
) {
    let mut by_old_id: FxHashMap<String, (String, String, String)> = FxHashMap::default();
    for (old_id, new_id, new_name, new_sql) in rewrites {
        by_old_id.insert(old_id, (new_id, new_name, new_sql));
    }
    if by_old_id.is_empty() {
        return;
    }
    let mut existing_query_ids: FxHashSet<String> = nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Query && !by_old_id.contains_key(&n.id))
        .map(|n| n.id.clone())
        .collect();
    let mut remap: FxHashMap<String, String> = FxHashMap::default();
    nodes.retain_mut(|n| {
        if n.kind == NodeKind::Query
            && let Some((new_id, new_name, new_sql)) = by_old_id.remove(&n.id)
        {
            if n.id != new_id {
                remap.insert(n.id.clone(), new_id.clone());
            }
            if !existing_query_ids.insert(new_id.clone()) {
                return false;
            }
            n.id = new_id;
            n.name = new_name;
            n.set_prop("raw_sql", new_sql);
        }
        true
    });
    if !remap.is_empty() {
        for e in edges.iter_mut() {
            if let Some(nid) = remap.get(&e.from_id) {
                e.from_id = nid.clone();
            }
            if let Some(nid) = remap.get(&e.to_id) {
                e.to_id = nid.clone();
            }
        }
    }
}

fn fold_service_call_edges(
    reg: &ConstantRegistry<'_>,
    nodes: &[ExtractedNode],
    edges: &mut [ExtractedEdge],
    folded_symbol_names: &mut FxHashMap<String, String>,
    new_ext_nodes: &mut Vec<ExtractedNode>,
) {
    let mut file_by_node: FxHashMap<&str, &str> = FxHashMap::default();
    let mut existing_ext_ids: FxHashSet<String> = FxHashSet::default();
    let mut known_proj_slugs: FxHashSet<String> = FxHashSet::default();
    for n in nodes {
        if let Some(fp) = n.file_path.as_deref().or(n.path.as_deref()) {
            file_by_node.insert(n.id.as_str(), fp);
        }
        if n.kind == NodeKind::ExternalService {
            existing_ext_ids.insert(n.id.clone());
        } else if n.kind == NodeKind::Project {
            let p = n.path.as_deref().unwrap_or("");
            if !p.starts_with("../") {
                let folder = p.trim_end_matches('/').rsplit('/').next().unwrap_or(&n.name);
                for raw in [n.name.as_str(), folder] {
                    let slug = raw.to_ascii_lowercase().replace('_', "-");
                    if slug.len() >= 3 {
                        known_proj_slugs.insert(slug.clone());
                        if let Some(sing) = slug.strip_suffix('s')
                            && sing.len() >= 3
                        {
                            known_proj_slugs.insert(sing.to_owned());
                        } else if !slug.ends_with('s') && slug.len() >= 5 {
                            known_proj_slugs.insert(format!("{slug}s"));
                        }
                    }
                }
            }
        }
    }
    for e in edges.iter_mut() {
        if e.kind == RelationshipKind::ServiceCall {
            let fp = file_by_node
                .get(e.from_id.as_str())
                .copied()
                .unwrap_or_default();
            let call_line = e
                .properties
                .iter()
                .find(|(k, _)| k == PROP_LINE)
                .and_then(|(_, v)| v.as_u64())
                .unwrap_or(0) as u32;
            let force_http = e
                .properties
                .iter()
                .any(|(k, v)| k == "force_http_scheme" && v.as_bool() == Some(true));
            if let Some((_, val)) = e.properties.iter_mut().find(|(k, _)| k == PROP_URL)
                && let Some(raw_u) = val.as_str()
            {
                let has_non_slash_rhs =
                    force_http && expr_has_non_slash_concat_rhs(reg, raw_u, fp, call_line);
                let resolved_opt = reg
                    .resolve_expr_at_line(raw_u, fp, call_line)
                    .or_else(|| {
                        (e.to_id.starts_with(SYMBOLIC_HTTP_EXT_PREFIX)
                            && parse_remote_http_scheme_and_host(raw_u).is_some())
                        .then(|| raw_u.to_owned())
                    });
                if let Some(folded) = resolved_opt {
                    if folded.contains('\n') || folded.len() > 500 {
                        continue;
                    }
                    if let Some((scheme, host)) = parse_remote_http_scheme_and_host(&folded) {
                        let eff_scheme = if force_http && !has_non_slash_rhs {
                            "http"
                        } else {
                            scheme
                        };
                        let ext_id = ids::external_service_id(eff_scheme, host);
                        if existing_ext_ids.insert(ext_id.clone()) {
                            new_ext_nodes.push(
                                ExtractedNode::new(&ext_id, NodeKind::ExternalService, host)
                                    .with_path(fp)
                                    .with_file_path(fp)
                                    .with_prop(PROP_SCHEME, eff_scheme)
                                    .with_prop(PROP_HOST, host)
                                    .with_prop(PROP_URL, folded.as_str()),
                            );
                        }
                        e.to_id = ext_id;
                    } else if let Some(lead_slug) =
                        extract_leading_service_slug(&folded, &known_proj_slugs)
                    {
                        let ext_id = ids::external_service_id("http", &lead_slug);
                        if existing_ext_ids.insert(ext_id.clone()) {
                            new_ext_nodes.push(
                                ExtractedNode::new(&ext_id, NodeKind::ExternalService, &lead_slug)
                                    .with_path(fp)
                                    .with_file_path(fp)
                                    .with_prop(PROP_SCHEME, "http")
                                    .with_prop(PROP_HOST, lead_slug.as_str())
                                    .with_prop(PROP_URL, folded.as_str()),
                            );
                        }
                        e.to_id = ext_id;
                    } else if e.to_id.starts_with(SYMBOLIC_HTTP_EXT_PREFIX) && folded.contains('/') {
                        let mut label = String::from("http-route:");
                        label.push_str(&folded);
                        folded_symbol_names.entry(e.to_id.clone()).or_insert(label);
                    }
                    *val = serde_json::Value::String(folded);
                }
            }
        }
    }
}

const AMBIGUOUS_LEAF_NAMES: &[&str] = &[
    "url", "uri", "name", "type", "value", "data", "body", "path", "host", "port", "query",
    "table", "route", "method", "params", "headers", "options", "config", "client",
];

const NON_MESSAGING_ENV_MARKERS: &[&str] = &[
    "_URL", "_URI", "_PORT", "_HOST", "_KEY", "_SECRET", "_TOKEN", "_PASSWORD", "_TABLE",
    "_COLLECTION", "_DB", "_DATABASE", "_COUNT", "_TIMEOUT", "_INTERVAL", "_RETRIES", "_PATH",
    "_BUCKET",
];

fn parse_remote_http_scheme_and_host(url: &str) -> Option<(&'static str, &str)> {
    let u = ce_parsers_shared::uri::parse_uri(url)?;
    if !u.is_remote_rpc_endpoint() || !u.host.contains('.') || u.host.contains('$') {
        return None;
    }
    let scheme = if u.scheme.eq_ignore_ascii_case("https") {
        "https"
    } else if u.scheme.eq_ignore_ascii_case("http") {
        "http"
    } else {
        return None;
    };
    let lower = u.host.to_ascii_lowercase();
    if lower == "example.com" || lower.ends_with(".example.com") {
        return None;
    }
    Some((scheme, u.host))
}

fn extract_leading_service_slug(
    folded: &str,
    known_proj_slugs: &FxHashSet<String>,
) -> Option<String> {
    let trimmed = folded.trim();
    if trimmed.is_empty() || trimmed.starts_with('/') || trimmed.contains("://") {
        return None;
    }
    let first = trimmed.split(['/', '?', '#']).next().unwrap_or("");
    let kebab = first.to_ascii_lowercase().replace('_', "-");
    (kebab.len() >= 3 && known_proj_slugs.contains(&kebab)).then_some(kebab)
}

fn expr_has_non_slash_concat_rhs(
    reg: &ConstantRegistry<'_>,
    raw_u: &str,
    fp: &str,
    call_line: u32,
) -> bool {
    let trimmed = raw_u.trim();
    let expanded = if trimmed.contains('+') {
        trimmed
    } else if !fp.is_empty()
        && let Some(entries) = reg.by_file_and_name.get(&(fp, trimmed))
        && let Some(rhs_def) = entries
            .iter()
            .rev()
            .find(|(ln, _)| call_line == 0 || *ln <= call_line)
            .map(|(_, v)| *v)
            .filter(|v| v.contains('+'))
    {
        rhs_def
    } else {
        return false;
    };
    let Some((lhs_raw, after_first_plus)) = expanded.split_once('+') else {
        return false;
    };
    let lhs_ends_with_slash = reg
        .resolve_expr_at_line(lhs_raw.trim(), fp, call_line)
        .is_some_and(|lv| lv.ends_with('/'));
    if !lhs_ends_with_slash {
        return false;
    }
    let second = after_first_plus.split('+').next().unwrap_or("");
    let rhs_t = second.trim();
    if is_plain_string_literal(rhs_t) {
        let uq = trim_quotes(rhs_t);
        !uq.is_empty() && !uq.starts_with('/')
    } else {
        reg.resolve_expr_at_line(rhs_t, fp, call_line)
            .is_some_and(|rv| !rv.is_empty() && !rv.starts_with('/'))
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

fn find_proj_for_path<'a>(fp: &str, proj_dirs: &[(&'a str, &'a str)]) -> Option<&'a str> {
    if fp.is_empty() {
        return None;
    }
    for &(dir, pid) in proj_dirs {
        if fp == dir
            || (fp.len() > dir.len()
                && fp.as_bytes().get(dir.len()) == Some(&b'/')
                && fp.starts_with(dir))
        {
            return Some(pid);
        }
    }
    None
}

fn is_ambiguous_leaf_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    AMBIGUOUS_LEAF_NAMES.contains(&lower.as_str())
}

fn record_proj_leaf<'a>(
    by_proj_leaf: &mut FxHashMap<(&'a str, &'a str), Option<&'a str>>,
    pid: &'a str,
    leaf: &'a str,
    val: &'a str,
) {
    if leaf.len() < 3 || is_ambiguous_leaf_name(leaf) {
        return;
    }
    by_proj_leaf
        .entry((pid, leaf))
        .and_modify(|slot| {
            if *slot != Some(val) {
                *slot = None;
            }
        })
        .or_insert(Some(val));
}

fn is_ident_chain(s: &str) -> bool {
    !s.is_empty()
        && !s.contains('/')
        && !s.contains(' ')
        && !s.contains(':')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b'$')
        && s.bytes().any(|b| b.is_ascii_alphabetic())
}

const GENERIC_HELPER_METHOD_NAMES: &[&str] = &[
    "constructor",
    "init",
    "send",
    "listen",
    "get",
    "set",
    "publish",
    "publishMessage",
    "createQueue",
];

#[allow(clippy::too_many_arguments)]
fn collect_symbolic_topic_rewrites(
    reg: &ConstantRegistry<'_>,
    nodes: &[ExtractedNode],
    edges: &[ExtractedEdge],
    call_slices: &[CallSliceSignal],
    resolved_slices: &[(usize, String)],
    rewrites: &mut FxHashMap<String, (String, String, String, String)>,
    new_topic_nodes: &mut Vec<ExtractedNode>,
    new_topic_edges: &mut Vec<ExtractedEdge>,
) {
    let mut resolved_slice_by_idx: FxHashMap<usize, &str> = FxHashMap::default();
    for (idx, val) in resolved_slices {
        resolved_slice_by_idx.insert(*idx, val.as_str());
    }
    let mut fn_name_by_id: FxHashMap<&str, &str> = FxHashMap::default();
    let mut existing_topic_ids: FxHashSet<String> = FxHashSet::default();
    for n in nodes {
        if n.kind == NodeKind::Function {
            fn_name_by_id.insert(n.id.as_str(), n.name.as_str());
        } else if n.kind == NodeKind::Topic && !n.id.contains(":$sym:") {
            existing_topic_ids.insert(n.id.clone());
        }
    }
    let mut sym_topic_callers: FxHashMap<&str, Vec<(&str, RelationshipKind)>> =
        FxHashMap::default();
    for e in edges {
        if matches!(e.kind, RelationshipKind::Publishes | RelationshipKind::Consumes)
            && e.to_id.contains(":$sym:")
        {
            sym_topic_callers
                .entry(e.to_id.as_str())
                .or_default()
                .push((e.from_id.as_str(), e.kind));
        }
    }
    let mut caller_first_arg_by_proj_method: FxHashMap<(&str, &str), &str> = FxHashMap::default();
    for (idx, s) in call_slices.iter().enumerate() {
        if s.arg_index > 1 {
            continue;
        }
        let Some(pid) = find_proj_for_path(&s.file_path, &reg.proj_dirs) else {
            continue;
        };
        let short = s.callee.rsplit('.').next().unwrap_or(s.callee.as_str());
        if GENERIC_HELPER_METHOD_NAMES.contains(&short) {
            continue;
        }
        let val = if let Some(&folded) = resolved_slice_by_idx.get(&idx) {
            Some(folded)
        } else if is_plain_string_literal(s.raw_expr.trim()) {
            Some(trim_quotes(s.raw_expr.trim()))
        } else {
            None
        };
        if let Some(v) = val
            && is_valid_resolved_topic_name(v)
        {
            caller_first_arg_by_proj_method.entry((pid, short)).or_insert(v);
        }
    }

    for n in nodes {
        if n.kind != NodeKind::Topic || !n.id.contains(":$sym:") {
            continue;
        }
        let Some((_, rest)) = n.id.split_once("ws:top:") else {
            continue;
        };
        let Some((broker, sym_expr)) = rest.split_once(":$sym:") else {
            continue;
        };
        let expr = n
            .prop("symbolic_topic_expr")
            .and_then(|v| v.as_str())
            .unwrap_or(sym_expr);
        let fp = n.file_path.as_deref().or(n.path.as_deref()).unwrap_or_default();
        if expr.starts_with("$param_recv:") {
            resolve_param_recv_topic_callers(
                reg,
                &n.id,
                broker,
                fp,
                call_slices,
                &fn_name_by_id,
                &sym_topic_callers,
                &mut existing_topic_ids,
                new_topic_nodes,
                new_topic_edges,
            );
            continue;
        }
        let is_go_const = n
            .prop("is_go_const_literal")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let call_line = n
            .prop(PROP_LINE)
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;
        let raw_resolved = reg.resolve_expr_at_line(expr, fp, call_line);
        let resolved = raw_resolved
            .as_deref()
            .and_then(|v| {
                let vt = v.trim();
                let is_unresolved_env_ref = vt.starts_with("process.env.")
                    || vt.starts_with("import.meta.env.")
                    || vt.ends_with("_TOPIC_NAME")
                    || vt.ends_with("_SUBSCRIPTION_NAME")
                    || vt.ends_with("_SUB_NAME")
                    || vt.ends_with("_SUBSCRIBER_NAME");
                if is_unresolved_env_ref {
                    let env_k = vt
                        .strip_prefix("process.env.")
                        .or_else(|| vt.strip_prefix("import.meta.env."))
                        .unwrap_or(vt);
                    if is_subscription_env_expr(env_k)
                        && let Some(sub_tp) = derive_topic_or_queue_from_env_expr(env_k)
                    {
                        return Some(sub_tp);
                    }
                    if let Some(env_val) = reg.resolve_expr_at_line(env_k, fp, 0)
                        && env_val != env_k
                        && is_valid_resolved_topic_name(&env_val)
                    {
                        return Some(env_val);
                    }
                    if let Some(derived) = derive_topic_or_queue_from_env_expr(env_k) {
                        return Some(derived);
                    }
                }
                if is_valid_resolved_topic_name(vt) {
                    Some(vt.to_owned())
                } else {
                    derive_topic_or_queue_from_env_expr(vt)
                }
            })
            .or_else(|| {
                if is_go_const {
                    Some(expr.to_owned())
                } else {
                    derive_topic_or_queue_from_env_expr(expr)
                }
            })
            .or_else(|| {
                resolve_helper_topic_arg(
                    fp,
                    &n.id,
                    &reg.proj_dirs,
                    &fn_name_by_id,
                    &sym_topic_callers,
                    &caller_first_arg_by_proj_method,
                )
                .map(|h| derive_topic_or_queue_from_env_expr(&h).unwrap_or(h))
            });
        if let Some(clean_topic) = resolved {
            let new_id = ids::topic_id(broker, &clean_topic);
            rewrites.insert(
                n.id.clone(),
                (new_id, clean_topic, broker.to_owned(), fp.to_owned()),
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn resolve_param_recv_topic_callers(
    reg: &ConstantRegistry<'_>,
    sym_id: &str,
    broker: &str,
    fp: &str,
    call_slices: &[CallSliceSignal],
    fn_name_by_id: &FxHashMap<&str, &str>,
    sym_topic_callers: &FxHashMap<&str, Vec<(&str, RelationshipKind)>>,
    existing_topic_ids: &mut FxHashSet<String>,
    new_topic_nodes: &mut Vec<ExtractedNode>,
    new_topic_edges: &mut Vec<ExtractedEdge>,
) {
    let Some(pid) = find_proj_for_path(fp, &reg.proj_dirs) else {
        return;
    };
    let Some(helper_edges) = sym_topic_callers.get(sym_id) else {
        return;
    };
    for &(helper_fn_id, rel) in helper_edges {
        let Some(&helper_name) = fn_name_by_id.get(helper_fn_id) else {
            continue;
        };
        let short_helper = helper_name.rsplit('.').next().unwrap_or(helper_name);
        for s in call_slices {
            if s.arg_index != 0 {
                continue;
            }
            if find_proj_for_path(&s.file_path, &reg.proj_dirs) != Some(pid) {
                continue;
            }
            let callee_short = s.callee.rsplit('.').next().unwrap_or(s.callee.as_str());
            if callee_short != short_helper {
                continue;
            }
            let raw_arg = s.raw_expr.trim();
            let origin_opt = reg
                .by_file_and_name
                .get(&(s.file_path.as_str(), raw_arg))
                .and_then(|entries| {
                    entries
                        .iter()
                        .rev()
                        .find(|(ln, _)| *ln <= s.line)
                        .and_then(|(_, v)| v.strip_prefix("$call_origin:"))
                });
            let Some(origin_sym) = origin_opt else {
                continue;
            };
            let topic_val = reg
                .by_proj_leaf
                .iter()
                .find_map(|(&(p, leaf), val_opt)| {
                    (p == pid && leaf.eq_ignore_ascii_case(origin_sym))
                        .then_some(*val_opt)
                        .flatten()
                })
                .unwrap_or(origin_sym);
            let derived_env = derive_topic_or_queue_from_env_expr(topic_val);
            let eff_topic = derived_env.as_deref().unwrap_or(topic_val);
            if !is_valid_resolved_topic_name(eff_topic) {
                continue;
            }
            let tid = ids::topic_id(broker, eff_topic);
            if existing_topic_ids.insert(tid.clone()) {
                new_topic_nodes.push(
                    ExtractedNode::new(&tid, NodeKind::Topic, eff_topic)
                        .with_path(&s.file_path)
                        .with_file_path(&s.file_path)
                        .with_prop("broker", serde_json::json!(broker)),
                );
            }
            new_topic_edges.push(ExtractedEdge::new(&s.caller_id, &tid, rel));
        }
    }
}

fn resolve_helper_topic_arg(
    fp: &str,
    sym_id: &str,
    proj_dirs: &[(&str, &str)],
    fn_name_by_id: &FxHashMap<&str, &str>,
    sym_topic_callers: &FxHashMap<&str, Vec<(&str, RelationshipKind)>>,
    caller_first_arg_by_proj_method: &FxHashMap<(&str, &str), &str>,
) -> Option<String> {
    if fp.is_empty() {
        return None;
    }
    let pid = find_proj_for_path(fp, proj_dirs)?;
    let callers = sym_topic_callers.get(sym_id)?;
    for &(fn_id, _) in callers {
        if let Some(&fname) = fn_name_by_id.get(fn_id) {
            let short = fname.rsplit('.').next().unwrap_or(fname);
            if let Some(&v) = caller_first_arg_by_proj_method.get(&(pid, short)) {
                return Some(v.to_owned());
            }
        }
    }
    None
}

const SUBSCRIPTION_ENV_SUFFIXES: &[&str] = &[
    "_SUBSCRIPTION_NAME",
    "_SUBSCRIBER_NAME",
    "_SUB_NAME",
    "_SUBSCRIPTION",
    "_SUBSCRIBER",
    "_SUB",
];

const TOPIC_ENV_SUFFIXES: &[&str] = &[
    "_TOPIC_NAME",
    "_TOPIC",
    "_TOPIC_ID",
    "_QUEUE_NAME",
    "_QUEUE",
    "_QUEUE_ID",
    "_EXCHANGE_NAME",
    "_EXCHANGE",
];

const GENERIC_TOPIC_STEMS: &[&str] = &[
    "TOPIC",
    "QUEUE",
    "EXCHANGE",
    "DEFAULT_TOPIC",
    "DEFAULT_QUEUE",
];

fn is_upper_env_key_token(raw: &str) -> bool {
    let t = raw.trim();
    t.len() >= 4
        && t.contains('_')
        && t.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

fn extract_subscription_env_key(raw: &str) -> Option<&str> {
    let t = raw.trim();
    let clean = t
        .strip_prefix("process.env.")
        .or_else(|| t.strip_prefix("import.meta.env."))
        .or_else(|| {
            let open = t.find('(')?;
            let close = t.rfind(')')?;
            if close <= open + 2 {
                return None;
            }
            let callee = t[..open].trim();
            if !(callee.contains(".get") || callee.eq_ignore_ascii_case("getenv")) {
                return None;
            }
            let arg = t[open + 1..close].split(',').next()?.trim();
            is_plain_string_literal(arg).then(|| trim_quotes(arg))
        })
        .unwrap_or(t);
    if !is_upper_env_key_token(clean) {
        return None;
    }
    (SUBSCRIPTION_ENV_SUFFIXES.iter().any(|s| clean.ends_with(s)) || clean.contains("_SUB_TOPIC"))
        .then_some(clean)
}

fn is_subscription_env_expr(raw: &str) -> bool {
    extract_subscription_env_key(raw).is_some()
}

fn derive_topic_or_queue_from_env_expr(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let clean = trimmed
        .strip_prefix("process.env.")
        .or_else(|| trimmed.strip_prefix("import.meta.env."))
        .unwrap_or(trimmed);
    if clean.is_empty()
        || !clean
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    {
        return None;
    }
    let upper = clean.to_ascii_uppercase();
    if NON_MESSAGING_ENV_MARKERS.iter().any(|m| upper.contains(m))
        || upper.ends_with("_ENABLED")
        || upper.starts_with("ENABLE_")
        || upper.starts_with("DISABLE_")
    {
        return None;
    }
    if SUBSCRIPTION_ENV_SUFFIXES.iter().any(|s| upper.ends_with(s)) || upper.contains("_SUB_TOPIC")
    {
        return derive_parent_topic_from_sub(&upper);
    }
    if TOPIC_ENV_SUFFIXES.iter().any(|s| upper.ends_with(s)) {
        let raw_stem = upper
            .strip_suffix("_NAME")
            .or_else(|| upper.strip_suffix("_ID"))
            .unwrap_or(&upper);
        if GENERIC_TOPIC_STEMS.contains(&raw_stem) {
            return None;
        }
        return Some(raw_stem.to_ascii_lowercase().replace('_', "-"));
    }
    None
}

fn derive_parent_topic_from_sub(upper: &str) -> Option<String> {
    let as_topic = if let Some(idx) = upper.find("_TOPIC") {
        upper[..idx + 6].to_owned()
    } else {
        let mut s = upper.to_owned();
        for suf in SUBSCRIPTION_ENV_SUFFIXES {
            if let Some(stem) = s.strip_suffix(suf) {
                s = format!("{stem}_TOPIC");
                break;
            }
        }
        s
    };
    (as_topic != upper && as_topic != "TOPIC")
        .then(|| as_topic.to_ascii_lowercase().replace('_', "-"))
}

fn is_valid_resolved_topic_name(s: &str) -> bool {
    let t = s.trim();
    !t.is_empty()
        && t.len() <= 128
        && !is_ambiguous_leaf_name(t)
        && !t.contains('/')
        && !t.contains(' ')
        && !t.contains("${")
        && !t.contains("://")
        && !t.starts_with("process.env.")
        && !t.starts_with("import.meta.env.")
        && !t.starts_with("this.")
        && !t.ends_with(".subscriptionName")
        && !t.ends_with(".topicName")
        && !t.ends_with(".subName")
        && !t.ends_with(".queueName")
}

fn apply_and_prune_symbolic_topics(
    nodes: &mut Vec<ExtractedNode>,
    edges: &mut Vec<ExtractedEdge>,
    rewrites: &FxHashMap<String, (String, String, String, String)>,
) {
    if nodes.iter().all(|n| !(n.kind == NodeKind::Topic && n.id.contains(":$sym:"))) {
        return;
    }
    let mut existing_topic_ids: FxHashSet<String> = nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Topic && !n.id.contains(":$sym:"))
        .map(|n| n.id.clone())
        .collect();

    edges.retain_mut(|e| {
        if e.from_id.contains(":$sym:") {
            let Some((new_id, _, _, _)) = rewrites.get(&e.from_id) else {
                return false;
            };
            e.from_id = new_id.clone();
        }
        if e.to_id.contains(":$sym:") {
            let Some((new_id, _, _, _)) = rewrites.get(&e.to_id) else {
                return false;
            };
            e.to_id = new_id.clone();
        }
        true
    });

    nodes.retain_mut(|n| {
        if n.kind == NodeKind::Topic && n.id.contains(":$sym:") {
            let Some((new_id, new_name, broker, fp)) = rewrites.get(&n.id) else {
                return false;
            };
            if !existing_topic_ids.insert(new_id.clone()) {
                return false;
            }
            n.id = new_id.clone();
            n.name = new_name.clone();
            if n.path.is_none() && !fp.is_empty() {
                n.path = Some(fp.clone());
            }
            if n.file_path.is_none() && !fp.is_empty() {
                n.file_path = Some(fp.clone());
            }
            n.set_prop("broker", serde_json::json!(broker));
            n.properties
                .retain(|(k, _)| k != "symbolic_topic_expr" && k != "is_go_const_literal");
        }
        true
    });
}
