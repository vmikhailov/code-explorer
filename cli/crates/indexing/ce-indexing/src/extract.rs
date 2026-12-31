//! Universal, language-agnostic Layer 3 extractor operating strictly over [`ce_uast::UastArena`].
//!
//! Emits strongly-typed [`ce_ontology::NodeData`] records directly into [`Layer3FilePayload`]
//! with **zero** language-name branches (`if lang == ...`), zero `serde_json::Value` maps,
//! and zero `tree-sitter` imports.

use ce_ontology::{
    CallArgumentProps, CallEdgeProps, CallLiteralProps, CallLiteralRole, EdgeData, FunctionKind,
    FunctionProps, GraphNode, LiteralArgEdgeProps, LiteralKind, MemberKind, MemberProps, NodeData,
    ParameterProps, RelationshipKind, ScopeKind, ScopeProps, TypeKind, TypeProps, Visibility,
};
use ce_uast::enricher::analyze_function_body_scopes_with_profile;
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, CollectionSyntaxKind, ControlFlowKind, FunctionSyntaxKind,
    LiteralSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange,
    ScopeKind as UastScopeKind, SqlOperationKind, SyntaxListKind, SyntaxModifiers, TypeSyntaxKind,
    UastArena,
};
use rustc_hash::{FxHashMap, FxHashSet};

use ce_parser_sdk::ExtractionPolicy;
use ce_semantics::{
    classify_sql_query_name, dotnet::enhancements::resolved_service_type, looks_like_sql,
    starts_with_sql_lead,
    typed_bridge::is_non_primitive_type,
};
use crate::graph::scratch::{ConfigEntry, ConstEntry, FunctionScratchHints, TypeScratchHints};
use crate::ids;
use crate::semantics::LanguageSemantics;
use crate::snapshot::{
    CachedArg, CachedBaseTypeSite, CachedCallSite, CachedDecoratorSite, CachedMemberTypeSite,
    CachedSqlSite, Layer3FilePayload, LocalCallSlice, LocalEdge, LocalFnParam, LocalNodeIdx,
    LocalUnresolvedRef, LocalVarBinding,
};

const FILE_LOCAL: LocalNodeIdx = LocalNodeIdx(0);
const MAX_CALL_ARGS: usize = 6;
const MAX_PREVIEW_LEN: usize = 160;
const MAX_AST_DEPTH: usize = 96;

/// Input metadata for [`extract_layer3_from_uast`].
pub struct Layer3ExtractInput<'a> {
    pub rel_path: &'a str,
    pub source: &'a str,
    pub language: &'a str,
    pub project_name: Option<&'a str>,
    pub is_test: bool,
    pub runtime_family: u8,
    pub policy: ExtractionPolicy,
}

/// Returns `true` when a constant value is worth retaining in `scratch.const_tables`
/// (bounded string/template/identifier/config value, excluding pure numbers, booleans, nulls,
/// and huge multiline prose blobs).
pub(crate) fn is_relevant_const_value(val: &str) -> bool {
    let t = val.trim();
    if t.is_empty() || t.len() > 512 {
        return false;
    }
    if is_bool_or_null_literal(t) || is_pure_number_literal(t) {
        return false;
    }
    let newlines = t.bytes().filter(|&b| b == b'\n').count();
    newlines <= 2 || looks_like_sql(t)
}

/// Returns `true` when a configuration key-value scalar is worth retaining in `scratch.config_kv`
/// (single-line, bounded length, excluding pure numbers, booleans, and nulls).
pub(crate) fn is_relevant_config_kv_value(val: &str) -> bool {
    let t = val.trim();
    if t.is_empty() || t.len() > 512 || t.contains('\n') || t.contains('\r') {
        return false;
    }
    if is_bool_or_null_literal(t) || is_pure_number_literal(t) {
        return false;
    }
    true
}

fn is_bool_or_null_literal(s: &str) -> bool {
    ce_semantics::lexicon::is_bool_or_null_literal_token(s)
}

fn is_pure_number_literal(s: &str) -> bool {
    let rest = s.strip_prefix(['+', '-']).unwrap_or(s);
    if rest.is_empty() {
        return false;
    }
    if let Some(hex) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
        return !hex.is_empty()
            && hex.bytes().all(|b| b.is_ascii_hexdigit() || b == b'_')
            && hex.bytes().any(|b| b.is_ascii_hexdigit());
    }
    let mut has_digit = false;
    let mut seen_dot = false;
    let mut seen_exp = false;
    let bytes = rest.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_digit() {
            has_digit = true;
        } else if b == b'_' {
            // digit separator
        } else if b == b'.' && !seen_dot && !seen_exp {
            seen_dot = true;
        } else if (b == b'e' || b == b'E') && has_digit && !seen_exp {
            seen_exp = true;
            if i + 1 < bytes.len() && matches!(bytes[i + 1], b'+' | b'-') {
                i += 1;
            }
            if i + 1 >= bytes.len() || !bytes[i + 1].is_ascii_digit() {
                return false;
            }
        } else {
            return false;
        }
        i += 1;
    }
    has_digit
}

/// Single-pass Layer 3 extraction from a file's canonical [`UastArena`] into [`Layer3FilePayload`].
pub fn extract_layer3_from_uast(
    arena: &UastArena,
    root: NodeId,
    input: &Layer3ExtractInput<'_>,
    semantics: &dyn LanguageSemantics,
) -> Layer3FilePayload {
    let file_loc = count_lines(input.source);
    let mut payload = Layer3FilePayload {
        file_language: Some(input.language.to_owned()),
        file_namespace: None,
        file_loc,
        is_test: input.is_test,
        runtime_family: input.runtime_family,
        ..Default::default()
    };

    let mut ex = Extractor {
        arena,
        source: input.source,
        rel_path: input.rel_path,
        language: input.language,
        project_name: input.project_name,
        semantics,
        out: &mut payload,
        namespace_stack: Vec::new(),
        config_key_stack: Vec::new(),
        id_counts: FxHashMap::default(),
        module_init_local: None,
        file_loc,
        is_test_file: input.is_test,
        policy: input.policy,
        enclosing_type_exported: false,
        consts_env: FxHashMap::default(),
        local_consts_stack: Vec::new(),
        file_callable_tables: FxHashMap::default(),
        local_callable_tables_stack: Vec::new(),
        import_aliases: FxHashMap::default(),
        imported_symbols: FxHashSet::default(),
        flow: FlowCtx::default(),
        call_arg_flows: FxHashMap::default(),
        parallel_call_ids: FxHashSet::default(),
        parallel_awaited_ids: FxHashSet::default(),
        type_param_bounds: Vec::new(),
        enclosing_type_local: None,
        enclosing_fn_return_type: None,
        switch_subject_stack: Vec::new(),
        narrowed_vars: Vec::new(),
        dsl_receiver_stack: Vec::new(),
        file_enum_variants: FxHashMap::default(),
    };
    if ex.policy.contains(ExtractionPolicy::CONST_TABLES) {
        ex.preseed_module_consts(root);
    }
    ex.visit_top(root, FILE_LOCAL, None, input.is_test, 0);
    ex.resolve_local_calls();
    payload
}

#[derive(Debug, Clone, Copy, Default)]
struct FlowCtx {
    loop_depth: u16,
    cond_depth: u16,
    try_depth: u16,
    catch_depth: u16,
    lock_depth: u16,
    await_depth: u16,
    parallel_depth: u16,
}

type CallableTarget = (String, Option<String>);
type CallableTableMap = FxHashMap<String, Vec<CallableTarget>>;

struct Extractor<'a> {
    arena: &'a UastArena,
    source: &'a str,
    rel_path: &'a str,
    language: &'a str,
    project_name: Option<&'a str>,
    semantics: &'a dyn LanguageSemantics,
    out: &'a mut Layer3FilePayload,
    namespace_stack: Vec<String>,
    config_key_stack: Vec<String>,
    id_counts: FxHashMap<String, u32>,
    module_init_local: Option<LocalNodeIdx>,
    file_loc: u32,
    is_test_file: bool,
    policy: ExtractionPolicy,
    enclosing_type_exported: bool,
    consts_env: FxHashMap<String, String>,
    local_consts_stack: Vec<FxHashMap<String, String>>,
    file_callable_tables: CallableTableMap,
    local_callable_tables_stack: Vec<CallableTableMap>,
    import_aliases: FxHashMap<String, String>,
    imported_symbols: FxHashSet<String>,
    flow: FlowCtx,
    call_arg_flows: FxHashMap<NodeId, String>,
    parallel_call_ids: FxHashSet<NodeId>,
    parallel_awaited_ids: FxHashSet<NodeId>,
    type_param_bounds: Vec<(String, String)>,
    enclosing_type_local: Option<LocalNodeIdx>,
    enclosing_fn_return_type: Option<String>,
    switch_subject_stack: Vec<String>,
    narrowed_vars: Vec<(String, String)>,
    dsl_receiver_stack: Vec<String>,
    file_enum_variants: FxHashMap<String, String>,
}

impl<'a> Extractor<'a> {
    #[inline]
    fn push_generic_bounds_from_span(&mut self, span: ce_uast::TextSpan) {
        let mut start = (span.start_byte as usize).min(self.source.len());
        let mut cap = (span.end_byte as usize)
            .min(self.source.len())
            .min(start.saturating_add(1024));
        while start < cap && !self.source.is_char_boundary(start) {
            start += 1;
        }
        while cap > start && !self.source.is_char_boundary(cap) {
            cap -= 1;
        }
        if start >= cap {
            return;
        }
        let slice = &self.source[start..cap];
        let header = slice.split(['{', ';']).next().unwrap_or(slice);
        for (tp, bound) in extract_generic_bounds_from_header(header) {
            self.type_param_bounds.push((tp, bound));
        }
    }

    fn extract_declared_type_params(&self, span: ce_uast::TextSpan) -> Vec<String> {
        let mut start = (span.start_byte as usize).min(self.source.len());
        let mut cap = (span.end_byte as usize)
            .min(self.source.len())
            .min(start.saturating_add(512));
        while start < cap && !self.source.is_char_boundary(start) {
            start += 1;
        }
        while cap > start && !self.source.is_char_boundary(cap) {
            cap -= 1;
        }
        if start >= cap {
            return Vec::new();
        }
        let slice = &self.source[start..cap];
        let header = slice.split(['{', ';']).next().unwrap_or(slice);
        extract_declared_type_params_from_header(header)
    }

    fn extract_fn_type_alias_params(&self, span: ce_uast::TextSpan) -> Vec<(usize, String)> {
        let mut start = (span.start_byte as usize).min(self.source.len());
        let mut cap = (span.end_byte as usize)
            .min(self.source.len())
            .min(start.saturating_add(1024));
        while start < cap && !self.source.is_char_boundary(start) {
            start += 1;
        }
        while cap > start && !self.source.is_char_boundary(cap) {
            cap -= 1;
        }
        if start >= cap {
            return Vec::new();
        }
        let text = &self.source[start..cap];
        // Find top-level `=` (outside `<...>` generic param list) followed by `(...) =>`.
        let bytes = text.as_bytes();
        let mut angle = 0i32;
        let mut paren = 0i32;
        let mut eq_pos = None;
        for (i, &b) in bytes.iter().enumerate() {
            match b {
                b'<' => angle += 1,
                b'>' => angle = (angle - 1).max(0),
                b'(' => paren += 1,
                b')' => paren = (paren - 1).max(0),
                b'=' if angle == 0
                    && paren == 0
                    && bytes.get(i + 1) != Some(&b'>')
                    && bytes.get(i + 1) != Some(&b'=') =>
                {
                    eq_pos = Some(i);
                    break;
                }
                _ => {}
            }
        }
        let Some(eq) = eq_pos else {
            return Vec::new();
        };
        let rhs = text[eq + 1..].trim();
        let after_open = if let Some(rest) = rhs.strip_prefix('(') {
            rest
        } else if let Some(rest) = rhs.strip_prefix('<') {
            // Generic function type `<T>(c: Context, ...) => ...`
            let mut d = 1i32;
            let mut close_idx = None;
            for (i, b) in rest.bytes().enumerate() {
                match b {
                    b'<' => d += 1,
                    b'>' => {
                        d -= 1;
                        if d == 0 {
                            close_idx = Some(i);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let Some(ci) = close_idx else {
                return Vec::new();
            };
            let after_gen = rest[ci + 1..].trim();
            let Some(r2) = after_gen.strip_prefix('(') else {
                return Vec::new();
            };
            r2
        } else {
            return Vec::new();
        };
        let mut p_depth = 1i32;
        let mut p_close = None;
        for (i, b) in after_open.bytes().enumerate() {
            match b {
                b'(' => p_depth += 1,
                b')' => {
                    p_depth -= 1;
                    if p_depth == 0 {
                        p_close = Some(i);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(pc) = p_close else {
            return Vec::new();
        };
        if !after_open[pc + 1..].trim_start().starts_with("=>") {
            return Vec::new();
        }
        let param_list = &after_open[..pc];
        let mut out = Vec::new();
        for (pos, part) in split_top_level_commas(param_list).into_iter().enumerate() {
            if let Some((_, ty_raw)) = part.split_once(':') {
                let ty = ty_raw.trim();
                let short = strip_generics(ty);
                if is_non_primitive_type(short) {
                    out.push((pos, binding_type_name(ty, self.language)));
                }
            }
        }
        out
    }

    fn extract_union_alias_members(&self, span: ce_uast::TextSpan, self_name: &str) -> Vec<String> {
        let mut start = (span.start_byte as usize).min(self.source.len());
        let mut cap = (span.end_byte as usize)
            .min(self.source.len())
            .min(start.saturating_add(1024));
        while start < cap && !self.source.is_char_boundary(start) {
            start += 1;
        }
        while cap > start && !self.source.is_char_boundary(cap) {
            cap -= 1;
        }
        if start >= cap {
            return Vec::new();
        }
        let text = &self.source[start..cap];
        let Some(eq) = find_top_level_assign_eq(text) else {
            return Vec::new();
        };
        let rhs = text[eq + 1..].trim().trim_end_matches(';').trim();
        if !rhs.contains('|') {
            return Vec::new();
        }
        let mut out = Vec::new();
        for branch in split_top_level_pipes(rhs) {
            let b = branch.trim();
            if b.is_empty() || b.contains("=>") || b.contains('{') || b.ends_with("[]") {
                continue;
            }
            let short = strip_generics(b);
            if short.is_empty()
                || short == self_name
                || !is_non_primitive_type(short)
                || ce_semantics::lexicon::is_transparent_type_wrapper(short)
                || ce_semantics::lexicon::is_generic_collection_container(short)
                || ce_semantics::lexicon::is_generic_map_container(short)
            {
                continue;
            }
            let resolved = self
                .import_aliases
                .get(short)
                .map_or(short, String::as_str)
                .to_owned();
            if !out.contains(&resolved) {
                out.push(resolved);
            }
        }
        out
    }

    fn apply_narrowed_receiver(&self, recv: &str) -> Option<String> {
        if recv.is_empty() || self.narrowed_vars.is_empty() {
            return None;
        }
        if let Some((_, ty)) = self.narrowed_vars.iter().rev().find(|(v, _)| v == recv) {
            return Some(ty.clone());
        }
        if let Some((head, tail)) = recv.split_once('.')
            && let Some((_, ty)) = self.narrowed_vars.iter().rev().find(|(v, _)| v == head)
        {
            return Some(format!("{ty}.{tail}"));
        }
        None
    }

    fn resolve_active_type_param_bound(&self, ty: &str) -> Option<&str> {
        self.type_param_bounds
            .iter()
            .rev()
            .find(|(tp, _)| tp == ty)
            .map(|(_, b)| b.as_str())
    }

    fn effective_policy(&self, in_test_scope: bool) -> ExtractionPolicy {
        if in_test_scope {
            self.policy.for_test_scope()
        } else {
            self.policy
        }
    }

    fn ensure_module_init(&mut self) -> LocalNodeIdx {
        if let Some(idx) = self.module_init_local {
            return idx;
        }
        let fid = self.unique_id(ids::function_id(self.rel_path, "<module_init>"));
        let fn_props = FunctionProps {
            kind: FunctionKind::Function,
            symbol: "<module_init>".to_owned(),
            language: Some(self.language.to_owned()),
            namespace: self.current_namespace(),
            project_name: self.project_name.map(str::to_owned),
            visibility: Visibility::Private,
            is_exported: false,
            is_module_init: true,
            is_test: self.is_test_file,
            start_line: 1,
            end_line: self.file_loc.max(1),
            start_col: 1,
            end_col: 1,
            loc: self.file_loc.max(1),
            cyclomatic_complexity: 1,
            ..Default::default()
        };
        let idx = self.push_node(
            GraphNode::new(fid, "<module_init>", NodeData::Function(fn_props))
                .with_path(self.rel_path)
                .with_file_path(self.rel_path),
        );
        self.push_edge(FILE_LOCAL, idx, RelationshipKind::Contains, EdgeData::None);
        self.module_init_local = Some(idx);
        idx
    }
    fn unique_id(&mut self, base: String) -> String {
        let entry = self.id_counts.entry(base.clone()).or_insert(0);
        *entry += 1;
        if *entry == 1 {
            base
        } else {
            format!("{base}#{}", *entry)
        }
    }

    fn push_node(&mut self, node: GraphNode) -> LocalNodeIdx {
        let idx = LocalNodeIdx((self.out.nodes.len() + 1) as u32);
        self.out.nodes.push(node);
        idx
    }

    fn push_edge(&mut self, from: LocalNodeIdx, to: LocalNodeIdx, kind: RelationshipKind, data: EdgeData) {
        self.out.edges.push(LocalEdge { from, to, kind, data });
    }

    fn current_namespace(&self) -> Option<String> {
        if self.namespace_stack.is_empty() {
            None
        } else {
            Some(self.namespace_stack.join("."))
        }
    }

    fn qualify(&self, enclosing_type: Option<&str>, name: &str) -> String {
        match enclosing_type {
            Some(enc) if !enc.is_empty() => format!("{enc}.{name}"),
            _ => name.to_owned(),
        }
    }

    fn full_symbol(&self, qualified: &str) -> String {
        match self.current_namespace() {
            Some(ns) => format!("{ns}.{qualified}"),
            None => qualified.to_owned(),
        }
    }

    fn visit_top(
        &mut self,
        nid: NodeId,
        parent: LocalNodeIdx,
        enclosing_type: Option<&str>,
        enclosing_is_test: bool,
        depth: usize,
    ) {
        if depth > MAX_AST_DEPTH {
            return;
        }
        let Some(node) = self.arena.get(nid) else {
            return;
        };
        let span = node.span;
        match &node.payload {
            NodePayload::Document { children } => {
                let ns_depth = self.namespace_stack.len();
                for &c in self.arena.children_of(*children) {
                    self.visit_top(c, parent, enclosing_type, enclosing_is_test, depth + 1);
                }
                self.namespace_stack.truncate(ns_depth);
            }
            NodePayload::NamespaceDeclaration {
                name,
                is_file_scoped,
                children,
                ..
            } => {
                let ns = self.arena.slice_trimmed(*name, self.source);
                let pushed = if !ns.is_empty() {
                    self.namespace_stack.push(ns.to_owned());
                    if self.out.file_namespace.is_none() {
                        self.out.file_namespace = self.current_namespace();
                    }
                    true
                } else {
                    false
                };
                let ns_is_test = enclosing_is_test || self.namespace_has_test_annotation(*children);
                for &c in self.arena.children_of(*children) {
                    self.visit_top(c, parent, enclosing_type, ns_is_test, depth + 1);
                }
                if pushed && !*is_file_scoped {
                    self.namespace_stack.pop();
                }
            }
            NodePayload::ImportDeclaration {
                source: imp,
                alias,
                is_reexport,
                specifiers,
                ..
            } => {
                self.extract_import_declaration(
                    span,
                    *imp,
                    *alias,
                    *is_reexport,
                    *specifiers,
                    parent,
                    enclosing_type,
                    enclosing_is_test,
                    depth,
                );
            }
            NodePayload::TypeDeclaration {
                kind,
                name,
                modifiers,
                annotations,
                base_types,
                members,
            } => {
                self.extract_type(
                    span,
                    *kind,
                    *name,
                    *modifiers,
                    *annotations,
                    *base_types,
                    *members,
                    parent,
                    enclosing_type,
                    enclosing_is_test,
                    depth,
                );
            }
            NodePayload::ImplDeclaration {
                target_type,
                trait_type,
                members,
                ..
            } => {
                let target = self.arena.slice_trimmed(*target_type, self.source);
                let enc = if target.is_empty() {
                    enclosing_type.map(str::to_owned)
                } else {
                    Some(target.to_owned())
                };
                let tr = self.arena.slice_trimmed(*trait_type, self.source);
                if !target.is_empty() && !tr.is_empty() {
                    self.out.unresolved_refs.push(LocalUnresolvedRef {
                        source: parent,
                        target_name: tr.to_owned(),
                        receiver: Some(target.to_owned()),
                        kind: RelationshipKind::Implements,
                        line: Some(span.start_line.saturating_add(1)),
                        col: Some(span.start_col.saturating_add(1)),
                        call_props: None,
                    });
                }
                let bounds_mark = self.type_param_bounds.len();
                self.push_generic_bounds_from_span(span);
                for &m in self.arena.children_of(*members) {
                    self.visit_top(m, parent, enc.as_deref(), enclosing_is_test, depth + 1);
                }
                self.type_param_bounds.truncate(bounds_mark);
            }
            NodePayload::FunctionDeclaration {
                kind,
                name,
                receiver_type,
                modifiers,
                annotations,
                parameters,
                return_type,
                body,
            } => {
                self.extract_function(
                    span,
                    *kind,
                    *name,
                    *receiver_type,
                    *modifiers,
                    *annotations,
                    *parameters,
                    *return_type,
                    *body,
                    parent,
                    enclosing_type,
                    enclosing_is_test,
                    depth,
                );
            }
            NodePayload::MemberDeclaration {
                kind,
                name,
                modifiers,
                type_ref,
                initializer,
                annotations,
            } => {
                self.extract_member(
                    span,
                    *kind,
                    *name,
                    *modifiers,
                    *type_ref,
                    *initializer,
                    *annotations,
                    parent,
                    enclosing_type,
                    enclosing_is_test,
                    depth,
                );
            }
            NodePayload::VariableDeclaration {
                name,
                modifiers,
                type_ref,
                initializer,
                ..
            } => {
                self.extract_variable(
                    span,
                    *name,
                    *modifiers,
                    *type_ref,
                    *initializer,
                    parent,
                    enclosing_is_test,
                    depth,
                );
            }
            NodePayload::AssignmentExpression {
                left: Some(lhs),
                right: Some(rhs),
                ..
            } => {
                if self
                    .effective_policy(enclosing_is_test)
                    .contains(ExtractionPolicy::CONST_TABLES)
                {
                    let lhs_text = self.expr_text(*lhs);
                    if !lhs_text.is_empty()
                        && lhs_text
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_')
                        && let Some(val) = self.eval_string_literal(*rhs)
                    {
                        self.record_const_binding(&lhs_text, &val, parent == FILE_LOCAL, false);
                    } else if parent == FILE_LOCAL
                        && let Some(export_name) = lhs_text
                            .strip_prefix("exports.")
                            .or_else(|| lhs_text.strip_prefix("module.exports."))
                        && !export_name.is_empty()
                        && !export_name.contains('.')
                        && let Some(rhs_node) = self.arena.get(*rhs)
                        && let NodePayload::IdentifierExpression { name: rhs_name, .. } =
                            &rhs_node.payload
                    {
                        let target_ident = self.arena.slice_trimmed(*rhs_name, self.source);
                        if !target_ident.is_empty() && target_ident != export_name {
                            self.record_const_binding(export_name, target_ident, true, true);
                        }
                    }
                }
                self.visit_expr(*lhs, parent, enclosing_is_test, depth + 1);
                self.visit_expr(*rhs, parent, enclosing_is_test, depth + 1);
            }
            NodePayload::SqlStatement { operation, raw_sql } => {
                let raw = self.arena.slice_trimmed(*raw_sql, self.source);
                if !raw.is_empty() {
                    self.out.semantics.sql_sites.push(CachedSqlSite {
                        enclosing: parent,
                        operation: map_sql_op(*operation, raw).to_owned(),
                        raw_sql: raw.to_owned(),
                        line: span.start_line.saturating_add(1),
                    });
                }
            }
            NodePayload::UiElement {
                tag_name,
                attributes,
                children,
            } => {
                let tag = self.arena.slice_trimmed(*tag_name, self.source);
                if tag.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
                    self.out.unresolved_refs.push(LocalUnresolvedRef {
                        source: parent,
                        target_name: tag.to_owned(),
                        receiver: None,
                        kind: RelationshipKind::Renders,
                        line: Some(span.start_line.saturating_add(1)),
                        col: Some(span.start_col.saturating_add(1)),
                        call_props: None,
                    });
                }
                for &a in self.arena.children_of(*attributes) {
                    self.visit_expr(a, parent, enclosing_is_test, depth + 1);
                }
                for &c in self.arena.children_of(*children) {
                    self.visit_top(c, parent, enclosing_type, enclosing_is_test, depth + 1);
                }
            }
            NodePayload::KeyValueExpression { key, value } => {
                if self.policy.contains(ExtractionPolicy::CONFIG_KV) {
                    self.extract_config_kv(span.start_line.saturating_add(1), *key, *value, depth);
                }
            }
            NodePayload::CollectionExpression { elements, .. } => {
                for &e in self.arena.children_of(*elements) {
                    self.visit_top(e, parent, enclosing_type, enclosing_is_test, depth + 1);
                }
            }
            NodePayload::SyntaxList { kind, items } => {
                if *kind == SyntaxListKind::TopLevelStatement {
                    self.out.semantics.has_top_level_statements = true;
                    let line = span.start_line.saturating_add(1);
                    self.out.semantics.first_top_level_line = Some(
                        self.out
                            .semantics
                            .first_top_level_line
                            .map_or(line, |prev| prev.min(line)),
                    );
                }
                for &item in self.arena.children_of(*items) {
                    self.visit_top(item, parent, enclosing_type, enclosing_is_test, depth + 1);
                }
            }
            NodePayload::BlockStatement { statements, .. } => {
                for &s in self.arena.children_of(*statements) {
                    self.visit_top(s, parent, enclosing_type, enclosing_is_test, depth + 1);
                }
            }
            _ => {
                self.visit_expr(nid, parent, enclosing_is_test, depth + 1);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn extract_type(
        &mut self,
        span: ce_uast::TextSpan,
        kind: TypeSyntaxKind,
        name_slice: ce_uast::SourceSlice,
        modifiers: SyntaxModifiers,
        annotations: NodeRange,
        base_types: NodeRange,
        members: NodeRange,
        parent: LocalNodeIdx,
        enclosing_type: Option<&str>,
        enclosing_is_test: bool,
        depth: usize,
    ) {
        let name = self.arena.slice_trimmed(name_slice, self.source);
        if name.is_empty() {
            return;
        }
        let qualified = self.qualify(enclosing_type, name);
        let symbol = self.full_symbol(&qualified);
        let tid = self.unique_id(ids::type_id(self.rel_path, &qualified));
        let (start_line, end_line, start_col, end_col, loc) = span_coords(span);
        let vis = map_visibility(modifiers);
        let is_exported = modifiers.contains(SyntaxModifiers::PUBLIC)
            || modifiers.contains(SyntaxModifiers::EXPORT);

        let attr_names = self.collect_annotation_names(annotations);
        let is_test = enclosing_is_test || self.has_test_attr(&attr_names);

        let node = GraphNode::new(
            tid,
            name,
            NodeData::Type(TypeProps {
                kind: map_type_kind(kind),
                symbol,
                language: Some(self.language.to_owned()),
                namespace: self.current_namespace(),
                project_name: self.project_name.map(str::to_owned),
                visibility: vis,
                is_exported,
                is_abstract: modifiers.contains(SyntaxModifiers::ABSTRACT),
                is_static: modifiers.contains(SyntaxModifiers::STATIC),
                is_partial: modifiers.contains(SyntaxModifiers::PARTIAL),
                is_sealed: modifiers.contains(SyntaxModifiers::SEALED),
                is_test,
                is_external: false,
                start_line,
                end_line,
                start_col,
                end_col,
                loc,
                attributes: attr_names,
                implements: Vec::new(),
            }),
        )
        .with_path(self.rel_path)
        .with_file_path(self.rel_path);

        let type_local = self.push_node(node);
        let rel = if parent == FILE_LOCAL {
            RelationshipKind::DeclaresType
        } else {
            RelationshipKind::Declares
        };
        self.push_edge(parent, type_local, rel, EdgeData::None);
        if parent == FILE_LOCAL
            && let Some(enc_ty) = enclosing_type
            && !enc_ty.is_empty()
        {
            self.out.unresolved_refs.push(LocalUnresolvedRef {
                source: type_local,
                target_name: enc_ty.to_owned(),
                receiver: None,
                kind: RelationshipKind::Declares,
                line: Some(start_line),
                col: None,
                call_props: None,
            });
        }
        self.record_decorators(annotations, type_local, parent, name, true, is_test, depth);

        // For Go defined slice/array types (`type errorMsgs []*Error`, `type methodTrees []methodTree`),
        // record the element type under synthetic key `"[]"` so indexing / `range` resolves elements.
        if self.language == "go" && kind == TypeSyntaxKind::TypeAlias {
            let raw_decl = span.slice().as_trimmed(self.source);
            if let Some(after_name) = raw_decl.strip_prefix(name).map(|s| s.trim_start()) {
                let after_eq = after_name.strip_prefix('=').unwrap_or(after_name).trim_start();
                if let Some(elem_raw) = after_eq.strip_prefix("[]").or_else(|| {
                    after_eq
                        .strip_prefix('[')
                        .and_then(|s| s.split_once(']').map(|(_, rest)| rest))
                }) {
                    let elem_ty = elem_raw.trim();
                    let short = strip_generics(elem_ty);
                    if is_non_primitive_type(short) {
                        self.out.var_bindings.push(LocalVarBinding {
                            scope: type_local,
                            var_name: "[]".to_owned(),
                            type_name: binding_type_name(elem_ty, "go"),
                        });
                    }
                }
            }
        }

        let profile = self.semantics.semantic_profile();
        let mut base_names = Vec::new();
        let mut is_db_context = false;
        for &bt in self.arena.children_of(base_types) {
            if let Some(bt_node) = self.arena.get(bt) {
                let (raw_base, is_iface) = match &bt_node.payload {
                    NodePayload::BaseTypeClause { type_ref, is_interface } => {
                (self.type_ref_text(*type_ref), *is_interface)
            }
                    NodePayload::TypeReference { .. } => (self.type_ref_text(bt), false),
                    _ => (String::new(), false),
                };
                if !raw_base.is_empty() {
                    let short = strip_generics(&raw_base);
                    if profile
                        .db_context_bases
                        .iter()
                        .any(|b| b.eq_ignore_ascii_case(short))
                    {
                        is_db_context = true;
                    }
                    base_names.push(raw_base.clone());
                    if self.language == "go" && !is_iface && is_non_primitive_type(short) {
                        self.out.var_bindings.push(LocalVarBinding {
                            scope: type_local,
                            var_name: short.to_owned(),
                            type_name: binding_type_name(&raw_base, self.language),
                        });
                    }
                    let is_non_concrete_decl = matches!(
                        kind,
                        TypeSyntaxKind::Interface
                            | TypeSyntaxKind::Trait
                            | TypeSyntaxKind::Protocol
                    );
                    self.out.semantics.base_types.push(CachedBaseTypeSite {
                        owner: type_local,
                        owner_name: name.to_owned(),
                        base_raw: raw_base.clone(),
                        is_interface: is_iface,
                        is_interface_decl: is_non_concrete_decl,
                        line: bt_node.span.start_line.saturating_add(1),
                    });
                    let base_receiver = {
                        let before = raw_base.split(['<', '(']).next().unwrap_or(&raw_base).trim();
                        before
                            .rsplit_once('.')
                            .or_else(|| before.rsplit_once("::"))
                            .map(|(q, _)| q.trim())
                            .filter(|q| {
                                !q.is_empty()
                                    && q.bytes()
                                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
                            })
                            .map(str::to_owned)
                    };
                    let resolved_base = self
                        .import_aliases
                        .get(short)
                        .map_or(short, String::as_str);
                    self.out.unresolved_refs.push(LocalUnresolvedRef {
                        source: type_local,
                        target_name: resolved_base.to_owned(),
                        receiver: base_receiver,
                        kind: if is_iface {
                            RelationshipKind::Implements
                        } else {
                            RelationshipKind::InheritsFrom
                        },
                        line: Some(bt_node.span.start_line.saturating_add(1)),
                        col: Some(bt_node.span.start_col.saturating_add(1)),
                        call_props: None,
                    });
                }
            }
        }
        if kind == TypeSyntaxKind::TypeAlias {
            let fn_params = if self
                .effective_policy(is_test)
                .contains(ExtractionPolicy::VAR_BINDINGS)
            {
                self.extract_fn_type_alias_params(span)
            } else {
                Vec::new()
            };
            if !fn_params.is_empty() {
                for (pos, param_ty) in fn_params {
                    self.out.var_bindings.push(LocalVarBinding {
                        scope: type_local,
                        var_name: format!("$fnparam:{pos}"),
                        type_name: param_ty,
                    });
                }
            } else {
                for member_ty in self.extract_union_alias_members(span, name) {
                    if !base_names.contains(&member_ty) {
                        base_names.push(member_ty.clone());
                        self.out.unresolved_refs.push(LocalUnresolvedRef {
                            source: type_local,
                            target_name: member_ty,
                            receiver: None,
                            kind: RelationshipKind::InheritsFrom,
                            line: Some(start_line),
                            col: Some(start_col),
                            call_props: None,
                        });
                    }
                }
            }
        }
        if !base_names.is_empty()
            && let Some(gn) = self.out.nodes.get_mut(type_local.index().saturating_sub(1))
            && let NodeData::Type(ref mut tp) = gn.data
        {
            tp.implements = base_names.clone();
        }
        let bean_names = self.collect_named_bean_aliases(annotations);
        if is_db_context || !base_names.is_empty() || !bean_names.is_empty() {
            self.out.type_hints.push((
                type_local,
                TypeScratchHints {
                    is_db_context,
                    framework: None,
                    selector: None,
                    base_types: base_names,
                    bean_names,
                },
            ));
        }

        let prev_type_exp = self.enclosing_type_exported;
        let prev_type_local = self.enclosing_type_local;
        let bounds_mark = self.type_param_bounds.len();
        self.push_generic_bounds_from_span(span);
        if self
            .effective_policy(is_test)
            .contains(ExtractionPolicy::VAR_BINDINGS)
        {
            for tp in self.extract_declared_type_params(span) {
                self.out.var_bindings.push(LocalVarBinding {
                    scope: type_local,
                    var_name: format!("$tdecl:{tp}"),
                    type_name: tp,
                });
            }
        }
        self.enclosing_type_exported = is_exported;
        self.enclosing_type_local = Some(type_local);
        for &m in self.arena.children_of(members) {
            self.visit_top(m, type_local, Some(&qualified), is_test, depth + 1);
        }
        self.type_param_bounds.truncate(bounds_mark);
        self.enclosing_type_local = prev_type_local;
        self.enclosing_type_exported = prev_type_exp;
    }

    #[allow(clippy::too_many_arguments)]
    fn extract_function(
        &mut self,
        span: ce_uast::TextSpan,
        kind: FunctionSyntaxKind,
        name_slice: ce_uast::SourceSlice,
        receiver_slice: ce_uast::SourceSlice,
        modifiers: SyntaxModifiers,
        annotations: NodeRange,
        parameters: NodeRange,
        return_type: Option<NodeId>,
        body: Option<NodeId>,
        parent: LocalNodeIdx,
        enclosing_type: Option<&str>,
        enclosing_is_test: bool,
        depth: usize,
    ) {
        let name = self.arena.slice_trimmed(name_slice, self.source);
        if name.is_empty() {
            if let Some(b) = body {
                self.visit_expr(b, parent, enclosing_is_test, depth + 1);
            }
            return;
        }
        // Auto-property accessors (`get;`, `set;`, `init;`) carry no executable body;
        // the enclosing property is already emitted as a `Member` node.
        if kind == FunctionSyntaxKind::Accessor && body.is_none() {
            return;
        }
        let recv_text = self.arena.slice_trimmed(receiver_slice, self.source);
        let eff_enc = if !recv_text.is_empty() {
            Some(recv_text)
        } else {
            enclosing_type
        };
        let qualified = self.qualify(eff_enc, name);
        let symbol = self.full_symbol(&qualified);
        let fid = self.unique_id(ids::function_id(self.rel_path, &qualified));
        let (start_line, end_line, start_col, end_col, loc) = span_coords(span);
        let vis = map_visibility(modifiers);
        let is_exported = modifiers.contains(SyntaxModifiers::PUBLIC)
            || modifiers.contains(SyntaxModifiers::EXPORT);

        let attr_names = self.collect_annotation_names(annotations);
        let is_test = enclosing_is_test || self.has_test_attr(&attr_names);
        let eff_policy = self.effective_policy(is_test);
        let param_ids = self.arena.children_of(parameters);
        let want_scopes = eff_policy.contains(ExtractionPolicy::SCOPES);
        let (df_return, df_writes, df_summary, body_arg_flows, body_par_calls, body_par_awaited) =
            if want_scopes && let Some(b) = body {
                let param_names: Vec<String> = param_ids
                    .iter()
                    .filter_map(|&pid| {
                        let pn = self.arena.get(pid)?;
                        if let NodePayload::ParameterDeclaration { name, .. } = &pn.payload {
                            let s = self.arena.slice_trimmed(*name, self.source);
                            (!s.is_empty()).then(|| s.to_owned())
                        } else {
                            None
                        }
                    })
                    .collect();
                analyze_fn_dataflow(self.arena, b, self.source, &param_names)
            } else {
                Default::default()
            };
        let resource_targets = if want_scopes && let Some(b) = body {
            self.collect_resource_target_types(b)
        } else {
            FxHashMap::default()
        };
        let ret_str = return_type.map(|r| self.type_ref_text(r)).filter(|s| !s.is_empty());

        let scope_res = if want_scopes {
            body.map(|b| {
                analyze_function_body_scopes_with_profile(
                    self.arena,
                    b,
                    self.source,
                    self.semantics.scope_profile(),
                )
            })
        } else {
            None
        };
        let metrics = scope_res.as_ref().map(|r| r.metrics).unwrap_or_default();
        let cyc = metrics.cyclomatic_complexity.max(1).min(u16::MAX as u32) as u16;
        let cog = metrics.cognitive_complexity.min(u16::MAX as u32) as u16;
        let local_loop = metrics.max_loop_depth.min(u16::MAX as u32) as u16;
        let eff_loop = metrics.effective_loop_depth.min(u16::MAX as u32) as u16;

        let fn_props = FunctionProps {
            kind: map_fn_kind(kind),
            symbol,
            language: Some(self.language.to_owned()),
            namespace: self.current_namespace(),
            project_name: self.project_name.map(str::to_owned),
            visibility: vis,
            is_exported,
            is_async: modifiers.contains(SyntaxModifiers::ASYNC),
            is_static: modifiers.contains(SyntaxModifiers::STATIC),
            is_unsafe: modifiers.contains(SyntaxModifiers::UNSAFE),
            is_abstract: modifiers.contains(SyntaxModifiers::ABSTRACT),
            is_module_init: name == "<module_init>",
            is_test,
            start_line,
            end_line,
            start_col,
            end_col,
            loc,
            parameter_count: param_ids.len().min(u16::MAX as usize) as u16,
            return_type: ret_str.clone(),
            cyclomatic_complexity: cyc,
            cognitive_complexity: cog,
            caller_loop_depth: 0,
            effective_loop_depth: eff_loop.max(local_loop),
            has_empty_catch: metrics.has_empty_catch,
            magic_number_count: metrics.magic_number_count.min(u16::MAX as u32) as u16,
            string_match_arms: metrics.string_match_arms.min(u16::MAX as u32) as u16,
            attributes: attr_names,
            max_loop_depth: local_loop,
            loop_await_count: metrics.loop_await_count.min(u16::MAX as u32) as u16,
            max_nesting_depth: metrics.max_nesting_depth.min(u16::MAX as u32) as u16,
            loop_linear_scan_count: metrics.loop_linear_scan_count.min(u16::MAX as u32) as u16,
            has_unpartitioned_loop: metrics.has_unpartitioned_loop,
            df_summary,
            df_return,
            df_writes,
            ..Default::default()
        };

        let fn_local = self.push_node(
            GraphNode::new(fid.clone(), name, NodeData::Function(fn_props))
                .with_path(self.rel_path)
                .with_file_path(self.rel_path),
        );
        let rel = if parent == FILE_LOCAL {
            RelationshipKind::Contains
        } else if self
            .out
            .nodes
            .get(parent.index().saturating_sub(1))
            .is_some_and(|n| matches!(n.data, NodeData::Function(_)))
        {
            RelationshipKind::Declares
        } else {
            RelationshipKind::HasMethod
        };
        self.push_edge(parent, fn_local, rel, EdgeData::None);
        self.record_decorators(annotations, fn_local, parent, name, false, is_test, depth);

        if let Some(rt) = ret_str {
            if self.language == "go" && eff_policy.contains(ExtractionPolicy::VAR_BINDINGS) {
                for (rname, rtype) in ce_semantics::go::extract_go_named_returns(&rt) {
                    let short = strip_generics(&rtype);
                    if is_non_primitive_type(short) {
                        self.out.var_bindings.push(LocalVarBinding {
                            scope: fn_local,
                            var_name: rname,
                            type_name: binding_type_name(&rtype, "go"),
                        });
                    }
                }
            }
            let short = strip_generics(&rt);
            if is_non_primitive_type(short) {
                self.out.unresolved_refs.push(LocalUnresolvedRef {
                    source: fn_local,
                    target_name: short.to_owned(),
                    receiver: None,
                    kind: RelationshipKind::UsesType,
                    line: Some(start_line),
                    col: Some(start_col),
                    call_props: None,
                });
            }
        }

        let csharp_ext_receiver: Option<String> = if self.language == "csharp"
            && modifiers.contains(SyntaxModifiers::STATIC)
            && let Some(&first_pid) = param_ids.first()
            && let Some(pn) = self.arena.get(first_pid)
            && pn.span.slice().as_trimmed(self.source).starts_with("this ")
            && let NodePayload::ParameterDeclaration {
                type_ref: Some(tr), ..
            } = &pn.payload
        {
            let dt = self.type_ref_text(*tr);
            let short = strip_generics(&dt);
            (!short.is_empty()).then(|| short.to_owned())
        } else {
            None
        };
        let is_csharp_ext = csharp_ext_receiver.is_some();
        let is_kotlin_ext = self.language == "kotlin" && !recv_text.is_empty();
        let is_extension = is_csharp_ext || is_kotlin_ext;
        let eff_receiver = if let Some(cs_recv) = csharp_ext_receiver {
            Some(cs_recv)
        } else if !recv_text.is_empty() {
            let clean_recv = binding_type_name(recv_text, self.language);
            (!clean_recv.is_empty()).then_some(clean_recv)
        } else if parent == FILE_LOCAL {
            enclosing_type.filter(|s| !s.is_empty()).map(str::to_owned)
        } else {
            None
        };
        if is_kotlin_ext && eff_policy.contains(ExtractionPolicy::VAR_BINDINGS) {
            let bound = binding_type_name(recv_text, self.language);
            let short = strip_generics(recv_text).trim_end_matches('?').trim();
            if is_non_primitive_type(short) && !bound.is_empty() {
                self.out.var_bindings.push(LocalVarBinding {
                    scope: fn_local,
                    var_name: "this".to_owned(),
                    type_name: bound,
                });
            }
        }
        if local_loop > 0 || eff_receiver.is_some() || is_extension {
            self.out.fn_hints.push((
                fn_local,
                FunctionScratchHints {
                    is_extension,
                    receiver_type: eff_receiver,
                    trait_name: None,
                    local_max_loop_depth: local_loop,
                },
            ));
        }

        // Generic type-parameter bounds from enclosing type/impl + this function's signature.
        let fn_bounds_mark = self.type_param_bounds.len();
        self.push_generic_bounds_from_span(span);
        if eff_policy.contains(ExtractionPolicy::VAR_BINDINGS) && !self.type_param_bounds.is_empty()
        {
            let mut seen_tp: FxHashSet<&str> = FxHashSet::default();
            for (tp, bound_ty) in self.type_param_bounds.iter().rev() {
                if seen_tp.insert(tp.as_str()) {
                    self.out.var_bindings.push(LocalVarBinding {
                        scope: fn_local,
                        var_name: format!("$tparam:{tp}"),
                        type_name: bound_ty.clone(),
                    });
                }
            }
        }

        // Parameters
        for (pos, &pid) in param_ids.iter().enumerate() {
            if let Some(pn) = self.arena.get(pid)
                && let NodePayload::ParameterDeclaration {
                    name: pname_s,
                    passing_mode,
                    type_ref,
                    default_value,
                    annotations: p_ann,
                    ..
                } = &pn.payload
            {
                let pname = self.arena.slice_trimmed(*pname_s, self.source);
                if pname.is_empty() {
                    continue;
                }
                let ptype = type_ref
                    .map(|t| self.type_ref_text(t))
                    .filter(|s| !s.is_empty());
                if eff_policy.contains(ExtractionPolicy::PARAMETERS) {
                    let nature = self.semantics.classify_parameter_nature(pname, ptype.as_deref());
                    let pattrs = self.collect_annotation_names(*p_ann);
                    let position = pos.min(u16::MAX as usize) as u16;
                    let param_node_id = self.unique_id(ids::parameter_id(&fid, position, pname));
                    let param_local = self.push_node(
                        GraphNode::new(
                            param_node_id,
                            pname,
                            NodeData::Parameter(ParameterProps {
                                position,
                                data_type: ptype.clone(),
                                passing_mode: Some(format!("{passing_mode:?}").to_ascii_lowercase()),
                                has_default: default_value.is_some(),
                                nature,
                                attributes: pattrs,
                            }),
                        )
                        .with_file_path(self.rel_path),
                    );
                    self.push_edge(
                        fn_local,
                        param_local,
                        RelationshipKind::HasParameter,
                        EdgeData::None,
                    );
                    self.record_decorator_literals(*p_ann, fn_local, is_test);
                    self.record_param_decorators(*p_ann, fn_local, position, pname, ptype.as_deref());
                    self.out.fn_params.push(LocalFnParam {
                        function: fn_local,
                        position,
                        name: pname.to_owned(),
                        data_type: ptype.clone(),
                        nature,
                    });
                }
                if self.language == "python"
                    && pos == 0
                    && pname == "cls"
                    && ptype.is_none()
                    && eff_policy.contains(ExtractionPolicy::VAR_BINDINGS)
                    && let Some(enc_ty) = enclosing_type
                {
                    let short_enc = enc_ty.rsplit('.').next().unwrap_or(enc_ty).trim();
                    if is_non_primitive_type(short_enc) {
                        self.out.var_bindings.push(LocalVarBinding {
                            scope: fn_local,
                            var_name: "cls".to_owned(),
                            type_name: short_enc.to_owned(),
                        });
                    }
                }
                if ptype.is_none()
                    && eff_policy.contains(ExtractionPolicy::VAR_BINDINGS)
                    && let Some(ref outer_ret) = self.enclosing_fn_return_type
                {
                    self.out.var_bindings.push(LocalVarBinding {
                        scope: fn_local,
                        var_name: pname.to_owned(),
                        type_name: format!("$fnparam:{outer_ret}:{pos}"),
                    });
                }
                if let Some(ref dt) = ptype {
                    let py_class_inner = if self.language == "python" {
                        unwrap_python_class_type_annotation(dt)
                    } else {
                        None
                    };
                    let eff_dt = py_class_inner.unwrap_or(dt.as_str());
                    let short = strip_generics(eff_dt);
                    let bound_ty = self
                        .resolve_active_type_param_bound(short)
                        .map(str::to_owned)
                        .unwrap_or_else(|| binding_type_name(eff_dt, self.language));
                    if is_non_primitive_type(short) {
                        if eff_policy.contains(ExtractionPolicy::VAR_BINDINGS) {
                            self.out.var_bindings.push(LocalVarBinding {
                                scope: fn_local,
                                var_name: pname.to_owned(),
                                type_name: bound_ty,
                            });
                        }
                        self.out.unresolved_refs.push(LocalUnresolvedRef {
                            source: fn_local,
                            target_name: short.to_owned(),
                            receiver: None,
                            kind: RelationshipKind::UsesType,
                            line: Some(pn.span.start_line.saturating_add(1)),
                            col: Some(pn.span.start_col.saturating_add(1)),
                            call_props: None,
                        });
                    }
                    if eff_policy.contains(ExtractionPolicy::VAR_BINDINGS)
                        && let Some(elem_ty) = extract_collection_element_type(dt, self.language)
                    {
                        self.out.var_bindings.push(LocalVarBinding {
                            scope: fn_local,
                            var_name: format!("{pname}[]"),
                            type_name: elem_ty,
                        });
                    }
                    if eff_policy.contains(ExtractionPolicy::VAR_BINDINGS) {
                        if let Some(dsl_recv) = extract_dsl_receiver_type(dt, self.language) {
                            self.out.var_bindings.push(LocalVarBinding {
                                scope: fn_local,
                                var_name: "$dslparam".to_owned(),
                                type_name: dsl_recv,
                            });
                        }
                        let cb_params = extract_callback_param_types(dt, self.language);
                        if !cb_params.is_empty() && (!is_csharp_ext || pos > 0) {
                            let call_pos = if is_csharp_ext { pos - 1 } else { pos };
                            for (p_pos, cb_ty) in cb_params {
                                self.out.var_bindings.push(LocalVarBinding {
                                    scope: fn_local,
                                    var_name: format!("$cbparam:{call_pos}:{p_pos}"),
                                    type_name: cb_ty,
                                });
                            }
                        }
                    }
                    let mut nested = Vec::new();
                    if let Some(tr_id) = *type_ref {
                        self.collect_type_ref_args(tr_id, &mut nested, 0);
                    }
                    collect_bracket_type_args(dt, &mut nested);
                    for arg_ty in nested {
                        let clean = strip_generics(&arg_ty);
                        if !clean.is_empty() && clean != short && is_non_primitive_type(clean) {
                            self.out.unresolved_refs.push(LocalUnresolvedRef {
                                source: fn_local,
                                target_name: clean.to_owned(),
                                receiver: None,
                                kind: RelationshipKind::UsesType,
                                line: Some(pn.span.start_line.saturating_add(1)),
                                col: Some(pn.span.start_col.saturating_add(1)),
                                call_props: None,
                            });
                        }
                    }
                }
            }
        }

        // Control-flow scopes computed once from the same `UastArena`:
        // `Function -[:DECLARES]-> Scope` for top-level scopes, `Scope -[:CONTAINS]-> Scope` for nested scopes.
        if let Some(res) = scope_res {
            let mut scope_stack: Vec<(u32, LocalNodeIdx)> = Vec::new();
            for (seq, sc) in res.scopes.into_iter().enumerate() {
                let s_id = ids::scope_id(&fid, sc.scope_kind.as_str(), sc.start_line, seq as u32);
                let loc = sc.end_line.saturating_sub(sc.start_line).saturating_add(1);
                let sc_depth = sc.depth;
                let target_type = if sc.scope_kind == UastScopeKind::Resource {
                    resource_targets.get(&sc.start_line).cloned()
                } else {
                    None
                };
                let s_local = self.push_node(
                    GraphNode::new(
                        s_id,
                        sc.scope_name,
                        NodeData::Scope(ScopeProps {
                            kind: map_scope_kind(sc.scope_kind),
                            depth: sc_depth.min(u16::MAX as u32) as u16,
                            start_line: sc.start_line,
                            end_line: sc.end_line,
                            loc,
                            is_empty: sc.is_empty,
                            has_comment: sc.has_comment,
                            has_linear_scan: sc.linear_scan_count > 0,
                            statement_count: Some(sc.statement_count),
                            loop_depth: Some(sc.loop_depth),
                            await_count: Some(sc.await_count),
                            target_type,
                            exception_type: sc.exception_type,
                        }),
                    )
                    .with_file_path(self.rel_path),
                );
                while let Some(&(top_depth, _)) = scope_stack.last() {
                    if top_depth < sc_depth {
                        break;
                    }
                    scope_stack.pop();
                }
                if let Some(&(_, parent_scope)) = scope_stack.last() {
                    self.push_edge(parent_scope, s_local, RelationshipKind::Contains, EdgeData::None);
                } else {
                    self.push_edge(fn_local, s_local, RelationshipKind::Declares, EdgeData::None);
                }
                scope_stack.push((sc_depth, s_local));
            }
        }

        if let Some(b) = body {
            if !is_test
                && !self.is_test_file
                && !self.out.is_generated
                && self
                    .arena
                    .get(b)
                    .is_some_and(|bn| !matches!(bn.payload, NodePayload::BlockStatement { .. }))
            {
                let ret_val = crate::provenance::lower_uast_value_expr(
                    self.arena,
                    self.source,
                    b,
                    0,
                );
                if !ret_val.is_unknown() {
                    self.out.provenance.return_exprs.push((fn_local, ret_val));
                }
            }
            if eff_policy.contains(ExtractionPolicy::CONST_TABLES)
                && param_ids.is_empty()
                && enclosing_type.is_none()
            {
                self.try_record_getter_const(name, b, is_exported);
            }
            let prev_flow = self.flow;
            let prev_arg_flows = std::mem::replace(&mut self.call_arg_flows, body_arg_flows);
            let prev_par = std::mem::replace(&mut self.parallel_call_ids, body_par_calls);
            let prev_par_aw = std::mem::replace(&mut self.parallel_awaited_ids, body_par_awaited);
            let next_ret_ty = return_type.map(|rt| {
                let raw = self.type_ref_text(rt);
                binding_type_name(&raw, self.language)
            }).filter(|s| !s.is_empty() && is_non_primitive_type(strip_generics(s)));
            let prev_fn_ret = std::mem::replace(&mut self.enclosing_fn_return_type, next_ret_ty);
            self.flow = FlowCtx::default();
            self.local_consts_stack.push(FxHashMap::default());
            self.local_callable_tables_stack.push(FxHashMap::default());
            self.visit_expr(b, fn_local, is_test, depth + 1);
            self.local_callable_tables_stack.pop();
            self.local_consts_stack.pop();
            self.enclosing_fn_return_type = prev_fn_ret;
            self.flow = prev_flow;
            self.call_arg_flows = prev_arg_flows;
            self.parallel_call_ids = prev_par;
            self.parallel_awaited_ids = prev_par_aw;
        }
        self.type_param_bounds.truncate(fn_bounds_mark);
    }

    #[allow(clippy::too_many_arguments)]
    fn extract_member(
        &mut self,
        span: ce_uast::TextSpan,
        kind: MemberSyntaxKind,
        name_slice: ce_uast::SourceSlice,
        modifiers: SyntaxModifiers,
        type_ref: Option<NodeId>,
        initializer: Option<NodeId>,
        annotations: NodeRange,
        parent: LocalNodeIdx,
        enclosing_type: Option<&str>,
        enclosing_is_test: bool,
        depth: usize,
    ) {
        let name = self.arena.slice_trimmed(name_slice, self.source);
        if name.is_empty() {
            // Field declarations (e.g. C# `private readonly Foo bar;`, `int a, b;`) wrap one or
            // more `VariableDeclaration` children inside `initializer` while keeping `MemberDecl.name` empty.
            if let Some(init_id) = initializer {
                let mut var_ids: Vec<NodeId> = Vec::new();
                if let Some(init_node) = self.arena.get(init_id) {
                    match &init_node.payload {
                        NodePayload::VariableDeclaration { .. } => var_ids.push(init_id),
                        NodePayload::SyntaxList { items, .. } => {
                            for &cid in self.arena.children_of(*items) {
                                if let Some(cn) = self.arena.get(cid)
                                    && matches!(cn.payload, NodePayload::VariableDeclaration { .. })
                                {
                                    var_ids.push(cid);
                                }
                            }
                        }
                        _ => {}
                    }
                }
                for vid in var_ids {
                    if let Some(vn) = self.arena.get(vid)
                        && let NodePayload::VariableDeclaration {
                            name: vname,
                            modifiers: vmods,
                            type_ref: vtr,
                            initializer: vinit,
                            ..
                        } = vn.payload
                    {
                        let vspan = vn.span;
                        self.extract_member(
                            vspan,
                            kind,
                            vname,
                            modifiers.union(vmods),
                            type_ref.or(vtr),
                            vinit,
                            annotations,
                            parent,
                            enclosing_type,
                            enclosing_is_test,
                            depth + 1,
                        );
                    }
                }
            }
            return;
        }
        let qualified = self.qualify(enclosing_type, name);
        let symbol = self.full_symbol(&qualified);
        let (start_line, end_line, _, _, loc) = span_coords(span);
        let mid = self.unique_id(ids::member_id(self.rel_path, &qualified, start_line));
        let dt = type_ref
            .map(|t| self.type_ref_text(t))
            .filter(|s| !s.is_empty());
        let is_upper_const = name.len() >= 2
            && name
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
            && name.bytes().any(|b| b.is_ascii_uppercase());
        let is_const = matches!(kind, MemberSyntaxKind::Constant | MemberSyntaxKind::EnumMember)
            || modifiers.contains(SyntaxModifiers::CONST);
        let is_const_like = is_const
            || is_upper_const
            || modifiers.contains(SyntaxModifiers::STATIC)
            || modifiers.contains(SyntaxModifiers::READONLY)
            || parent == FILE_LOCAL;
        let init_preview = initializer.and_then(|i| self.clean_member_init_preview(i));
        let str_lits = initializer.map_or(0, |i| self.count_string_literals(i, 0));
        let attrs = self.collect_annotation_names(annotations);

        if self
            .effective_policy(enclosing_is_test)
            .contains(ExtractionPolicy::CONST_TABLES)
            && let Some(init_id) = initializer
        {
            let is_exp = modifiers.contains(SyntaxModifiers::PUBLIC)
                || modifiers.contains(SyntaxModifiers::EXPORT)
                || self.enclosing_type_exported
                || (modifiers.contains(SyntaxModifiers::READONLY)
                    && !modifiers.contains(SyntaxModifiers::PRIVATE)
                    && !modifiers.contains(SyntaxModifiers::PROTECTED));
            if is_const_like {
                if let Some(val) = self.eval_string_literal(init_id) {
                    self.record_const_binding(name, &val, true, is_exp);
                    if enclosing_type.is_some() {
                        self.record_const_binding(&qualified, &val, true, is_exp);
                    }
                } else if let Some(val) = self.eval_single_string_arg_call(init_id) {
                    self.record_call_derived_const_binding(name, &val, is_exp);
                    if enclosing_type.is_some() {
                        self.record_call_derived_const_binding(&qualified, &val, is_exp);
                    }
                } else {
                    self.record_object_consts(name, init_id, true, is_exp, 0);
                    if enclosing_type.is_some() {
                        self.record_object_consts(&qualified, init_id, true, is_exp, 0);
                    }
                }
            }
        }

        let m_local = self.push_node(
            GraphNode::new(
                mid,
                name,
                NodeData::Member(MemberProps {
                    kind: map_member_kind(kind),
                    symbol,
                    language: Some(self.language.to_owned()),
                    project_name: self.project_name.map(str::to_owned),
                    visibility: map_visibility(modifiers),
                    data_type: dt.clone(),
                    is_static: modifiers.contains(SyntaxModifiers::STATIC),
                    is_constant: is_const,
                    is_readonly: modifiers.contains(SyntaxModifiers::READONLY),
                    is_test: enclosing_is_test,
                    start_line,
                    end_line,
                    loc,
                    string_literal_count: str_lits.min(u16::MAX as u32) as u16,
                    initializer_preview: init_preview,
                    attributes: attrs,
                }),
            )
            .with_path(self.rel_path)
            .with_file_path(self.rel_path),
        );
        self.push_edge(parent, m_local, RelationshipKind::HasMember, EdgeData::None);
        self.record_decorators(
            annotations,
            m_local,
            parent,
            name,
            false,
            enclosing_is_test,
            depth,
        );

        let mut bound_member_var = false;
        if kind == MemberSyntaxKind::EnumMember
            && self
                .effective_policy(enclosing_is_test)
                .contains(ExtractionPolicy::VAR_BINDINGS)
        {
            if let Some(payload_ty) =
                extract_tuple_variant_payload(span.slice().as_trimmed(self.source), self.language)
            {
                if let Some(enc) = enclosing_type {
                    let short_enc = enc.rsplit('.').next().unwrap_or(enc).trim();
                    if !short_enc.is_empty() {
                        self.file_enum_variants
                            .insert(format!("{short_enc}::{name}"), payload_ty.clone());
                    }
                }
                self.file_enum_variants
                    .entry(name.to_owned())
                    .and_modify(|existing| {
                        if *existing != payload_ty {
                            existing.clear();
                        }
                    })
                    .or_insert_with(|| payload_ty.clone());
                self.out.var_bindings.push(LocalVarBinding {
                    scope: parent,
                    var_name: format!("$variant:{name}"),
                    type_name: payload_ty,
                });
            } else if self.language == "rust"
                && let Some(init_id) = initializer
                && let Some(init_node) = self.arena.get(init_id)
                && let NodePayload::SyntaxList { items, .. } = &init_node.payload
            {
                let short_enc = enclosing_type
                    .map(|enc| enc.rsplit('.').next().unwrap_or(enc).trim())
                    .filter(|s| !s.is_empty());
                for &fid in self.arena.children_of(*items) {
                    if let Some(fnode) = self.arena.get(fid)
                        && let NodePayload::MemberDeclaration {
                            name: fn_slice,
                            type_ref: Some(ftr),
                            ..
                        } = &fnode.payload
                    {
                        let fname = self.arena.slice_trimmed(*fn_slice, self.source);
                        if fname.is_empty() {
                            continue;
                        }
                        let fdt = self.type_ref_text(*ftr);
                        let fshort = strip_generics(&fdt);
                        if !is_non_primitive_type(fshort) {
                            continue;
                        }
                        let fty = binding_type_name(&fdt, self.language);
                        if let Some(enc) = short_enc {
                            self.file_enum_variants
                                .insert(format!("{enc}::{name}::{fname}"), fty.clone());
                        }
                        self.file_enum_variants
                            .entry(format!("{name}::{fname}"))
                            .and_modify(|existing| {
                                if *existing != fty {
                                    existing.clear();
                                }
                            })
                            .or_insert_with(|| fty.clone());
                        self.out.var_bindings.push(LocalVarBinding {
                            scope: parent,
                            var_name: format!("$vfield:{name}:{fname}"),
                            type_name: fty,
                        });
                    }
                }
            }
        }
        let mut is_python_class_ref_dt = false;
        if let Some(raw_dt) = dt {
            self.out.semantics.member_types.push(CachedMemberTypeSite {
                owner: parent,
                member: m_local,
                member_name: name.to_owned(),
                type_raw: raw_dt.clone(),
                line: start_line,
            });
            let py_class_inner = if self.language == "python" {
                unwrap_python_class_type_annotation(&raw_dt)
            } else {
                None
            };
            if let Some(inner) = py_class_inner {
                is_python_class_ref_dt = true;
                let short_inner = strip_generics(inner);
                if is_non_primitive_type(short_inner) {
                    bound_member_var = true;
                    self.out.var_bindings.push(LocalVarBinding {
                        scope: parent,
                        var_name: name.to_owned(),
                        type_name: binding_type_name(inner, self.language),
                    });
                }
            }
            let short = strip_generics(&raw_dt);
            let bound_ty = binding_type_name(&raw_dt, self.language);
            if is_non_primitive_type(short) {
                if !bound_member_var {
                    bound_member_var = true;
                    self.out.var_bindings.push(LocalVarBinding {
                        scope: parent,
                        var_name: name.to_owned(),
                        type_name: bound_ty,
                    });
                }
                self.out.unresolved_refs.push(LocalUnresolvedRef {
                    source: m_local,
                    target_name: short.to_owned(),
                    receiver: None,
                    kind: RelationshipKind::OfType,
                    line: Some(start_line),
                    col: None,
                    call_props: None,
                });
            }
            if let Some(elem_ty) = extract_collection_element_type(&raw_dt, self.language) {
                self.out.var_bindings.push(LocalVarBinding {
                    scope: parent,
                    var_name: format!("{name}[]"),
                    type_name: elem_ty,
                });
            }
        }

        if let Some(init_id) = initializer {
            if self
                .effective_policy(enclosing_is_test)
                .contains(ExtractionPolicy::VAR_BINDINGS)
            {
                if self.language == "python"
                    && let Some(init_node) = self.arena.get(init_id)
                    && let NodePayload::IdentifierExpression { name: id_slice, .. } =
                        &init_node.payload
                {
                    let init_ident = self.arena.slice_trimmed(*id_slice, self.source);
                    if looks_like_class_ident(init_ident) && (!bound_member_var || is_python_class_ref_dt) {
                        self.out.var_bindings.push(LocalVarBinding {
                            scope: parent,
                            var_name: name.to_owned(),
                            type_name: init_ident.to_owned(),
                        });
                        bound_member_var = true;
                    }
                }
                if !bound_member_var {
                    if let Some(ctor_ty) = self.inferred_constructor_type(init_id) {
                        self.out.var_bindings.push(LocalVarBinding {
                            scope: parent,
                            var_name: name.to_owned(),
                            type_name: ctor_ty,
                        });
                    } else if let Some(call_marker) = self.concise_call_expr_marker(init_id) {
                        self.out.var_bindings.push(LocalVarBinding {
                            scope: parent,
                            var_name: name.to_owned(),
                            type_name: call_marker,
                        });
                    }
                }
            }
            if !enclosing_is_test
                && !self.is_test_file
                && !self.out.is_generated
                && parent != FILE_LOCAL
            {
                let init_val = crate::provenance::lower_uast_value_expr(
                    self.arena,
                    self.source,
                    init_id,
                    0,
                );
                if !init_val.is_unknown() {
                    self.out
                        .provenance
                        .field_writes
                        .push((parent, name.to_owned(), init_val));
                }
            }
            self.visit_expr(init_id, parent, enclosing_is_test, depth + 1);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn extract_variable(
        &mut self,
        span: ce_uast::TextSpan,
        name_slice: ce_uast::SourceSlice,
        modifiers: SyntaxModifiers,
        type_ref: Option<NodeId>,
        initializer: Option<NodeId>,
        enclosing: LocalNodeIdx,
        enclosing_is_test: bool,
        depth: usize,
    ) {
        let name = self.arena.slice_trimmed(name_slice, self.source);
        if name.is_empty() {
            return;
        }
        let self_field_target = self.enclosing_type_local.zip(
            name.strip_prefix("self.")
                .or_else(|| name.strip_prefix("this."))
                .filter(|f| !f.is_empty() && !f.contains('.')),
        );
        let (bind_scope, bind_name) = match self_field_target {
            Some((owner_ty, field)) => (owner_ty, field),
            None => (enclosing, name),
        };
        let is_const = modifiers.contains(SyntaxModifiers::CONST);
        let mut bound_var_type = false;
        if let Some(tr) = type_ref {
            let dt = self.type_ref_text(tr);
            let short = strip_generics(&dt);
            if is_non_primitive_type(short) {
                bound_var_type = true;
                self.out.var_bindings.push(LocalVarBinding {
                    scope: bind_scope,
                    var_name: bind_name.to_owned(),
                    type_name: binding_type_name(&dt, self.language),
                });
            }
            if let Some(elem_ty) = extract_collection_element_type(&dt, self.language) {
                self.out.var_bindings.push(LocalVarBinding {
                    scope: bind_scope,
                    var_name: format!("{bind_name}[]"),
                    type_name: elem_ty,
                });
            }
        }
        if !bound_var_type && let Some(init_id) = initializer {
            if let Some(ctor_ty) = self.inferred_constructor_type(init_id) {
                self.out.var_bindings.push(LocalVarBinding {
                    scope: bind_scope,
                    var_name: bind_name.to_owned(),
                    type_name: ctor_ty,
                });
            } else if let Some(lambda_ret_ty) = self.inferred_lambda_return_type(init_id) {
                self.out.var_bindings.push(LocalVarBinding {
                    scope: bind_scope,
                    var_name: format!("{bind_name}()"),
                    type_name: lambda_ret_ty,
                });
            } else if let Some(container_ty) = self.inferred_builtin_container_type(init_id) {
                self.out.var_bindings.push(LocalVarBinding {
                    scope: bind_scope,
                    var_name: bind_name.to_owned(),
                    type_name: container_ty.to_owned(),
                });
            } else if let Some(NodePayload::TypeCastExpression {
                target_type: Some(tr),
                ..
            }) = self.arena.get(init_id).map(|n| &n.payload)
            {
                let dt = self.type_ref_text(*tr);
                let short = strip_generics(&dt);
                if is_non_primitive_type(short) {
                    self.out.var_bindings.push(LocalVarBinding {
                        scope: bind_scope,
                        var_name: bind_name.to_owned(),
                        type_name: binding_type_name(&dt, self.language),
                    });
                }
            } else if let Some(call_marker) = self.concise_call_expr_marker(init_id) {
                self.out.var_bindings.push(LocalVarBinding {
                    scope: bind_scope,
                    var_name: bind_name.to_owned(),
                    type_name: call_marker,
                });
            } else if let Some(NodePayload::IndexExpression { object: Some(obj), .. }) =
                self.arena.get(init_id).map(|n| &n.payload)
            {
                let obj_txt = self.expr_text(*obj);
                if !obj_txt.is_empty()
                    && obj_txt.len() <= 200
                    && !obj_txt.contains('(')
                    && !obj_txt.contains("=>")
                {
                    self.out.var_bindings.push(LocalVarBinding {
                        scope: bind_scope,
                        var_name: bind_name.to_owned(),
                        type_name: format!("{obj_txt}[]"),
                    });
                }
            } else if matches!(
                self.arena.get(init_id).map(|n| &n.payload),
                Some(
                    NodePayload::IndexExpression { .. }
                        | NodePayload::MemberAccessExpression { .. }
                        | NodePayload::IdentifierExpression { .. }
                )
            ) {
                let raw_init = self.expr_text(init_id);
                if !raw_init.is_empty()
                    && raw_init.len() <= 200
                    && !raw_init.contains('(')
                    && !raw_init.contains("=>")
                {
                    self.out.var_bindings.push(LocalVarBinding {
                        scope: bind_scope,
                        var_name: bind_name.to_owned(),
                        type_name: raw_init,
                    });
                }
            }
            if self_field_target.is_none() {
                self.record_callable_table_binding(name, init_id, enclosing == FILE_LOCAL);
            }
        }

        if let Some(init_id) = initializer
            && let Some(init_node) = self.arena.get(init_id)
            && let NodePayload::FunctionDeclaration {
                kind,
                name: fn_name,
                receiver_type,
                modifiers: fn_mods,
                annotations,
                parameters,
                return_type,
                body,
            } = &init_node.payload
            && self.arena.slice_trimmed(*fn_name, self.source).is_empty()
        {
            let init_span = init_node.span;
            let var_ann_ret = type_ref.map(|tr| {
                let raw = self.type_ref_text(tr);
                binding_type_name(&raw, self.language)
            }).filter(|s| !s.is_empty() && is_non_primitive_type(strip_generics(s)));
            let prev_fn_ret = if var_ann_ret.is_some() {
                Some(std::mem::replace(&mut self.enclosing_fn_return_type, var_ann_ret))
            } else {
                None
            };
            self.extract_function(
                init_span,
                *kind,
                name_slice,
                *receiver_type,
                modifiers.union(*fn_mods),
                *annotations,
                *parameters,
                *return_type,
                *body,
                enclosing,
                None,
                enclosing_is_test,
                depth + 1,
            );
            if let Some(prev) = prev_fn_ret {
                self.enclosing_fn_return_type = prev;
            }
            return;
        }

        // Emit module-level variable/constant declarations (`enclosing == FILE_LOCAL`) and
        // semantically meaningful function-local constants (`UPPER_CASE` or explicitly-typed `const`)
        // as `Member` nodes (excluding callable initializers, which are emitted as `Function`).
        let is_callable_init = initializer
            .and_then(|id| self.arena.get(id))
            .is_some_and(|n| {
                matches!(
                    n.payload,
                    NodePayload::FunctionDeclaration { .. } | NodePayload::LambdaExpression { .. }
                )
            });
        let dt = type_ref
            .map(|t| self.type_ref_text(t))
            .filter(|s| !s.is_empty());
        let is_upper_const = name.len() >= 2
            && name
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
            && name.bytes().any(|b| b.is_ascii_uppercase());
        let enclosing_is_fn = enclosing != FILE_LOCAL
            && self
                .out
                .nodes
                .get((enclosing.0 - 1) as usize)
                .is_some_and(|n| n.kind() == ce_ontology::NodeKind::Function);
        let emit_member = !is_callable_init
            && self_field_target.is_none()
            && (enclosing == FILE_LOCAL || (enclosing_is_fn && (is_upper_const || is_const)));
        if emit_member {
            let (start_line, end_line, _, _, loc) = span_coords(span);
            let qualified = self.qualify(None, name);
            let symbol = self.full_symbol(&qualified);
            let mid = self.unique_id(ids::member_id(self.rel_path, &qualified, start_line));
            let eff_const = is_const || is_upper_const;
            let init_preview = initializer.and_then(|i| self.clean_member_init_preview(i));
            let str_lits = initializer.map_or(0, |i| self.count_string_literals(i, 0));
            let m_local = self.push_node(
                GraphNode::new(
                    mid,
                    name,
                    NodeData::Member(MemberProps {
                        kind: if eff_const {
                            ce_ontology::MemberKind::Constant
                        } else {
                            ce_ontology::MemberKind::Field
                        },
                        symbol,
                        language: Some(self.language.to_owned()),
                        project_name: self.project_name.map(str::to_owned),
                        visibility: map_visibility(modifiers),
                        data_type: dt,
                        is_static: modifiers.contains(SyntaxModifiers::STATIC),
                        is_constant: eff_const,
                        is_readonly: eff_const || modifiers.contains(SyntaxModifiers::READONLY),
                        is_test: enclosing_is_test,
                        start_line,
                        end_line,
                        loc,
                        string_literal_count: str_lits.min(u16::MAX as u32) as u16,
                        initializer_preview: init_preview,
                        attributes: Vec::new(),
                    }),
                )
                .with_path(self.rel_path)
                .with_file_path(self.rel_path),
            );
            if enclosing == FILE_LOCAL {
                self.push_edge(FILE_LOCAL, m_local, RelationshipKind::Contains, EdgeData::None);
            } else {
                self.push_edge(enclosing, m_local, RelationshipKind::Declares, EdgeData::None);
            }
        }

        if let Some(init_id) = initializer {
            if !enclosing_is_test && !self.is_test_file && !self.out.is_generated {
                let val_expr = crate::provenance::lower_uast_value_expr(
                    self.arena,
                    self.source,
                    init_id,
                    0,
                );
                crate::provenance::push_var_def_or_destructure(
                    &mut self.out.provenance.var_defs,
                    enclosing,
                    name,
                    val_expr,
                );
            }
            if self
                .effective_policy(enclosing_is_test)
                .contains(ExtractionPolicy::CONST_TABLES)
            {
                let is_exp = modifiers.contains(SyntaxModifiers::PUBLIC)
                    || modifiers.contains(SyntaxModifiers::EXPORT)
                    || (enclosing == FILE_LOCAL && is_upper_const && !name.starts_with('_'));
                let track_global = is_const || enclosing == FILE_LOCAL;
                if let Some(val) = self.eval_string_literal(init_id) {
                    self.record_const_binding(name, &val, track_global, is_exp);
                    if !enclosing_is_test && looks_like_sql(&val) {
                        self.out.semantics.sql_sites.push(CachedSqlSite {
                            enclosing,
                            operation: sql_op_verb(&val).to_owned(),
                            raw_sql: val,
                            line: span.start_line.saturating_add(1),
                        });
                    }
                } else if name.trim_start().starts_with('{') {
                    self.record_destructured_consts(name, init_id, track_global, is_exp);
                } else if track_global && let Some(val) = self.eval_single_string_arg_call(init_id)
                {
                    self.record_call_derived_const_binding(name, &val, is_exp);
                } else if track_global {
                    self.record_object_consts(name, init_id, true, is_exp, 0);
                }
            }
            self.visit_expr(init_id, enclosing, enclosing_is_test, depth + 1);
        }
    }

    fn visit_expr(
        &mut self,
        nid: NodeId,
        enclosing: LocalNodeIdx,
        enclosing_is_test: bool,
        depth: usize,
    ) {
        if depth > MAX_AST_DEPTH {
            return;
        }
        let Some(node) = self.arena.get(nid) else {
            return;
        };
        let span = node.span;
        match &node.payload {
            NodePayload::ImportDeclaration {
                source: imp,
                alias,
                is_reexport,
                specifiers,
                ..
            } => {
                self.extract_import_declaration(
                    span,
                    *imp,
                    *alias,
                    *is_reexport,
                    *specifiers,
                    FILE_LOCAL,
                    None,
                    enclosing_is_test,
                    depth,
                );
            }
            NodePayload::TypeDeclaration {
                kind,
                name,
                modifiers,
                annotations,
                base_types,
                members,
                ..
            } => {
                self.extract_type(
                    span,
                    *kind,
                    *name,
                    *modifiers,
                    *annotations,
                    *base_types,
                    *members,
                    enclosing,
                    None,
                    enclosing_is_test,
                    depth + 1,
                );
            }
            NodePayload::FunctionDeclaration {
                kind,
                name,
                receiver_type,
                modifiers,
                annotations,
                parameters,
                return_type,
                body,
            } => {
                // Nested / local function.
                self.extract_function(
                    span,
                    *kind,
                    *name,
                    *receiver_type,
                    *modifiers,
                    *annotations,
                    *parameters,
                    *return_type,
                    *body,
                    enclosing,
                    None,
                    enclosing_is_test,
                    depth + 1,
                );
            }
            NodePayload::LambdaExpression {
                name,
                is_async,
                parameters,
                body,
            } => {
                if !self.arena.slice_trimmed(*name, self.source).is_empty() {
                    let mods = if *is_async {
                        SyntaxModifiers::ASYNC
                    } else {
                        SyntaxModifiers::NONE
                    };
                    self.extract_function(
                        span,
                        FunctionSyntaxKind::Function,
                        *name,
                        ce_uast::SourceSlice::EMPTY,
                        mods,
                        NodeRange::EMPTY,
                        *parameters,
                        None,
                        *body,
                        enclosing,
                        None,
                        enclosing_is_test,
                        depth + 1,
                    );
                } else {
                    if self
                        .effective_policy(enclosing_is_test)
                        .contains(ExtractionPolicy::VAR_BINDINGS)
                    {
                        for (pos, &pid) in self.arena.children_of(*parameters).iter().enumerate() {
                            if let Some(pn) = self.arena.get(pid)
                                && let NodePayload::ParameterDeclaration {
                                    name: pname_s,
                                    type_ref,
                                    ..
                                } = &pn.payload
                            {
                                let pname = self.arena.slice_trimmed(*pname_s, self.source);
                                if !pname.is_empty() && pname != "_" {
                                    if let Some(tr) = type_ref {
                                        let dt = self.type_ref_text(*tr);
                                        let short = strip_generics(&dt);
                                        if is_non_primitive_type(short)
                                            && !self.out.var_bindings.iter().rev().any(|vb| {
                                                vb.scope == enclosing && vb.var_name == pname
                                            })
                                        {
                                            self.out.var_bindings.push(LocalVarBinding {
                                                scope: enclosing,
                                                var_name: pname.to_owned(),
                                                type_name: binding_type_name(&dt, self.language),
                                            });
                                        }
                                    } else if let Some(ref outer_ret) = self.enclosing_fn_return_type
                                        && !self.out.var_bindings.iter().rev().any(|vb| {
                                            vb.scope == enclosing && vb.var_name == pname
                                        })
                                    {
                                        self.out.var_bindings.push(LocalVarBinding {
                                            scope: enclosing,
                                            var_name: pname.to_owned(),
                                            type_name: format!("$fnparam:{outer_ret}:{pos}"),
                                        });
                                    }
                                }
                            }
                        }
                    }
                    let mut kids = Vec::new();
                    self.arena.visit_direct_children(nid, |c| kids.push(c));
                    for c in kids {
                        self.visit_expr(c, enclosing, enclosing_is_test, depth + 1);
                    }
                }
            }
            NodePayload::VariableDeclaration {
                name,
                modifiers,
                type_ref,
                initializer,
                ..
            } => {
                self.extract_variable(
                    span,
                    *name,
                    *modifiers,
                    *type_ref,
                    *initializer,
                    enclosing,
                    enclosing_is_test,
                    depth,
                );
            }
            NodePayload::AssignmentExpression {
                operator,
                left: Some(lhs),
                right: Some(rhs),
            } => {
                if self
                    .effective_policy(enclosing_is_test)
                    .contains(ExtractionPolicy::CONST_TABLES)
                {
                    let op_txt = self.arena.slice_trimmed(*operator, self.source);
                    let lhs_text = self.expr_text(*lhs);
                    let is_simple_lhs = !lhs_text.is_empty()
                        && lhs_text
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_');
                    let rhs_str = self.eval_string_literal(*rhs);
                    let effective_val = if op_txt == "+=" && is_simple_lhs {
                        if let Some(prev) = self.lookup_const(&lhs_text) {
                            if let Some(ref add) = rhs_str {
                                let mut combined = prev.to_owned();
                                combined.push_str(add);
                                Some(combined)
                            } else if starts_with_sql_lead(prev) {
                                let mut combined = prev.to_owned();
                                combined.push_str(&self.placeholder_for_expr(*rhs));
                                Some(combined)
                            } else {
                                rhs_str
                            }
                        } else {
                            rhs_str
                        }
                    } else {
                        rhs_str
                    };
                    if !enclosing_is_test
                        && let Some(ref val) = effective_val
                        && looks_like_sql(val)
                    {
                        self.out.semantics.sql_sites.push(CachedSqlSite {
                            enclosing,
                            operation: sql_op_verb(val).to_owned(),
                            raw_sql: val.clone(),
                            line: span.start_line.saturating_add(1),
                        });
                    }
                    if is_simple_lhs {
                        if let Some(val) = effective_val {
                            self.record_const_binding(&lhs_text, &val, enclosing == FILE_LOCAL, false);
                        }
                        if op_txt != "+=" {
                            if let Some(container_ty) = self.inferred_builtin_container_type(*rhs) {
                                self.out.var_bindings.push(LocalVarBinding {
                                    scope: enclosing,
                                    var_name: lhs_text.clone(),
                                    type_name: container_ty.to_owned(),
                                });
                            } else if self
                                .effective_policy(enclosing_is_test)
                                .contains(ExtractionPolicy::VAR_BINDINGS)
                                && !self.out.var_bindings.iter().rev().any(|vb| {
                                    (vb.scope == enclosing || Some(vb.scope) == self.enclosing_type_local)
                                        && vb.var_name == lhs_text
                                })
                                && let Some(inferred_ty) = self.infer_rhs_binding_type(*rhs)
                                && inferred_ty
                                    .split(['.', '('])
                                    .next()
                                    .map(str::trim)
                                    != Some(lhs_text.as_str())
                            {
                                self.out.var_bindings.push(LocalVarBinding {
                                    scope: enclosing,
                                    var_name: lhs_text.clone(),
                                    type_name: inferred_ty,
                                });
                            }
                            self.record_callable_table_binding(
                                &lhs_text,
                                *rhs,
                                enclosing == FILE_LOCAL,
                            );
                        }
                    } else if op_txt != "+="
                        && self
                            .effective_policy(enclosing_is_test)
                            .contains(ExtractionPolicy::VAR_BINDINGS)
                        && let Some(owner_ty_local) = self.enclosing_type_local
                        && let Some(field) = lhs_text
                            .strip_prefix("self.")
                            .or_else(|| lhs_text.strip_prefix("this."))
                        && !field.is_empty()
                        && !field.contains('.')
                        && !self.out.var_bindings.iter().rev().any(|vb| {
                            vb.scope == owner_ty_local && vb.var_name == field
                        })
                    {
                        let rhs_ty = if let Some(rhs_node) = self.arena.get(*rhs)
                            && let NodePayload::IdentifierExpression { name: id_s, .. } =
                                &rhs_node.payload
                        {
                            let rhs_ident = self.arena.slice_trimmed(*id_s, self.source);
                            self.out
                                .var_bindings
                                .iter()
                                .rev()
                                .find(|vb| vb.scope == enclosing && vb.var_name == rhs_ident)
                                .map(|vb| vb.type_name.clone())
                                .or_else(|| {
                                    (self.language == "python"
                                        && looks_like_class_ident(rhs_ident))
                                    .then(|| rhs_ident.to_owned())
                                })
                        } else {
                            self.infer_rhs_binding_type(*rhs)
                        };
                        if let Some(ty) = rhs_ty {
                            self.out.var_bindings.push(LocalVarBinding {
                                scope: owner_ty_local,
                                var_name: field.to_owned(),
                                type_name: ty,
                            });
                        }
                    } else if enclosing == FILE_LOCAL
                        && let Some(export_name) = lhs_text
                            .strip_prefix("exports.")
                            .or_else(|| lhs_text.strip_prefix("module.exports."))
                        && !export_name.is_empty()
                        && !export_name.contains('.')
                        && let Some(rhs_node) = self.arena.get(*rhs)
                        && let NodePayload::IdentifierExpression { name: rhs_name, .. } =
                            &rhs_node.payload
                    {
                        let target_ident = self.arena.slice_trimmed(*rhs_name, self.source);
                        if !target_ident.is_empty() && target_ident != export_name {
                            self.record_const_binding(export_name, target_ident, true, true);
                        }
                    }
                }
                if !enclosing_is_test && !self.is_test_file && !self.out.is_generated {
                    let op_txt = self.arena.slice_trimmed(*operator, self.source);
                    if op_txt != "+=" {
                        let lhs_text = self.expr_text(*lhs);
                        let rhs_expr = crate::provenance::lower_uast_value_expr(
                            self.arena,
                            self.source,
                            *rhs,
                            0,
                        );
                        if !rhs_expr.is_unknown() {
                            if let Some(field) = lhs_text
                                .strip_prefix("this.")
                                .or_else(|| lhs_text.strip_prefix("self."))
                                && !field.is_empty()
                                && !field.contains('.')
                            {
                                self.out.provenance.field_writes.push((
                                    enclosing,
                                    field.to_owned(),
                                    rhs_expr,
                                ));
                            } else if !lhs_text.is_empty()
                                && lhs_text
                                    .bytes()
                                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
                            {
                                self.out.provenance.var_defs.push((
                                    enclosing,
                                    lhs_text,
                                    rhs_expr,
                                ));
                            }
                        }
                    }
                }
                self.visit_expr(*lhs, enclosing, enclosing_is_test, depth + 1);
                self.visit_expr(*rhs, enclosing, enclosing_is_test, depth + 1);
            }
            NodePayload::ReturnStatement {
                expression: Some(ret_id),
            } => {
                if !enclosing_is_test && !self.is_test_file && !self.out.is_generated {
                    let ret_val = crate::provenance::lower_uast_value_expr(
                        self.arena,
                        self.source,
                        *ret_id,
                        0,
                    );
                    if !ret_val.is_unknown() {
                        self.out.provenance.return_exprs.push((enclosing, ret_val));
                    }
                }
                self.visit_expr(*ret_id, enclosing, enclosing_is_test, depth + 1);
            }
            NodePayload::SqlStatement { operation, raw_sql } => {
                let raw = self.arena.slice_trimmed(*raw_sql, self.source);
                if !raw.is_empty() {
                    self.out.semantics.sql_sites.push(CachedSqlSite {
                        enclosing,
                        operation: map_sql_op(*operation, raw).to_owned(),
                        raw_sql: raw.to_owned(),
                        line: span.start_line.saturating_add(1),
                    });
                }
            }
            NodePayload::BlockStatement { statements, .. } => {
                for &s in self.arena.children_of(*statements) {
                    self.visit_expr(s, enclosing, enclosing_is_test, depth + 1);
                }
            }
            NodePayload::ControlFlowStatement {
                kind,
                is_async,
                condition,
                body,
                else_branch,
                catches,
                finally_block,
                children,
            } => {
                let prev = self.flow;
                match kind {
                    ControlFlowKind::Loop => {
                        if *is_async {
                            self.flow.await_depth = self.flow.await_depth.saturating_add(1);
                        }
                        if let Some(c) = condition {
                            self.visit_expr(*c, enclosing, enclosing_is_test, depth + 1);
                        }
                        for &ch in self.arena.children_of(*children) {
                            self.visit_expr(ch, enclosing, enclosing_is_test, depth + 1);
                        }
                        self.flow.loop_depth = self.flow.loop_depth.saturating_add(1);
                        if let Some(b) = body {
                            self.visit_expr(*b, enclosing, enclosing_is_test, depth + 1);
                        }
                    }
                    ControlFlowKind::Switch => {
                        if let Some(c) = condition {
                            self.visit_expr(*c, enclosing, enclosing_is_test, depth + 1);
                        }
                        let pushed_subj = condition
                            .and_then(|c| extract_switch_subject(&self.expr_text(c)))
                            .is_some_and(|s| {
                                self.switch_subject_stack.push(s);
                                true
                            });
                        self.flow.cond_depth = self.flow.cond_depth.saturating_add(1);
                        if let Some(b) = body {
                            self.visit_expr(*b, enclosing, enclosing_is_test, depth + 1);
                        }
                        if pushed_subj {
                            self.switch_subject_stack.pop();
                        }
                        if let Some(e) = else_branch {
                            self.visit_expr(*e, enclosing, enclosing_is_test, depth + 1);
                        }
                        for &ch in self.arena.children_of(*children) {
                            self.visit_expr(ch, enclosing, enclosing_is_test, depth + 1);
                        }
                    }
                    ControlFlowKind::Branch => {
                        if let Some(c) = condition {
                            self.visit_expr(*c, enclosing, enclosing_is_test, depth + 1);
                        }
                        let mark = self.narrowed_vars.len();
                        if let Some(c) = condition {
                            let cond_txt = self.expr_text(*c);
                            let subj = self.switch_subject_stack.last().map(String::as_str);
                            for pair in extract_branch_narrowings(
                                &cond_txt,
                                subj,
                                self.language,
                                &self.file_enum_variants,
                            ) {
                                self.narrowed_vars.push(pair);
                            }
                        }
                        self.flow.cond_depth = self.flow.cond_depth.saturating_add(1);
                        if let Some(b) = body {
                            self.visit_expr(*b, enclosing, enclosing_is_test, depth + 1);
                        }
                        self.narrowed_vars.truncate(mark);
                        if let Some(e) = else_branch {
                            self.visit_expr(*e, enclosing, enclosing_is_test, depth + 1);
                        }
                        for &ch in self.arena.children_of(*children) {
                            self.visit_expr(ch, enclosing, enclosing_is_test, depth + 1);
                        }
                    }
                    ControlFlowKind::If => {
                        if let Some(c) = condition {
                            self.visit_expr(*c, enclosing, enclosing_is_test, depth + 1);
                        }
                        let mark = self.narrowed_vars.len();
                        if let Some(c) = condition {
                            let cond_txt = self.expr_text(*c);
                            for pair in extract_if_narrowings(
                                &cond_txt,
                                self.language,
                                &self.file_enum_variants,
                            ) {
                                self.narrowed_vars.push(pair);
                            }
                        }
                        self.flow.cond_depth = self.flow.cond_depth.saturating_add(1);
                        if let Some(b) = body {
                            self.visit_expr(*b, enclosing, enclosing_is_test, depth + 1);
                        }
                        self.narrowed_vars.truncate(mark);
                        if let Some(e) = else_branch {
                            self.visit_expr(*e, enclosing, enclosing_is_test, depth + 1);
                        }
                        for &ch in self.arena.children_of(*children) {
                            self.visit_expr(ch, enclosing, enclosing_is_test, depth + 1);
                        }
                    }
                    ControlFlowKind::Try => {
                        self.flow.try_depth = self.flow.try_depth.saturating_add(1);
                        for &ch in self.arena.children_of(*children) {
                            self.visit_expr(ch, enclosing, enclosing_is_test, depth + 1);
                        }
                        if let Some(b) = body {
                            self.visit_expr(*b, enclosing, enclosing_is_test, depth + 1);
                        }
                        self.flow = prev;
                        self.flow.catch_depth = self.flow.catch_depth.saturating_add(1);
                        for &cc in self.arena.children_of(*catches) {
                            self.visit_expr(cc, enclosing, enclosing_is_test, depth + 1);
                        }
                        self.flow = prev;
                        if let Some(fb) = finally_block {
                            self.visit_expr(*fb, enclosing, enclosing_is_test, depth + 1);
                        }
                    }
                    ControlFlowKind::Lock => {
                        if let Some(c) = condition {
                            self.visit_expr(*c, enclosing, enclosing_is_test, depth + 1);
                        }
                        self.flow.lock_depth = self.flow.lock_depth.saturating_add(1);
                        if let Some(b) = body {
                            self.visit_expr(*b, enclosing, enclosing_is_test, depth + 1);
                        }
                        for &ch in self.arena.children_of(*children) {
                            self.visit_expr(ch, enclosing, enclosing_is_test, depth + 1);
                        }
                    }
                    ControlFlowKind::Goroutine => {
                        self.flow.parallel_depth = self.flow.parallel_depth.saturating_add(1);
                        if let Some(c) = condition {
                            self.visit_expr(*c, enclosing, enclosing_is_test, depth + 1);
                        }
                        if let Some(b) = body {
                            self.visit_expr(*b, enclosing, enclosing_is_test, depth + 1);
                        }
                        for &ch in self.arena.children_of(*children) {
                            self.visit_expr(ch, enclosing, enclosing_is_test, depth + 1);
                        }
                    }
                    _ => {
                        if *is_async {
                            self.flow.await_depth = self.flow.await_depth.saturating_add(1);
                        }
                        let mut kids = Vec::new();
                        self.arena.visit_direct_children(nid, |c| kids.push(c));
                        for c in kids {
                            self.visit_expr(c, enclosing, enclosing_is_test, depth + 1);
                        }
                    }
                }
                self.flow = prev;
            }
            NodePayload::CatchClause { body, .. } => {
                let prev = self.flow;
                self.flow.catch_depth = self.flow.catch_depth.saturating_add(1);
                if let Some(b) = body {
                    self.visit_expr(*b, enclosing, enclosing_is_test, depth + 1);
                }
                self.flow = prev;
            }
            NodePayload::ConditionalExpression {
                condition,
                consequence,
                alternative,
            } => {
                let prev = self.flow;
                if let Some(c) = condition {
                    self.visit_expr(*c, enclosing, enclosing_is_test, depth + 1);
                }
                self.flow.cond_depth = self.flow.cond_depth.saturating_add(1);
                if let Some(cs) = consequence {
                    self.visit_expr(*cs, enclosing, enclosing_is_test, depth + 1);
                }
                if let Some(al) = alternative {
                    self.visit_expr(*al, enclosing, enclosing_is_test, depth + 1);
                }
                self.flow = prev;
            }
            NodePayload::UnaryExpression {
                operator,
                operand: Some(op),
            } if self.arena.slice_trimmed(*operator, self.source) == "await" => {
                let prev = self.flow;
                self.flow.await_depth = self.flow.await_depth.saturating_add(1);
                self.visit_expr(*op, enclosing, enclosing_is_test, depth + 1);
                self.flow = prev;
            }
            NodePayload::CallExpression {
                kind,
                callee,
                receiver,
                method,
                arguments,
                ..
            } => {
                self.extract_call(
                    nid,
                    span,
                    *kind,
                    *callee,
                    *receiver,
                    *method,
                    *arguments,
                    enclosing,
                    enclosing_is_test,
                    depth,
                );
            }
            NodePayload::UiElement {
                tag_name,
                attributes,
                children,
            } => {
                let tag = self.arena.slice_trimmed(*tag_name, self.source);
                if tag.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
                    self.out.unresolved_refs.push(LocalUnresolvedRef {
                        source: enclosing,
                        target_name: tag.to_owned(),
                        receiver: None,
                        kind: RelationshipKind::Renders,
                        line: Some(span.start_line.saturating_add(1)),
                        col: Some(span.start_col.saturating_add(1)),
                        call_props: None,
                    });
                }
                for &a in self.arena.children_of(*attributes) {
                    self.visit_expr(a, enclosing, enclosing_is_test, depth + 1);
                }
                for &c in self.arena.children_of(*children) {
                    self.visit_expr(c, enclosing, enclosing_is_test, depth + 1);
                }
            }
            _ => {
                let mut kids = Vec::new();
                self.arena.visit_direct_children(nid, |c| kids.push(c));
                for c in kids {
                    self.visit_expr(c, enclosing, enclosing_is_test, depth + 1);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn extract_call(
        &mut self,
        call_nid: NodeId,
        span: ce_uast::TextSpan,
        kind: CallSyntaxKind,
        callee: Option<NodeId>,
        receiver_slice: ce_uast::SourceSlice,
        method_slice: ce_uast::SourceSlice,
        arguments: NodeRange,
        enclosing: LocalNodeIdx,
        enclosing_is_test: bool,
        depth: usize,
    ) {
        let mut recv = self.arena.slice_trimmed(receiver_slice, self.source).to_owned();
        let mut meth = self.arena.slice_trimmed(method_slice, self.source).to_owned();
        if meth.is_empty()
            && let Some(cid) = callee
        {
            let full = self.expr_text(cid);
            if let Some((r, m)) = full.rsplit_once(['.', ':']) {
                recv = r.trim_end_matches(':').trim().to_owned();
                meth = m.trim().to_owned();
            } else {
                meth = full;
            }
        }
        let line = span.start_line.saturating_add(1);
        let col = span.start_col.saturating_add(1);
        let is_par_batch = is_parallel_batch_call(&recv, &meth);

        let arg_ids = self.arena.children_of(arguments);
        // Inside Kotlin DSL blocks like `buildCodeString { emit(this) }`, record the argument
        // position of an explicit `this` argument so symbol resolution can compare parameter
        // signatures between the DSL receiver and the lexically enclosing class.
        let dsl_this_arg_pos = if recv.is_empty() && !self.dsl_receiver_stack.is_empty() {
            arg_ids.iter().position(|&aid| {
                self.arg_expr_id(aid)
                    .is_some_and(|eid| self.expr_text(eid) == "this")
            })
        } else {
            None
        };
        let is_rust_self_ufcs = self.language == "rust"
            && !recv.is_empty()
            && (recv.contains("::") || callee.is_some_and(|cid| self.expr_text(cid).contains("::")))
            && arg_ids.first().and_then(|&aid| self.arg_expr_id(aid)).is_some_and(|eid| {
                let t = self.expr_text(eid);
                let s = t.trim().trim_start_matches(['&', '*']).trim();
                let s = s.strip_prefix("mut ").unwrap_or(s).trim();
                s == "self"
            });

        let effective_ref_recv = if !recv.is_empty() {
            let base = self
                .apply_narrowed_receiver(&recv)
                .unwrap_or_else(|| recv.clone());
            if is_rust_self_ufcs {
                format!("$ufcs:{base}")
            } else {
                base
            }
        } else if !self.dsl_receiver_stack.is_empty() {
            let chain: Vec<&str> = self
                .dsl_receiver_stack
                .iter()
                .rev()
                .take(3)
                .map(String::as_str)
                .collect();
            if let Some(pos) = dsl_this_arg_pos {
                format!("$dsl@{pos}:{}", chain.join("|"))
            } else {
                format!("$dsl:{}", chain.join("|"))
            }
        } else {
            String::new()
        };
        let call_source = if enclosing == FILE_LOCAL && !meth.is_empty() {
            self.ensure_module_init()
        } else {
            enclosing
        };
        if !meth.is_empty()
            && !enclosing_is_test
            && !self.is_test_file
            && !self.out.is_generated
        {
            let is_ctor = kind == CallSyntaxKind::Constructor;
            let recv_expr = crate::provenance::lower_call_receiver(
                self.arena,
                self.source,
                callee,
                receiver_slice,
                0,
            );
            let prov_args: Vec<crate::provenance::ValueExpr> = arg_ids
                .iter()
                .take(6)
                .map(|&aid| {
                    crate::provenance::lower_uast_value_expr(self.arena, self.source, aid, 0)
                })
                .collect();
            if crate::provenance::should_record_provenance_call(
                &meth,
                recv_expr.as_ref(),
                &prov_args,
                is_ctor,
            ) {
                self.out
                    .provenance
                    .call_sites
                    .push(crate::provenance::LocalProvenanceCall {
                        caller: call_source,
                        line,
                        receiver: recv_expr,
                        callee: meth.clone(),
                        args: prov_args,
                        is_ctor,
                    });
            }
        }
        if !meth.is_empty() {
            let rel_kind = if kind == CallSyntaxKind::Constructor {
                RelationshipKind::Instantiates
            } else {
                RelationshipKind::Calls
            };
            let is_parallel =
                self.flow.parallel_depth > 0 || self.parallel_call_ids.contains(&call_nid);
            let is_awaited =
                self.flow.await_depth > 0 || self.parallel_awaited_ids.contains(&call_nid);
            let call_props = CallEdgeProps {
                line: Some(line),
                col: Some(col),
                is_dynamic: false,
                in_loop: self.flow.loop_depth > 0,
                is_conditional: self.flow.cond_depth > 0,
                in_try: self.flow.try_depth > 0,
                in_catch: self.flow.catch_depth > 0,
                in_lock: self.flow.lock_depth > 0,
                is_awaited,
                is_parallel,
                loop_depth: self.flow.loop_depth,
                arg_flow: self.call_arg_flows.get(&call_nid).cloned(),
            };

            // Dynamic dispatch through a callable dict/list table (`steps.get(level)(...)`,
            // `steps[level](...)`, or `handler = steps.get(level); handler(...)`).
            let dispatch_targets = self.resolve_callable_table_for_call(callee, &recv, &meth);
            if !dispatch_targets.is_empty() {
                for (t_name, t_recv) in dispatch_targets {
                    let mut dyn_props = call_props.clone();
                    dyn_props.is_dynamic = true;
                    self.out.unresolved_refs.push(LocalUnresolvedRef {
                        source: call_source,
                        target_name: t_name,
                        receiver: t_recv,
                        kind: RelationshipKind::Calls,
                        line: Some(line),
                        col: Some(col),
                        call_props: Some(dyn_props),
                    });
                }
            } else if recv.is_empty() && meth == "getattr" && arg_ids.len() >= 2 {
                // Static-name `getattr(obj, "method_name")` -> dynamic call ref `(obj, method_name)`.
                if let Some(obj_eid) = self.arg_expr_id(arg_ids[0])
                    && let Some(attr_eid) = self.arg_expr_id(arg_ids[1])
                    && let Some(attr_name) = self.eval_string_literal(attr_eid)
                    && !attr_name.is_empty()
                    && attr_name.len() <= 80
                    && attr_name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                {
                    let obj_txt = self.expr_text(obj_eid);
                    if !obj_txt.is_empty() && !obj_txt.contains('(') {
                        let mut dyn_props = call_props.clone();
                        dyn_props.is_dynamic = true;
                        self.out.unresolved_refs.push(LocalUnresolvedRef {
                            source: call_source,
                            target_name: attr_name,
                            receiver: Some(obj_txt),
                            kind: RelationshipKind::Calls,
                            line: Some(line),
                            col: Some(col),
                            call_props: Some(dyn_props),
                        });
                    }
                }
            } else {
                self.out.unresolved_refs.push(LocalUnresolvedRef {
                    source: call_source,
                    target_name: strip_generics(&meth).to_owned(),
                    receiver: (!effective_ref_recv.is_empty()).then(|| effective_ref_recv.clone()),
                    kind: rel_kind,
                    line: Some(line),
                    col: Some(col),
                    call_props: Some(call_props),
                });
            }
        }

        let prev_flow = self.flow;
        if is_par_batch {
            self.flow.parallel_depth = self.flow.parallel_depth.saturating_add(1);
        }

        let full_callee = if recv.is_empty() {
            meth.clone()
        } else {
            format!("{recv}.{meth}")
        };
        let mut cached_args = Vec::with_capacity(arg_ids.len().min(MAX_CALL_ARGS));

        for (idx, &aid) in arg_ids.iter().enumerate() {
            let (arg_name, expr_id) = match self.arena.get(aid).map(|n| &n.payload) {
                Some(NodePayload::Argument { name, expression }) => {
                    let an = self.arena.slice_trimmed(*name, self.source);
                    let an_opt = (!an.is_empty()).then(|| an.to_owned());
                    (an_opt, expression.unwrap_or(aid))
                }
                _ => (None, aid),
            };
            let raw_expr = self
                .resolve_object_arg_raw(expr_id)
                .unwrap_or_else(|| self.node_preview(expr_id));
            let string_val = self.eval_string_literal(expr_id);
            let is_numeric = self.is_numeric_literal(expr_id);
            let pos = idx.min(u16::MAX as usize) as u16;

            if idx < MAX_CALL_ARGS {
                cached_args.push(CachedArg {
                    raw: raw_expr.clone(),
                    string_value: string_val.clone(),
                    is_numeric,
                });
            }

            let eff_policy = self.effective_policy(enclosing_is_test);
            let role_callee = if !full_callee.is_empty() {
                full_callee.as_str()
            } else {
                meth.as_str()
            };
            if let Some(lit_node) = self.arena.get(expr_id)
                && let NodePayload::LiteralExpression { kind: lk, .. } = &lit_node.payload
            {
                let lit_val = string_val
                    .clone()
                    .unwrap_or_else(|| self.expr_text(expr_id));
                let role = self
                    .semantics
                    .classify_call_literal_role(role_callee, &lit_val, is_numeric);
                let l_line = lit_node.span.start_line.saturating_add(1);
                let l_col = lit_node.span.start_col.saturating_add(1);
                let is_sql_lit = matches!(lk, LiteralSyntaxKind::String | LiteralSyntaxKind::RawString)
                    && looks_like_sql(&lit_val);

                if eff_policy.contains(ExtractionPolicy::CALL_LITERALS)
                    && should_emit_call_literal(*lk, role, &lit_val, is_sql_lit)
                {
                    let lid =
                        self.unique_id(ids::call_literal_id(self.rel_path, l_line, l_col, pos));
                    let lit_local = self.push_node(
                        GraphNode::new(
                            lid,
                            truncate(&lit_val, 80),
                            NodeData::CallLiteral(CallLiteralProps {
                                kind: map_literal_kind(*lk),
                                role,
                                value: lit_val.clone(),
                                line: l_line,
                                col: l_col,
                                arg_index: pos,
                                is_test: false,
                                is_decorator: false,
                                callee: (!full_callee.is_empty()).then(|| full_callee.clone()),
                            }),
                        )
                        .with_file_path(self.rel_path),
                    );
                    self.push_edge(
                        call_source,
                        lit_local,
                        RelationshipKind::PassesLiteral,
                        EdgeData::LiteralArg(LiteralArgEdgeProps {
                            arg_index: pos,
                            role,
                        }),
                    );
                }
                if eff_policy.contains(ExtractionPolicy::CALL_LITERALS) && is_sql_lit {
                    self.out.semantics.sql_sites.push(CachedSqlSite {
                        enclosing: call_source,
                        operation: sql_op_verb(&lit_val).to_owned(),
                        raw_sql: lit_val.clone(),
                        line: l_line,
                    });
                }
                if eff_policy.contains(ExtractionPolicy::CALL_SLICES)
                    && !matches!(role, CallLiteralRole::Logging | CallLiteralRole::Assertion)
                {
                    let resolved_value = if matches!(
                        lk,
                        LiteralSyntaxKind::Null | LiteralSyntaxKind::Boolean
                    ) {
                        None
                    } else {
                        Some(lit_val)
                    };
                    self.out.call_slices.push(LocalCallSlice {
                        caller: call_source,
                        callee_name: meth.clone(),
                        receiver: (!recv.is_empty()).then(|| recv.clone()),
                        arg_index: pos,
                        raw_expr,
                        resolved_value,
                        role,
                        line,
                    });
                }
            } else if !raw_expr.is_empty() {
                let role = self
                    .semantics
                    .classify_call_literal_role(role_callee, &raw_expr, false);
                if eff_policy.contains(ExtractionPolicy::CALL_ARGUMENTS)
                    && should_emit_call_argument(role)
                {
                    let arg_id_str =
                        self.unique_id(ids::call_argument_id(self.rel_path, line, col, pos));
                    let arg_local = self.push_node(
                        GraphNode::new(
                            arg_id_str,
                            arg_name.clone().unwrap_or_else(|| truncate(&raw_expr, 64)),
                            NodeData::CallArgument(CallArgumentProps {
                                name: arg_name,
                                position: pos,
                                expression: raw_expr.clone(),
                                line,
                                callee: (!full_callee.is_empty()).then(|| full_callee.clone()),
                                ..Default::default()
                            }),
                        )
                        .with_file_path(self.rel_path),
                    );
                    self.push_edge(
                        call_source,
                        arg_local,
                        RelationshipKind::PassesArgument,
                        EdgeData::None,
                    );
                }
                if eff_policy.contains(ExtractionPolicy::CALL_LITERALS)
                    && let Some(ref sv) = string_val
                    && looks_like_sql(sv)
                {
                    let l_line = self
                        .arena
                        .get(expr_id)
                        .map(|n| n.span.start_line.saturating_add(1))
                        .unwrap_or(line);
                    self.out.semantics.sql_sites.push(CachedSqlSite {
                        enclosing: call_source,
                        operation: sql_op_verb(sv).to_owned(),
                        raw_sql: sv.clone(),
                        line: l_line,
                    });
                }
                if eff_policy.contains(ExtractionPolicy::CALL_SLICES)
                    && !matches!(role, CallLiteralRole::Logging | CallLiteralRole::Assertion)
                {
                    self.out.call_slices.push(LocalCallSlice {
                        caller: call_source,
                        callee_name: meth.clone(),
                        receiver: (!recv.is_empty()).then(|| recv.clone()),
                        arg_index: pos,
                        raw_expr,
                        resolved_value: string_val,
                        role,
                        line,
                    });
                }
            }

            // Recurse into nested call expressions inside arguments, tracking scoped DSL
            // receivers (`x.apply { ... }`, `with(x) { ... }`, Kotlin trailing lambdas) and
            // untyped callback lambda parameters (`validator.Validate(x, opts => opts.Foo())`).
            let mut pushed_dsl = false;
            let narrowed_mark = self.narrowed_vars.len();
            if let Some(arg_node) = self.arena.get(expr_id)
                && let NodePayload::LambdaExpression { parameters, .. } = &arg_node.payload
            {
                let param_ids = self.arena.children_of(*parameters);
                if self.language == "kotlin" {
                    let is_kotlin_it_scope =
                        (meth == "let" || meth == "also") && !recv.is_empty() && param_ids.is_empty();
                    let dsl_target = if (meth == "apply" || meth == "run") && !recv.is_empty() {
                        let base = self
                            .apply_narrowed_receiver(&recv)
                            .unwrap_or_else(|| recv.clone());
                        Some(base)
                    } else if meth == "with" && idx == 1 && !arg_ids.is_empty() {
                        self.arg_expr_id(arg_ids[0]).and_then(|a0| {
                            let t = self.expr_text(a0);
                            (!t.is_empty() && t.len() <= 160 && !t.contains('\n'))
                                .then(|| self.apply_narrowed_receiver(&t).unwrap_or(t))
                        })
                    } else if !is_kotlin_it_scope && param_ids.is_empty() && !meth.is_empty() {
                        Some(format!("$dslfn:{}", strip_generics(&meth)))
                    } else {
                        None
                    };
                    if let Some(dsl_recv) = dsl_target {
                        self.dsl_receiver_stack.push(dsl_recv);
                        pushed_dsl = true;
                    }
                    if is_kotlin_it_scope {
                        let base = self
                            .apply_narrowed_receiver(&recv)
                            .unwrap_or_else(|| recv.clone());
                        let clean_base = base.trim_end_matches(['?', '!']).trim().to_owned();
                        if !clean_base.is_empty() {
                            self.narrowed_vars.push(("it".to_owned(), clean_base));
                        }
                    }
                }
                if eff_policy.contains(ExtractionPolicy::VAR_BINDINGS) && !meth.is_empty() {
                    let clean_m = strip_generics(&meth);
                    for (p_pos, &pid) in param_ids.iter().enumerate() {
                        let pname_opt: Option<String> = match self.arena.get(pid).map(|n| &n.payload)
                        {
                            Some(NodePayload::ParameterDeclaration {
                                type_ref: Some(_), ..
                            }) => None,
                            Some(NodePayload::ParameterDeclaration {
                                name: pname_s,
                                type_ref: None,
                                ..
                            }) => Some(self.arena.slice_trimmed(*pname_s, self.source).to_owned()),
                            Some(NodePayload::IdentifierExpression { name: pname_s, .. }) => {
                                Some(self.arena.slice_trimmed(*pname_s, self.source).to_owned())
                            }
                            Some(_) => {
                                let txt = self.expr_text(pid);
                                (!txt.is_empty()
                                    && txt.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
                                .then_some(txt)
                            }
                            None => None,
                        };
                        if let Some(pname) = pname_opt
                            && !pname.is_empty()
                            && pname != "_"
                        {
                            self.narrowed_vars.push((
                                pname,
                                format!("$cbparam:{clean_m}:{idx}:{p_pos}"),
                            ));
                        }
                    }
                }
            }
            self.visit_expr(expr_id, enclosing, enclosing_is_test, depth + 1);
            self.narrowed_vars.truncate(narrowed_mark);
            if pushed_dsl {
                self.dsl_receiver_stack.pop();
            }
        }

        if let Some(cid) = callee {
            self.visit_expr(cid, enclosing, enclosing_is_test, depth + 1);
        }
        self.flow = prev_flow;

        if !meth.is_empty() {
            let clean_meth = strip_generics(&meth).to_owned();
            self.out.semantics.calls.push(CachedCallSite {
                enclosing: call_source,
                receiver: recv,
                method: clean_meth,
                args: cached_args,
                line,
                col,
            });
        }
    }

    fn resolve_local_calls(&mut self) {
        let mut fn_owner: FxHashMap<LocalNodeIdx, LocalNodeIdx> = FxHashMap::default();
        let mut type_owner: FxHashMap<LocalNodeIdx, LocalNodeIdx> = FxHashMap::default();
        for e in &self.out.edges {
            if e.kind == RelationshipKind::HasMethod {
                fn_owner.insert(e.to, e.from);
            } else if e.kind == RelationshipKind::Declares
                && self
                    .out
                    .nodes
                    .get(e.from.index().saturating_sub(1))
                    .is_some_and(|n| matches!(n.data, NodeData::Type(_)))
                && self
                    .out
                    .nodes
                    .get(e.to.index().saturating_sub(1))
                    .is_some_and(|n| matches!(n.data, NodeData::Type(_)))
            {
                type_owner.insert(e.to, e.from);
            }
        }
        // JS/TS (1), Python (2), Go (3), and Rust (6) have no implicit `this`/`self` on bare calls.
        let has_implicit_this = !matches!(self.out.runtime_family, 1 | 2 | 3 | 6);
        let mut fn_by_name: FxHashMap<String, Vec<(Option<String>, LocalNodeIdx)>> =
            FxHashMap::default();
        for (idx, n) in self.out.nodes.iter().enumerate() {
            if matches!(n.data, NodeData::Function(_)) {
                let loc = LocalNodeIdx((idx + 1) as u32);
                let owner_name = fn_owner
                    .get(&loc)
                    .and_then(|o| self.out.nodes.get(o.index().saturating_sub(1)))
                    .map(|on| on.name.clone());
                fn_by_name
                    .entry(n.name.clone())
                    .or_default()
                    .push((owner_name, loc));
            }
        }
        let mut var_types: FxHashMap<(LocalNodeIdx, String), String> = FxHashMap::default();
        for vb in &self.out.var_bindings {
            var_types.insert((vb.scope, vb.var_name.clone()), vb.type_name.clone());
        }
        let same_nest_chain = |a: LocalNodeIdx, b: LocalNodeIdx| -> bool {
            if a == b {
                return true;
            }
            let mut cur = a;
            for _ in 0..4 {
                let Some(&p) = type_owner.get(&cur) else {
                    break;
                };
                if p == b {
                    return true;
                }
                cur = p;
            }
            let mut cur = b;
            for _ in 0..4 {
                let Some(&p) = type_owner.get(&cur) else {
                    break;
                };
                if p == a {
                    return true;
                }
                cur = p;
            }
            false
        };

        let mut local_edges = Vec::new();
        for uref in &self.out.unresolved_refs {
            if uref.kind != RelationshipKind::Calls {
                continue;
            }
            let Some(cands) = fn_by_name.get(&uref.target_name) else {
                continue;
            };
            let caller_owner_idx = fn_owner.get(&uref.source).copied();
            let caller_owner = caller_owner_idx
                .and_then(|o| self.out.nodes.get(o.index().saturating_sub(1)))
                .map(|on| on.name.as_str());
            let is_private_other_class = |ow: &Option<String>, loc: LocalNodeIdx| -> bool {
                if ow.is_none() || (caller_owner.is_some() && ow.as_deref() == caller_owner) {
                    return false;
                }
                if let (Some(co_idx), Some(&cand_ow_idx)) = (caller_owner_idx, fn_owner.get(&loc))
                    && same_nest_chain(co_idx, cand_ow_idx)
                {
                    return false;
                }
                self.out
                    .nodes
                    .get(loc.index().saturating_sub(1))
                    .is_some_and(|n| {
                        matches!(
                            n.data,
                            NodeData::Function(ref fp) if fp.visibility == Visibility::Private
                        )
                    })
            };
            let pick_local = |matching: &[LocalNodeIdx]| -> Option<LocalNodeIdx> {
                if matching.len() == 1 {
                    Some(matching[0])
                } else if matching.len() >= 2 && matching.contains(&uref.source) {
                    matching.iter().copied().find(|&loc| loc != uref.source)
                } else {
                    None
                }
            };
            let target_local = match uref.receiver.as_deref() {
                Some(recv) if recv.starts_with('$') => None,
                Some("this") | Some("self") => {
                    if let Some(co) = caller_owner {
                        let matching: Vec<LocalNodeIdx> = cands
                            .iter()
                            .filter_map(|(ow, loc)| (ow.as_deref() == Some(co)).then_some(*loc))
                            .collect();
                        pick_local(&matching)
                    } else {
                        None
                    }
                }
                None => {
                    let matching: Vec<LocalNodeIdx> = cands
                        .iter()
                        .filter_map(|(ow, loc)| {
                            let same_owner = has_implicit_this
                                && caller_owner.is_some()
                                && ow.as_deref() == caller_owner;
                            (ow.is_none() || same_owner).then_some(*loc)
                        })
                        .collect();
                    pick_local(&matching)
                }
                Some(recv) => {
                    let eff_ty = var_types
                        .get(&(uref.source, recv.to_owned()))
                        .map(String::as_str)
                        .unwrap_or(recv);
                    let matching: Vec<LocalNodeIdx> = cands
                        .iter()
                        .filter_map(|(ow, loc)| {
                            (ow.as_deref() == Some(eff_ty) && !is_private_other_class(ow, *loc))
                                .then_some(*loc)
                        })
                        .collect();
                    pick_local(&matching)
                }
            };
            if let Some(to_local) = target_local {
                let cp = uref.call_props.clone().unwrap_or(CallEdgeProps {
                    line: uref.line,
                    col: uref.col,
                    ..Default::default()
                });
                local_edges.push(LocalEdge {
                    from: uref.source,
                    to: to_local,
                    kind: RelationshipKind::Calls,
                    data: EdgeData::Call(cp),
                });
            }
        }
        self.out.edges.extend(local_edges);
    }

    fn extract_config_kv(
        &mut self,
        line: u32,
        key: ce_uast::SourceSlice,
        value: Option<NodeId>,
        depth: usize,
    ) {
        if depth > MAX_AST_DEPTH {
            return;
        }
        let k_text = unquote_literal(self.arena.slice_trimmed(key, self.source));
        if k_text.is_empty() {
            return;
        }
        self.config_key_stack.push(k_text);
        if let Some(vid) = value
            && let Some(val_node) = self.arena.get(vid)
        {
            match &val_node.payload {
                NodePayload::CollectionExpression { elements, .. } => {
                    for &e in self.arena.children_of(*elements) {
                        if let Some(en) = self.arena.get(e)
                            && let NodePayload::KeyValueExpression { key: ck, value: cv } =
                                &en.payload
                        {
                            self.extract_config_kv(
                                en.span.start_line.saturating_add(1),
                                *ck,
                                *cv,
                                depth + 1,
                            );
                        }
                    }
                }
                NodePayload::LiteralExpression { .. } => {
                    let v_str = self
                        .eval_string_literal(vid)
                        .unwrap_or_else(|| self.expr_text(vid));
                    if is_relevant_config_kv_value(&v_str) {
                        self.out.config_kv.push(ConfigEntry {
                            key: self.config_key_stack.join("."),
                            value: v_str,
                            line,
                        });
                    }
                }
                _ => {}
            }
        }
        self.config_key_stack.pop();
    }

    fn collect_annotation_names(&self, range: NodeRange) -> Vec<String> {
        let mut out = Vec::new();
        for &aid in self.arena.children_of(range) {
            if let Some(an) = self.arena.get(aid)
                && let NodePayload::Annotation { name, .. } = &an.payload
            {
                let s = self.arena.slice_trimmed(*name, self.source);
                if !s.is_empty() {
                    out.push(s.to_owned());
                }
            }
        }
        out
    }

    fn collect_named_bean_aliases(&self, range: NodeRange) -> Vec<String> {
        let mut out = Vec::new();
        for &aid in self.arena.children_of(range) {
            if let Some(an) = self.arena.get(aid)
                && let NodePayload::Annotation { name, arguments } = &an.payload
            {
                let raw = self.arena.slice_trimmed(*name, self.source);
                let short = raw.rsplit(['.', ':']).next().unwrap_or(raw).trim();
                if matches!(short, "Name" | "Named" | "ManagedBean") {
                    for &arg_id in self.arena.children_of(*arguments) {
                        let inner_id = match self.arena.get(arg_id).map(|n| &n.payload) {
                            Some(NodePayload::Argument { expression: Some(inner), .. })
                            | Some(NodePayload::KeyValueExpression { value: Some(inner), .. }) => {
                                *inner
                            }
                            _ => arg_id,
                        };
                        if let Some(val) = self.eval_string_literal(inner_id) {
                            let clean = val.trim();
                            if !clean.is_empty() && !out.iter().any(|x| x == clean) {
                                out.push(clean.to_owned());
                            }
                            break;
                        }
                    }
                }
            }
        }
        out
    }

    fn clean_member_init_preview(&self, init_id: NodeId) -> Option<String> {
        if let Some(val) = self.eval_string_literal(init_id) {
            return (!val.is_empty()).then_some(val);
        }
        let preview = self.node_preview(init_id);
        if preview.is_empty()
            || preview.contains('(')
            || preview.contains(')')
            || preview.contains("=>")
            || preview.contains('{')
            || preview.contains('\n')
        {
            None
        } else {
            Some(preview)
        }
    }

    fn record_param_decorators(
        &mut self,
        range: NodeRange,
        fn_local: LocalNodeIdx,
        param_pos: u16,
        param_name: &str,
        param_type: Option<&str>,
    ) {
        let short_type = param_type
            .map(strip_generics)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        for &aid in self.arena.children_of(range) {
            let Some(an) = self.arena.get(aid) else {
                continue;
            };
            let NodePayload::Annotation { name, arguments } = &an.payload else {
                continue;
            };
            let dname = self.arena.slice_trimmed(*name, self.source);
            if dname.is_empty() {
                continue;
            }
            let Some(&first_arg) = self.arena.children_of(*arguments).first() else {
                continue;
            };
            let expr_id = match self.arena.get(first_arg).map(|n| &n.payload) {
                Some(NodePayload::Argument {
                    expression: Some(e),
                    ..
                }) => *e,
                _ => first_arg,
            };
            let arg0 = self
                .eval_string_literal(expr_id)
                .or_else(|| self.resolve_object_arg_raw(expr_id))
                .unwrap_or_else(|| self.node_preview(expr_id));
            if arg0.is_empty() {
                continue;
            }
            self.out.param_decorators.push(crate::snapshot::LocalParamDecorator {
                function: fn_local,
                param_pos,
                param_name: param_name.to_owned(),
                param_type: short_type.clone(),
                decorator_name: dname.to_owned(),
                arg0,
                line: an.span.start_line.saturating_add(1),
            });
        }
    }

    fn record_decorator_literals(&mut self, range: NodeRange, target: LocalNodeIdx, enclosing_is_test: bool) {
        if !self
            .effective_policy(enclosing_is_test)
            .contains(ExtractionPolicy::CALL_LITERALS)
        {
            return;
        }
        for &aid in self.arena.children_of(range) {
            let Some(an) = self.arena.get(aid) else {
                continue;
            };
            if let NodePayload::Annotation { name, arguments } = &an.payload {
                let dname = self.arena.slice_trimmed(*name, self.source);
                if dname.is_empty() {
                    continue;
                }
                let arg_ids: Vec<NodeId> = self.arena.children_of(*arguments).to_vec();
                for (idx, arg_id) in arg_ids.into_iter().enumerate() {
                    let expr_id = match self.arena.get(arg_id).map(|n| &n.payload) {
                        Some(NodePayload::Argument { expression: Some(e), .. }) => *e,
                        _ => arg_id,
                    };
                    if let Some(ref lit_val) = self.eval_string_literal(expr_id) {
                        let role = self
                            .semantics
                            .classify_call_literal_role(dname, lit_val, false);
                        let is_sql = looks_like_sql(lit_val);
                        if should_emit_call_literal(LiteralSyntaxKind::String, role, lit_val, is_sql) {
                            let (d_line, _, d_col, _, _) = span_coords(
                                self.arena.get(expr_id).map_or(an.span, |n| n.span),
                            );
                            let pos = idx.min(u16::MAX as usize) as u16;
                            let lid = self.unique_id(ids::call_literal_id(
                                self.rel_path,
                                d_line,
                                d_col,
                                pos,
                            ));
                            let lit_local = self.push_node(
                                GraphNode::new(
                                    lid,
                                    truncate(lit_val, 80),
                                    NodeData::CallLiteral(CallLiteralProps {
                                        kind: LiteralKind::String,
                                        role,
                                        value: lit_val.clone(),
                                        line: d_line,
                                        col: d_col,
                                        arg_index: pos,
                                        is_test: false,
                                        is_decorator: true,
                                        callee: Some(dname.to_owned()),
                                    }),
                                )
                                .with_file_path(self.rel_path),
                            );
                            self.push_edge(
                                target,
                                lit_local,
                                RelationshipKind::PassesLiteral,
                                EdgeData::LiteralArg(LiteralArgEdgeProps {
                                    arg_index: pos,
                                    role,
                                }),
                            );
                        }
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn record_decorators(
        &mut self,
        range: NodeRange,
        target: LocalNodeIdx,
        owner: LocalNodeIdx,
        target_name: &str,
        is_type_level: bool,
        enclosing_is_test: bool,
        depth: usize,
    ) {
        let arg_enclosing = if is_type_level { target } else { owner };
        for &aid in self.arena.children_of(range) {
            let Some(an) = self.arena.get(aid) else {
                continue;
            };
            if let NodePayload::Annotation { name, arguments } = &an.payload {
                let dname = self.arena.slice_trimmed(*name, self.source);
                if dname.is_empty() {
                    continue;
                }
                let mut args = Vec::new();
                let arg_ids: Vec<NodeId> = self.arena.children_of(*arguments).to_vec();
                for (idx, arg_id) in arg_ids.into_iter().enumerate() {
                    let expr_id = match self.arena.get(arg_id).map(|n| &n.payload) {
                        Some(NodePayload::Argument { expression: Some(e), .. }) => *e,
                        _ => arg_id,
                    };
                    let str_val = self.eval_string_literal(expr_id);
                    if self
                        .effective_policy(enclosing_is_test)
                        .contains(ExtractionPolicy::CALL_LITERALS)
                        && let Some(ref lit_val) = str_val
                    {
                        let role = self
                            .semantics
                            .classify_call_literal_role(dname, lit_val, false);
                        let is_sql = looks_like_sql(lit_val);
                        if should_emit_call_literal(LiteralSyntaxKind::String, role, lit_val, is_sql) {
                            let (d_line, _, d_col, _, _) = span_coords(
                                self.arena.get(expr_id).map_or(an.span, |n| n.span),
                            );
                            let pos = idx.min(u16::MAX as usize) as u16;
                            let lid = self.unique_id(ids::call_literal_id(
                                self.rel_path,
                                d_line,
                                d_col,
                                pos,
                            ));
                            let lit_local = self.push_node(
                                GraphNode::new(
                                    lid,
                                    truncate(lit_val, 80),
                                    NodeData::CallLiteral(CallLiteralProps {
                                        kind: LiteralKind::String,
                                        role,
                                        value: lit_val.clone(),
                                        line: d_line,
                                        col: d_col,
                                        arg_index: pos,
                                        is_test: false,
                                        is_decorator: true,
                                        callee: Some(dname.to_owned()),
                                    }),
                                )
                                .with_file_path(self.rel_path),
                            );
                            self.push_edge(
                                target,
                                lit_local,
                                RelationshipKind::PassesLiteral,
                                EdgeData::LiteralArg(LiteralArgEdgeProps {
                                    arg_index: pos,
                                    role,
                                }),
                            );
                        }
                    }
                    if !enclosing_is_test
                        && let Some(ref sql_txt) = str_val
                        && looks_like_sql(sql_txt)
                    {
                        self.out.semantics.sql_sites.push(CachedSqlSite {
                            enclosing: target,
                            operation: sql_op_verb(sql_txt).to_owned(),
                            raw_sql: sql_txt.clone(),
                            line: an.span.start_line.saturating_add(1),
                        });
                    }
                    if idx < MAX_CALL_ARGS {
                        let dec_raw = self
                            .resolve_object_arg_raw(expr_id)
                            .unwrap_or_else(|| self.node_preview(expr_id));
                        args.push(CachedArg {
                            raw: dec_raw,
                            string_value: str_val,
                            is_numeric: self.is_numeric_literal(expr_id),
                        });
                    }
                    self.visit_expr(expr_id, arg_enclosing, enclosing_is_test, depth + 1);
                }
                self.out.semantics.decorators.push(CachedDecoratorSite {
                    target,
                    owner,
                    target_name: target_name.to_owned(),
                    name: dname.to_owned(),
                    args,
                    is_type_level,
                    line: an.span.start_line.saturating_add(1),
                });
            }
        }
    }

    fn has_test_attr(&self, attrs: &[String]) -> bool {
        let test_attrs = self.semantics.semantic_profile().test_annotations;
        attrs.iter().any(|a| {
            let short = a.rsplit(['.', ':']).next().unwrap_or(a).trim();
            test_attrs.iter().any(|t| t.eq_ignore_ascii_case(short))
        })
    }

    fn namespace_has_test_annotation(&self, children: NodeRange) -> bool {
        let test_attrs = self.semantics.semantic_profile().test_annotations;
        if test_attrs.is_empty() {
            return false;
        }
        for &cid in self.arena.children_of(children) {
            let Some(cn) = self.arena.get(cid) else {
                continue;
            };
            let NodePayload::Annotation { name, arguments } = &cn.payload else {
                continue;
            };
            let aname = self.arena.slice_trimmed(*name, self.source);
            let short = aname.rsplit(['.', ':']).next().unwrap_or(aname).trim();
            if test_attrs.iter().any(|t| t.eq_ignore_ascii_case(short)) {
                return true;
            }
            for &aid in self.arena.children_of(*arguments) {
                let expr_id = match self.arena.get(aid).map(|n| &n.payload) {
                    Some(NodePayload::Argument { expression: Some(e), .. }) => *e,
                    _ => aid,
                };
                if let Some(en) = self.arena.get(expr_id) {
                    let arg_txt = self.arena.slice_trimmed(en.span.slice(), self.source).trim();
                    if test_attrs.iter().any(|t| t.eq_ignore_ascii_case(arg_txt)) {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn type_ref_text(&self, nid: NodeId) -> String {
        self.type_ref_text_depth(nid, 0)
    }

    fn type_ref_text_depth(&self, nid: NodeId, depth: usize) -> String {
        if depth > 64 {
            return String::new();
        }
        let Some(node) = self.arena.get(nid) else {
            return String::new();
        };
        if let NodePayload::TypeReference { name, type_args, .. } = &node.payload {
            let base = self.arena.slice_trimmed(*name, self.source);
            let args = self.arena.children_of(*type_args);
            if args.is_empty() {
                return base.to_owned();
            }
            let arg_strs: Vec<String> = args
                .iter()
                .map(|&a| self.type_ref_text_depth(a, depth + 1))
                .collect();
            return format!("{base}<{}>", arg_strs.join(", "));
        }
        self.expr_text_depth(nid, depth + 1)
    }

    fn expr_text(&self, nid: NodeId) -> String {
        self.expr_text_depth(nid, 0)
    }

    fn expr_text_depth(&self, nid: NodeId, depth: usize) -> String {
        if depth > 64 {
            return String::new();
        }
        let Some(node) = self.arena.get(nid) else {
            return String::new();
        };
        match &node.payload {
            NodePayload::IdentifierExpression { name, .. } => {
                self.arena.slice_trimmed(*name, self.source).to_owned()
            }
            NodePayload::LiteralExpression { value, .. } => {
                self.arena.slice_trimmed(*value, self.source).to_owned()
            }
            NodePayload::MemberAccessExpression { object, member } => {
                let m = self.arena.slice_trimmed(*member, self.source);
                match object
                    .map(|o| self.expr_text_depth(o, depth + 1))
                    .filter(|s| !s.is_empty())
                {
                    Some(o) => format!("{o}.{m}"),
                    None => m.to_owned(),
                }
            }
            _ => {
                let s = (node.span.start_byte as usize).min(self.source.len());
                let e = (node.span.end_byte as usize).min(self.source.len());
                if s <= e && self.source.is_char_boundary(s) && self.source.is_char_boundary(e) {
                    self.source[s..e].trim().to_owned()
                } else {
                    String::new()
                }
            }
        }
    }

    fn node_preview(&self, nid: NodeId) -> String {
        truncate(&self.expr_text(nid), MAX_PREVIEW_LEN)
    }

    fn eval_string_literal(&self, nid: NodeId) -> Option<String> {
        self.eval_string_literal_depth(nid, 0)
    }

    fn eval_string_literal_depth(&self, nid: NodeId, depth: u8) -> Option<String> {
        if depth > 8 {
            return None;
        }
        let node = self.arena.get(nid)?;
        match &node.payload {
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String | LiteralSyntaxKind::RawString | LiteralSyntaxKind::Char,
                value,
            } => Some(unquote_literal(self.arena.slice_trimmed(*value, self.source))),
            NodePayload::IdentifierExpression { name, .. } => {
                let ident = self.arena.slice_trimmed(*name, self.source);
                self.lookup_const(ident).map(str::to_owned).or_else(|| {
                    self.imported_symbols
                        .contains(ident)
                        .then(|| format!("{{{ident}}}"))
                })
            }
            NodePayload::MemberAccessExpression { .. } => {
                let full = self.expr_text(nid);
                let rewritten = if let Some((head, tail)) = full.split_once('.')
                    && let Some(orig) = self.import_aliases.get(head.trim())
                {
                    format!("{orig}.{}", tail.trim())
                } else {
                    full.clone()
                };
                self.lookup_const(&rewritten)
                    .or_else(|| self.lookup_const(&full))
                    .or_else(|| rewritten.rsplit('.').next().and_then(|k| self.lookup_const(k)))
                    .map(str::to_owned)
                    .or_else(|| {
                        let head = rewritten.split('.').next().unwrap_or("").trim();
                        (!head.is_empty() && self.imported_symbols.contains(head))
                            .then(|| format!("{{{rewritten}}}"))
                    })
            }
            NodePayload::InterpolatedStringExpression { parts } => {
                self.eval_interpolated_string_depth(node, *parts, depth)
            }
            NodePayload::ParenthesizedExpression { expression: Some(inner) }
            | NodePayload::TypeCastExpression { expression: Some(inner), .. } => {
                self.eval_string_literal_depth(*inner, depth + 1)
            }
            NodePayload::BinaryExpression {
                operator,
                left: Some(l),
                right: Some(r),
            } => self.eval_binary_string_depth(*operator, *l, *r, depth),
            NodePayload::CallExpression {
                semantics,
                callee,
                method,
                arguments,
                ..
            } => self.eval_call_string_depth(*semantics, *callee, *method, *arguments, depth),
            NodePayload::IndexExpression { index: Some(idx_id), .. } => {
                self.eval_string_literal_depth(*idx_id, depth + 1)
                    .filter(|k| !k.is_empty() && k.len() <= 128 && !k.chars().any(char::is_whitespace))
                    .map(|k| format!("{{{k}}}"))
            }
            NodePayload::SyntaxList { items, .. } => {
                self.eval_syntax_list_string_depth(nid, *items, depth)
            }
            _ => None,
        }
    }

    fn eval_interpolated_string_depth(
        &self,
        node: &ce_uast::UastNode,
        parts: ce_uast::NodeRange,
        depth: u8,
    ) -> Option<String> {
        let slice = self.arena.children_of(parts);
        if !slice.is_empty() {
            let mut out = String::new();
            for &pid in slice {
                if let Some(pn) = self.arena.get(pid) {
                    match &pn.payload {
                        NodePayload::LiteralExpression {
                            kind:
                                LiteralSyntaxKind::String
                                | LiteralSyntaxKind::RawString
                                | LiteralSyntaxKind::Char,
                            value,
                        } => {
                            let seg = self.arena.slice_str(*value, self.source);
                            let unquoted = if seg.len() >= 2
                                && ((seg.starts_with('"') && seg.ends_with('"'))
                                    || (seg.starts_with('\'') && seg.ends_with('\''))
                                    || (seg.starts_with('`') && seg.ends_with('`')))
                            {
                                &seg[1..seg.len() - 1]
                            } else {
                                seg
                            };
                            out.push_str(unquoted);
                        }
                        NodePayload::SyntaxList { items, .. } => {
                            let kids = self.arena.children_of(*items);
                            if kids.is_empty() {
                                out.push_str(&self.expr_text(pid));
                            } else {
                                for &cid in kids {
                                    if let Some(v) = self.eval_string_literal_depth(cid, depth + 1)
                                    {
                                        out.push_str(&v);
                                    } else {
                                        let raw_c = self.expr_text(cid);
                                        if raw_c.is_empty() {
                                            out.push('*');
                                        } else {
                                            out.push('{');
                                            out.push_str(raw_c.trim_matches(['{', '}', '$']));
                                            out.push('}');
                                        }
                                    }
                                }
                            }
                        }
                        _ => {
                            if let Some(v) = self.eval_string_literal_depth(pid, depth + 1) {
                                out.push_str(&v);
                            } else {
                                let raw_p = self.expr_text(pid);
                                if raw_p.is_empty() {
                                    out.push('*');
                                } else {
                                    out.push('{');
                                    out.push_str(raw_p.trim_matches(['{', '}', '$']));
                                    out.push('}');
                                }
                            }
                        }
                    }
                }
            }
            return (!out.is_empty()).then_some(out);
        }
        let raw = self.arena.slice_trimmed(
            ce_uast::SourceSlice::new(node.span.start_byte as usize, node.span.end_byte as usize),
            self.source,
        );
        let trimmed = raw
            .trim_start_matches(['$', '@', 'f', 'F', 'r', 'R'])
            .trim_matches(['"', '\'', '`']);
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    }

    fn eval_binary_string_depth(
        &self,
        operator: ce_uast::SourceSlice,
        l: NodeId,
        r: NodeId,
        depth: u8,
    ) -> Option<String> {
        let op = self.arena.slice_trimmed(operator, self.source);
        if op == "+" {
            if let Some(mut a) = self.eval_string_literal_depth(l, depth + 1) {
                if let Some(b) = self.eval_string_literal_depth(r, depth + 1) {
                    a.push_str(&b);
                } else if Self::is_url_or_route_or_sql_lead(&a) {
                    a.push_str(&self.placeholder_for_expr(r));
                } else {
                    return None;
                }
                Some(a)
            } else if let Some(b) = self.eval_string_literal_depth(r, depth + 1) {
                if b.starts_with('/')
                    && matches!(
                        self.arena.get(l).map(|n| &n.payload),
                        Some(
                            NodePayload::IdentifierExpression { .. }
                                | NodePayload::MemberAccessExpression { .. }
                        )
                    )
                {
                    let l_raw = self.expr_text(l);
                    if !l_raw.is_empty()
                        && !Self::is_ignored_runtime_var_prefix(&l_raw)
                        && !l_raw.chars().any(char::is_whitespace)
                    {
                        Some(format!("{{{l_raw}}}{b}"))
                    } else {
                        None
                    }
                } else if looks_like_sql(&b) {
                    Some(format!("{}{b}", self.placeholder_for_expr(l)))
                } else {
                    None
                }
            } else {
                None
            }
        } else if op == "%" {
            let fmt = self.eval_string_literal_depth(l, depth + 1)?;
            if !fmt.as_bytes().contains(&b'%') {
                return None;
            }
            let (pos_args, named_args) = self.extract_percent_format_args(r, depth + 1);
            Some(ce_semantics::format_sprintf_template_full(
                &fmt,
                &pos_args,
                &named_args,
            ))
        } else if op == "??" || op == "||" {
            self.eval_string_literal_depth(l, depth + 1)
                .or_else(|| self.eval_string_literal_depth(r, depth + 1))
        } else {
            None
        }
    }

    fn eval_call_string_depth(
        &self,
        semantics: CallValueSemantics,
        callee: Option<NodeId>,
        method: ce_uast::SourceSlice,
        arguments: ce_uast::NodeRange,
        depth: u8,
    ) -> Option<String> {
        let m = self.arena.slice_trimmed(method, self.source);
        let full_c = if m.is_empty() {
            callee.map(|c| self.expr_text(c)).unwrap_or_default()
        } else {
            m.to_owned()
        };
        let short_m = full_c.rsplit(['.', ':']).next().unwrap_or(&full_c).trim();
        let args = self.arena.children_of(arguments);
        if semantics == CallValueSemantics::StringFormat || short_m.eq_ignore_ascii_case("sprintf")
        {
            let first_expr = args.first().and_then(|&aid| self.arg_expr_id(aid))?;
            let fmt = self.eval_string_literal_depth(first_expr, depth + 1)?;
            let rest: Vec<String> = args
                .iter()
                .skip(1)
                .map(|&aid| {
                    self.arg_expr_id(aid)
                        .and_then(|e| {
                            self.eval_string_literal_depth(e, depth + 1)
                                .or_else(|| Some(self.placeholder_for_expr(e)))
                        })
                        .unwrap_or_else(|| "{param}".to_owned())
                })
                .collect();
            Some(ce_semantics::format_sprintf_template(&fmt, &rest))
        } else if short_m == "format"
            && let Some(c_id) = callee
            && let Some(NodePayload::MemberAccessExpression {
                object: Some(obj_id),
                ..
            }) = self.arena.get(c_id).map(|n| &n.payload)
            && let Some(fmt) = self.eval_string_literal_depth(*obj_id, depth + 1)
            && fmt.as_bytes().contains(&b'{')
        {
            let (pos_args, kw_args) = self.extract_brace_format_args(args, depth + 1);
            Some(ce_semantics::format_brace_template(&fmt, &pos_args, &kw_args))
        } else if args.len() == 1
            && Self::is_uri_parse_method(short_m)
            && Self::is_uri_receiver(&callee.map(|c| self.expr_text(c)).unwrap_or_default())
        {
            let inner = self.arg_expr_id(args[0])?;
            self.eval_string_literal_depth(inner, depth + 1)
        } else if args.is_empty() && !full_c.is_empty() && !full_c.contains('.') && !full_c.contains(':') {
            self.lookup_const(&full_c).map(str::to_owned).or_else(|| {
                self.imported_symbols
                    .contains(full_c.as_str())
                    .then(|| format!("{{{full_c}}}"))
            })
        } else {
            None
        }
    }

    fn eval_syntax_list_string_depth(
        &self,
        nid: NodeId,
        items: ce_uast::NodeRange,
        depth: u8,
    ) -> Option<String> {
        let kids = self.arena.children_of(items);
        if kids.len() == 1 {
            self.eval_string_literal_depth(kids[0], depth + 1)
        } else if kids.len() == 2
            && matches!(
                self.arena.get(kids[0]).map(|n| &n.payload),
                Some(NodePayload::IdentifierExpression { .. })
            )
            && self.expr_text(kids[1]).starts_with("=>")
        {
            self.eval_string_literal_depth(kids[1], depth + 1)
        } else {
            let raw = self.expr_text(nid);
            if raw.ends_with(']')
                && let Some((_, tail)) = raw.rsplit_once('[')
                && let Some(inner) = tail.strip_suffix(']')
            {
                let t = inner.trim();
                if ((t.starts_with('"') && t.ends_with('"'))
                    || (t.starts_with('\'') && t.ends_with('\'')))
                    && t.len() >= 3
                {
                    let k = &t[1..t.len() - 1];
                    if !k.is_empty() && k.len() <= 128 && !k.chars().any(char::is_whitespace) {
                        return Some(format!("{{{k}}}"));
                    }
                }
            }
            None
        }
    }

    fn is_url_or_route_or_sql_lead(s: &str) -> bool {
        s.starts_with("http://")
            || s.starts_with("https://")
            || s.starts_with('/')
            || starts_with_sql_lead(s)
    }

    fn is_ignored_runtime_var_prefix(s: &str) -> bool {
        s.starts_with("process.") || s.starts_with("req.")
    }

    fn is_uri_parse_method(short_m: &str) -> bool {
        matches!(
            short_m.to_ascii_lowercase().as_str(),
            "create" | "parse" | "fromstring" | "of"
        )
    }

    fn is_uri_receiver(callee_text: &str) -> bool {
        matches!(
            callee_text
                .rsplit('.')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str(),
            "uri" | "url"
        )
    }

    fn arg_expr_id(&self, nid: NodeId) -> Option<NodeId> {
        match self.arena.get(nid).map(|n| &n.payload)? {
            NodePayload::Argument { expression, .. } => expression.or(Some(nid)),
            _ => Some(nid),
        }
    }

    fn extract_percent_format_args(
        &self,
        rhs_id: NodeId,
        depth: u8,
    ) -> (Vec<String>, Vec<(String, String)>) {
        let mut pos = Vec::new();
        let mut named = Vec::new();
        let Some(node) = self.arena.get(rhs_id) else {
            return (pos, named);
        };
        match &node.payload {
            NodePayload::ParenthesizedExpression { expression: Some(inner) } => {
                return self.extract_percent_format_args(*inner, depth);
            }
            NodePayload::CollectionExpression {
                kind: CollectionSyntaxKind::Tuple | CollectionSyntaxKind::Array,
                elements,
            } => {
                for &eid in self.arena.children_of(*elements) {
                    let val = self
                        .eval_string_literal_depth(eid, depth)
                        .unwrap_or_else(|| self.placeholder_for_expr(eid));
                    pos.push(val);
                }
            }
            NodePayload::CollectionExpression {
                kind: CollectionSyntaxKind::Map,
                elements,
            } => {
                for &eid in self.arena.children_of(*elements) {
                    if let Some(NodePayload::KeyValueExpression { key, value: Some(vid) }) =
                        self.arena.get(eid).map(|n| &n.payload)
                    {
                        let k = unquote_literal(self.arena.slice_trimmed(*key, self.source));
                        if !k.is_empty() {
                            let val = self
                                .eval_string_literal_depth(*vid, depth)
                                .unwrap_or_else(|| self.placeholder_for_expr(*vid));
                            named.push((k, val));
                        }
                    }
                }
            }
            _ => {
                let val = self
                    .eval_string_literal_depth(rhs_id, depth)
                    .unwrap_or_else(|| self.placeholder_for_expr(rhs_id));
                pos.push(val);
            }
        }
        (pos, named)
    }

    fn extract_brace_format_args(
        &self,
        args: &[NodeId],
        depth: u8,
    ) -> (Vec<String>, Vec<(String, String)>) {
        let mut pos = Vec::new();
        let mut kw = Vec::new();
        for &aid in args {
            if let Some(NodePayload::Argument {
                name,
                expression: Some(eid),
            }) = self.arena.get(aid).map(|n| &n.payload)
            {
                let k = self.arena.slice_trimmed(*name, self.source);
                let val = self
                    .eval_string_literal_depth(*eid, depth)
                    .unwrap_or_else(|| self.placeholder_for_expr(*eid));
                if k.is_empty() {
                    pos.push(val);
                } else {
                    kw.push((k.to_owned(), val));
                }
            } else {
                let val = self
                    .eval_string_literal_depth(aid, depth)
                    .unwrap_or_else(|| self.placeholder_for_expr(aid));
                pos.push(val);
            }
        }
        (pos, kw)
    }

    fn placeholder_for_expr(&self, eid: NodeId) -> String {
        let raw = self.expr_text(eid);
        let tail = raw.rsplit(['.', ':']).next().unwrap_or(&raw).trim();
        if !tail.is_empty()
            && tail.len() <= 48
            && tail.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            format!("{{{tail}}}")
        } else {
            "{param}".to_owned()
        }
    }

    fn lookup_const(&self, key: &str) -> Option<&str> {
        for frame in self.local_consts_stack.iter().rev() {
            if let Some(v) = frame.get(key) {
                return Some(v.as_str());
            }
        }
        self.consts_env.get(key).map(String::as_str)
    }

    fn try_record_getter_const(&mut self, name: &str, body: NodeId, is_exported: bool) {
        let Some(expr_id) = self.unwrap_single_return_expr(body) else {
            return;
        };
        if let Some(val) = self.eval_string_literal(expr_id) {
            self.record_const_binding(name, &val, true, is_exported);
            return;
        }
        let raw = self.expr_text(expr_id);
        let t = raw.trim();
        if t.is_empty() || t.len() > 200 || t.contains('(') || t.contains('\n') {
            return;
        }
        let rewritten = if let Some((head, tail)) = t.split_once('.')
            && let Some(orig) = self.import_aliases.get(head.trim())
        {
            format!("{orig}.{}", tail.trim())
        } else {
            t.to_owned()
        };
        if rewritten
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'$'))
        {
            let tpl = format!("{{{rewritten}}}");
            self.record_const_binding(name, &tpl, true, is_exported);
        }
    }

    fn unwrap_single_return_expr(&self, mut nid: NodeId) -> Option<NodeId> {
        for _ in 0..4 {
            let node = self.arena.get(nid)?;
            match &node.payload {
                NodePayload::BlockStatement { statements, .. } => {
                    let stmts = self.arena.children_of(*statements);
                    if stmts.len() != 1 {
                        return None;
                    }
                    nid = stmts[0];
                }
                NodePayload::SyntaxList { items, .. } => {
                    let kids = self.arena.children_of(*items);
                    if kids.len() != 1 {
                        return None;
                    }
                    nid = kids[0];
                }
                NodePayload::ReturnStatement {
                    expression: Some(v),
                    ..
                } => {
                    return Some(*v);
                }
                _ => return Some(nid),
            }
        }
        None
    }

    fn record_const_binding(&mut self, name: &str, val: &str, to_global: bool, is_exported: bool) {
        if name.is_empty() || val.is_empty() || val.len() > 512 {
            return;
        }
        if let Some(frame) = self.local_consts_stack.last_mut() {
            frame.insert(name.to_owned(), val.to_owned());
        }
        if to_global {
            self.consts_env.entry(name.to_owned()).or_insert_with(|| val.to_owned());
            if self.policy.contains(ExtractionPolicy::CONST_TABLES) && is_relevant_const_value(val) {
                self.out.consts.push(ConstEntry {
                    name: name.to_owned(),
                    value: val.to_owned(),
                    is_exported,
                    is_call_derived: false,
                });
            }
        }
    }

    fn record_call_derived_const_binding(&mut self, name: &str, val: &str, is_exported: bool) {
        if !self.policy.contains(ExtractionPolicy::CONST_TABLES)
            || name.is_empty()
            || val.is_empty()
            || val.len() > 128
            || !is_relevant_const_value(val)
        {
            return;
        }
        if self.out.consts.iter().any(|c| c.name == name && !c.is_call_derived) {
            return;
        }
        self.out.consts.push(ConstEntry {
            name: name.to_owned(),
            value: val.to_owned(),
            is_exported,
            is_call_derived: true,
        });
    }

    fn eval_single_string_arg_call(&self, nid: NodeId) -> Option<String> {
        let target_id = self.unwrap_const_expr(nid);
        let node = self.arena.get(target_id)?;
        let NodePayload::CallExpression {
            kind, arguments, ..
        } = &node.payload
        else {
            return None;
        };
        if *kind == ce_uast::CallSyntaxKind::Constructor {
            return None;
        }
        let args = self.arena.children_of(*arguments);
        if args.len() != 1 {
            return None;
        }
        let arg_expr = match self.arena.get(args[0]).map(|n| &n.payload) {
            Some(NodePayload::Argument {
                expression: Some(e),
                ..
            }) => *e,
            _ => args[0],
        };
        let val = self.eval_string_literal(arg_expr)?;
        let trimmed = val.trim();
        if trimmed.len() < 2
            || trimmed.len() > 128
            || trimmed.chars().any(char::is_whitespace)
            || !trimmed
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/' | b':' | b'@'))
            || trimmed.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            || matches!(
                trimmed.to_ascii_lowercase().as_str(),
                "true" | "false" | "null" | "undefined"
            )
        {
            return None;
        }
        Some(trimmed.to_owned())
    }

    fn resolve_object_arg_raw(&self, expr_id: NodeId) -> Option<String> {
        let obj = self.arena.get(expr_id)?;
        let NodePayload::CollectionExpression {
            kind: ce_uast::CollectionSyntaxKind::Object,
            elements,
        } = &obj.payload
        else {
            return None;
        };
        let elems = self.arena.children_of(*elements);
        if elems.is_empty() {
            return None;
        }
        let mut parts: Vec<String> = Vec::with_capacity(elems.len());
        let mut modified = false;
        for &eid in elems {
            if let Some(en) = self.arena.get(eid)
                && let NodePayload::KeyValueExpression { key, value: Some(vid) } = &en.payload
            {
                let k = self.arena.slice_trimmed(*key, self.source);
                if let Some(val) = self.eval_string_literal(*vid) {
                    let v_raw = self.expr_text(*vid);
                    if !(v_raw.starts_with('"') || v_raw.starts_with('\'') || v_raw.starts_with('`')) {
                        modified = true;
                    }
                    parts.push(format!("{k}: \"{}\"", val.replace('"', "\\\"")));
                } else {
                    let v_raw = self.expr_text(*vid);
                    if matches!(
                        self.arena.get(*vid).map(|n| &n.payload),
                        Some(
                            NodePayload::IdentifierExpression { .. }
                                | NodePayload::MemberAccessExpression { .. }
                                | NodePayload::IndexExpression { .. }
                        )
                    ) {
                        modified = true;
                        parts.push(format!("{k}: \"{{{v_raw}}}\""));
                    } else {
                        parts.push(format!("{k}: {v_raw}"));
                    }
                }
            }
        }
        if modified {
            Some(format!("{{ {} }}", parts.join(", ")))
        } else {
            None
        }
    }

    fn unwrap_const_expr(&self, mut nid: NodeId) -> NodeId {
        for _ in 0..4 {
            match self.arena.get(nid).map(|n| &n.payload) {
                Some(
                    NodePayload::TypeCastExpression { expression: Some(inner), .. }
                    | NodePayload::ParenthesizedExpression { expression: Some(inner) },
                ) => {
                    nid = *inner;
                }
                _ => break,
            }
        }
        nid
    }

    fn emit_object_const(
        &mut self,
        name: String,
        val: String,
        emit_to_out: bool,
        is_exported: bool,
        is_call_derived: bool,
    ) {
        if name.is_empty() || val.is_empty() || val.len() > 512 {
            return;
        }
        if !is_call_derived {
            self.consts_env
                .entry(name.clone())
                .or_insert_with(|| val.clone());
        }
        if !emit_to_out
            || !self.policy.contains(ExtractionPolicy::CONST_TABLES)
            || !is_relevant_const_value(&val)
        {
            return;
        }
        if let Some(existing) = self.out.consts.iter_mut().find(|c| c.name == name) {
            if existing.is_call_derived && !is_call_derived {
                existing.value = val;
                existing.is_call_derived = false;
            }
            if is_exported {
                existing.is_exported = true;
            }
            return;
        }
        self.out.consts.push(ConstEntry {
            name,
            value: val,
            is_exported,
            is_call_derived,
        });
    }

    fn record_object_consts(
        &mut self,
        prefix: &str,
        init_id: NodeId,
        emit_to_out: bool,
        is_exported: bool,
        depth: u8,
    ) {
        if depth > 4 {
            return;
        }
        let target_id = self.unwrap_const_expr(init_id);
        let Some(init_node) = self.arena.get(target_id) else {
            return;
        };
        if let NodePayload::CollectionExpression {
            kind: ce_uast::CollectionSyntaxKind::Object,
            elements,
        } = &init_node.payload
        {
            let elems: Vec<NodeId> = self.arena.children_of(*elements).to_vec();
            for eid in elems {
                if let Some(en) = self.arena.get(eid)
                    && let NodePayload::KeyValueExpression { key, value: Some(vid) } = &en.payload
                {
                    let k = unquote_literal(self.arena.slice_trimmed(*key, self.source));
                    if k.is_empty() {
                        continue;
                    }
                    let qualified = format!("{prefix}.{k}");
                    if let Some(val) = self.eval_string_literal(*vid) {
                        self.emit_object_const(qualified, val, emit_to_out, is_exported, false);
                    } else if let Some(val) = self.eval_single_string_arg_call(*vid) {
                        self.emit_object_const(qualified, val, emit_to_out, is_exported, true);
                    } else {
                        self.record_object_consts(&qualified, *vid, emit_to_out, is_exported, depth + 1);
                    }
                }
            }
        } else if let NodePayload::CollectionExpression {
            kind: ce_uast::CollectionSyntaxKind::Array,
            elements,
        } = &init_node.payload
        {
            let elems: Vec<NodeId> = self.arena.children_of(*elements).to_vec();
            for eid in elems {
                let elem_id = self.unwrap_const_expr(eid);
                if let Some(en) = self.arena.get(elem_id)
                    && let NodePayload::CollectionExpression {
                        kind: ce_uast::CollectionSyntaxKind::Object,
                        elements: obj_elems,
                    } = &en.payload
                {
                    let mut route_key: Option<String> = None;
                    let mut route_path: Option<String> = None;
                    for &kv_id in self.arena.children_of(*obj_elems) {
                        if let Some(kvn) = self.arena.get(kv_id)
                            && let NodePayload::KeyValueExpression { key, value: Some(vid) } = &kvn.payload
                        {
                            let k = unquote_literal(self.arena.slice_trimmed(*key, self.source));
                            if let Some(v) = self.eval_string_literal(*vid) {
                                if matches!(k.as_str(), "route" | "key" | "name") && route_key.is_none() {
                                    route_key = Some(v);
                                } else if Self::is_route_path_prop_key(&k) && route_path.is_none() {
                                    route_path = Some(v);
                                }
                            }
                        }
                    }
                    if let (Some(rk), Some(rp)) = (route_key, route_path) {
                        let qual = format!("{prefix}.{rk}");
                        self.emit_object_const(qual, rp, emit_to_out, is_exported, false);
                    }
                }
            }
        }
    }

    fn is_route_path_prop_key(k: &str) -> bool {
        matches!(k, "path" | "url" | "endpoint" | "value")
    }

    fn record_destructured_consts(
        &mut self,
        lhs_name: &str,
        init_id: NodeId,
        to_global: bool,
        is_exported: bool,
    ) {
        let trimmed = lhs_name.trim();
        let Some(inner) = trimmed.strip_prefix('{').and_then(|s| s.strip_suffix('}')) else {
            return;
        };
        let obj_name = self.expr_text(init_id);
        if obj_name.is_empty() {
            return;
        }
        for part in inner.split(',') {
            let entry = part.trim();
            if entry.is_empty() {
                continue;
            }
            let (prop, alias) = if let Some((k, v)) = entry.split_once(':') {
                (k.trim(), v.trim())
            } else {
                (entry, entry)
            };
            let lookup_key = format!("{obj_name}.{prop}");
            if let Some(val) = self.lookup_const(&lookup_key).or_else(|| self.lookup_const(prop)) {
                let v = val.to_owned();
                self.record_const_binding(alias, &v, to_global, is_exported);
            } else {
                let head = obj_name.split('.').next().unwrap_or("").trim();
                if !head.is_empty()
                    && (self.imported_symbols.contains(head)
                        || self.import_aliases.contains_key(head))
                {
                    let placeholder = format!("{{{lookup_key}}}");
                    self.record_const_binding(alias, &placeholder, to_global, is_exported);
                } else if alias != prop
                    && !prop.is_empty()
                    && !alias.is_empty()
                    && prop.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
                    && alias.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
                {
                    self.record_const_binding(alias, prop, to_global, false);
                }
            }
        }
    }

    fn preseed_module_consts(&mut self, root: NodeId) {
        let mut decls = Vec::new();
        self.collect_top_const_decls(root, None, &mut decls, 0);
        for _pass in 0..3 {
            let mut changed = false;
            for (name, qual, init_id) in &decls {
                if let Some(val) = self.eval_string_literal(*init_id) {
                    if !self.consts_env.contains_key(name.as_str()) {
                        self.consts_env.insert(name.clone(), val.clone());
                        changed = true;
                    }
                    if let Some(q) = qual
                        && !self.consts_env.contains_key(q.as_str())
                    {
                        self.consts_env.insert(q.clone(), val);
                        changed = true;
                    }
                } else {
                    self.record_object_consts(name, *init_id, false, false, 0);
                    if let Some(q) = qual {
                        self.record_object_consts(q, *init_id, false, false, 0);
                    }
                    self.record_callable_table_binding(name, *init_id, true);
                }
            }
            if !changed {
                break;
            }
        }
    }

    fn collect_top_const_decls(
        &self,
        nid: NodeId,
        enc_type: Option<&str>,
        out: &mut Vec<(String, Option<String>, NodeId)>,
        depth: u8,
    ) {
        if depth > 6 {
            return;
        }
        let Some(node) = self.arena.get(nid) else {
            return;
        };
        let mut next_type: Option<String> = None;
        match &node.payload {
            NodePayload::FunctionDeclaration { .. } | NodePayload::LambdaExpression { .. } => return,
            NodePayload::TypeDeclaration { name, .. } => {
                let tn = self.arena.slice_trimmed(*name, self.source);
                if !tn.is_empty() {
                    next_type = Some(match enc_type {
                        Some(p) => format!("{p}.{tn}"),
                        None => tn.to_owned(),
                    });
                }
            }
            NodePayload::VariableDeclaration {
                name,
                initializer: Some(init),
                ..
            }
            | NodePayload::MemberDeclaration {
                name,
                initializer: Some(init),
                ..
            } => {
                let n = self.arena.slice_trimmed(*name, self.source);
                if !n.is_empty() {
                    let qual = enc_type.map(|t| format!("{t}.{n}"));
                    out.push((n.to_owned(), qual, *init));
                }
            }
            _ => {}
        }
        let child_enc = next_type.as_deref().or(enc_type);
        let mut kids = Vec::new();
        self.arena.visit_direct_children(nid, |c| kids.push(c));
        for c in kids {
            self.collect_top_const_decls(c, child_enc, out, depth + 1);
        }
    }

    fn collect_type_ref_args(&self, nid: NodeId, out: &mut Vec<String>, depth: u8) {
        if depth > 6 {
            return;
        }
        let Some(node) = self.arena.get(nid) else {
            return;
        };
        if let NodePayload::TypeReference { name, type_args, .. } = &node.payload {
            if depth > 0 {
                let n = self.arena.slice_trimmed(*name, self.source);
                if !n.is_empty() {
                    out.push(n.to_owned());
                }
            }
            for &arg in self.arena.children_of(*type_args) {
                self.collect_type_ref_args(arg, out, depth + 1);
            }
        } else if depth > 0 {
            let txt = self.expr_text(nid);
            if !txt.is_empty() {
                out.push(txt);
            }
        }
    }

    fn collect_resource_target_types(&self, body: NodeId) -> FxHashMap<u32, String> {
        let mut out = FxHashMap::default();
        self.arena.walk_preorder_pruning(body, |nid| {
            let Some(node) = self.arena.get(nid) else {
                return false;
            };
            if nid != body
                && matches!(
                    node.payload,
                    NodePayload::FunctionDeclaration { .. } | NodePayload::TypeDeclaration { .. }
                )
            {
                return false;
            }
            if let NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Using | ControlFlowKind::Defer,
                condition,
                children,
                ..
            } = &node.payload
            {
                let mut found: Option<String> = None;
                if let Some(cid) = condition {
                    found = self.extract_resource_type_from_node(*cid);
                }
                if found.is_none() {
                    for &ch in self.arena.children_of(*children) {
                        if let Some(ty) = self.extract_resource_type_from_node(ch) {
                            found = Some(ty);
                            break;
                        }
                    }
                }
                if let Some(ty) = found {
                    out.insert(node.span.start_line.saturating_add(1), ty);
                }
            }
            true
        });
        out
    }

    fn extract_resource_type_from_node(&self, nid: NodeId) -> Option<String> {
        let node = self.arena.get(nid)?;
        match &node.payload {
            NodePayload::VariableDeclaration {
                type_ref,
                initializer,
                ..
            } => {
                if let Some(tr) = type_ref {
                    let dt = self.type_ref_text(*tr);
                    let short = strip_generics(&dt);
                    if !short.is_empty() && short != "var" && short != "auto" {
                        return Some(short.to_owned());
                    }
                }
                initializer.and_then(|init| self.inferred_constructor_type(init))
            }
            NodePayload::CallExpression {
                kind: CallSyntaxKind::Constructor,
                ..
            } => self.inferred_constructor_type(nid),
            NodePayload::SyntaxList { items, .. } => {
                for &c in self.arena.children_of(*items) {
                    if let Some(t) = self.extract_resource_type_from_node(c) {
                        return Some(t);
                    }
                }
                None
            }
            _ => None,
        }
    }

    fn is_numeric_literal(&self, nid: NodeId) -> bool {
        matches!(
            self.arena.get(nid).map(|n| &n.payload),
            Some(NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Integer | LiteralSyntaxKind::Float,
                ..
            })
        )
    }

    fn inferred_builtin_container_type(&self, nid: NodeId) -> Option<&'static str> {
        let node = self.arena.get(nid)?;
        match &node.payload {
            NodePayload::ParenthesizedExpression { expression: Some(inner) } => {
                self.inferred_builtin_container_type(*inner)
            }
            NodePayload::CollectionExpression { kind, .. } => match kind {
                CollectionSyntaxKind::Map => Some("__builtin_map__"),
                CollectionSyntaxKind::Array | CollectionSyntaxKind::Tuple => Some("__builtin_list__"),
                CollectionSyntaxKind::Set => Some("__builtin_set__"),
                _ => None,
            },
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String | LiteralSyntaxKind::RawString,
                ..
            } => Some("__builtin_str__"),
            NodePayload::CallExpression {
                receiver, method, ..
            } if receiver.is_empty() => {
                let m = self.arena.slice_trimmed(*method, self.source);
                self.semantics
                    .semantic_profile()
                    .builtin_callables
                    .contains(&m)
                    .then_some("__builtin_value__")
            }
            _ => None,
        }
    }

    fn extract_callable_ref(&self, nid: NodeId) -> Option<(String, Option<String>)> {
        let node = self.arena.get(nid)?;
        match &node.payload {
            NodePayload::IdentifierExpression { name, .. } => {
                let ident = self.arena.slice_trimmed(*name, self.source);
                if !ident.is_empty()
                    && ident.len() <= 80
                    && !is_bool_or_null_literal(ident)
                    && !self
                        .semantics
                        .semantic_profile()
                        .builtin_callables
                        .contains(&ident)
                {
                    Some((ident.to_owned(), None))
                } else {
                    None
                }
            }
            NodePayload::MemberAccessExpression { object: Some(obj), member } => {
                let m = self.arena.slice_trimmed(*member, self.source);
                let recv = self.expr_text(*obj);
                if !m.is_empty() && !recv.is_empty() && !recv.contains('(') {
                    Some((m.to_owned(), Some(recv)))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn record_callable_table_binding(&mut self, var_name: &str, init_id: NodeId, is_file_scope: bool) {
        let Some(node) = self.arena.get(init_id) else {
            return;
        };
        let mut refs: Vec<(String, Option<String>)> = Vec::new();
        match &node.payload {
            NodePayload::CollectionExpression {
                kind: CollectionSyntaxKind::Map,
                elements,
            } => {
                for &eid in self.arena.children_of(*elements) {
                    if let Some(NodePayload::KeyValueExpression { value: Some(vid), .. }) =
                        self.arena.get(eid).map(|n| &n.payload)
                        && let Some(cref) = self.extract_callable_ref(*vid)
                        && !refs.contains(&cref)
                    {
                        refs.push(cref);
                    }
                }
            }
            NodePayload::CollectionExpression {
                kind: CollectionSyntaxKind::Array | CollectionSyntaxKind::Tuple,
                elements,
            } => {
                for &eid in self.arena.children_of(*elements) {
                    if let Some(cref) = self.extract_callable_ref(eid)
                        && !refs.contains(&cref)
                    {
                        refs.push(cref);
                    }
                }
            }
            // Propagate table lookup (`handler = steps.get(level)` or `handler = steps[level]`).
            NodePayload::IndexExpression { object: Some(obj), .. } => {
                let tbl = self.expr_text(*obj);
                if let Some(found) = self.lookup_callable_table(&tbl) {
                    refs = found.to_vec();
                }
            }
            NodePayload::CallExpression {
                receiver, method, ..
            } => {
                let m = self.arena.slice_trimmed(*method, self.source);
                let r = self.arena.slice_trimmed(*receiver, self.source);
                if m == "get"
                    && !r.is_empty()
                    && let Some(found) = self.lookup_callable_table(r)
                {
                    refs = found.to_vec();
                }
            }
            _ => {}
        }
        if refs.is_empty() {
            return;
        }
        if is_file_scope || self.local_callable_tables_stack.is_empty() {
            self.file_callable_tables.insert(var_name.to_owned(), refs);
        } else if let Some(top) = self.local_callable_tables_stack.last_mut() {
            top.insert(var_name.to_owned(), refs);
        }
    }

    fn lookup_callable_table(&self, name: &str) -> Option<&[(String, Option<String>)]> {
        let trimmed = name.trim();
        for scope in self.local_callable_tables_stack.iter().rev() {
            if let Some(v) = scope.get(trimmed) {
                return Some(v.as_slice());
            }
        }
        self.file_callable_tables.get(trimmed).map(Vec::as_slice)
    }

    fn resolve_callable_table_for_call(
        &self,
        callee: Option<NodeId>,
        recv: &str,
        meth: &str,
    ) -> Vec<(String, Option<String>)> {
        if let Some(cid) = callee
            && let Some(cn) = self.arena.get(cid)
        {
            match &cn.payload {
                // `steps.get(level)(...)`
                NodePayload::CallExpression {
                    receiver, method, ..
                } => {
                    let inner_m = self.arena.slice_trimmed(*method, self.source);
                    let inner_r = self.arena.slice_trimmed(*receiver, self.source);
                    if inner_m == "get"
                        && !inner_r.is_empty()
                        && let Some(found) = self.lookup_callable_table(inner_r)
                    {
                        return found.to_vec();
                    }
                }
                // `steps[level](...)`
                NodePayload::IndexExpression { object: Some(obj), .. } => {
                    let tbl = self.expr_text(*obj);
                    if let Some(found) = self.lookup_callable_table(&tbl) {
                        return found.to_vec();
                    }
                }
                _ => {}
            }
        }
        // `handler = steps.get(level); handler(...)`
        if recv.is_empty()
            && let Some(found) = self.lookup_callable_table(meth)
        {
            return found.to_vec();
        }
        Vec::new()
    }

    fn inferred_constructor_type(&self, nid: NodeId) -> Option<String> {
        let mut node = self.arena.get(nid)?;
        if let NodePayload::UnaryExpression {
            operator,
            operand: Some(inner),
        } = &node.payload
            && self.arena.slice_trimmed(*operator, self.source) == "&"
        {
            node = self.arena.get(*inner)?;
        }
        if let NodePayload::CallExpression {
            kind,
            method,
            callee,
            receiver,
            ..
        } = &node.payload
        {
            if *kind == CallSyntaxKind::Constructor {
                let m = self.arena.slice_trimmed(*method, self.source);
                let raw = if !m.is_empty() {
                    m.to_owned()
                } else {
                    callee.map(|c| self.expr_text(c)).unwrap_or_default()
                };
                let short = strip_generics(&raw);
                if is_non_primitive_type(short) {
                    return Some(binding_type_name(&raw, self.language));
                }
            } else if matches!(self.language, "csharp" | "razor") {
                let m = self.arena.slice_trimmed(*method, self.source);
                let call = node.span.slice().as_trimmed(self.source);
                if let Some(ty) = resolved_service_type(m, call)
                    && is_non_primitive_type(strip_generics(ty))
                {
                    return Some(binding_type_name(ty, self.language));
                }
            } else if self.language == "python" {
                let recv = self.arena.slice_trimmed(*receiver, self.source);
                let m = self.arena.slice_trimmed(*method, self.source);
                if recv.is_empty() && looks_like_class_ident(m) {
                    return Some(m.to_owned());
                }
            }
        }
        if self.language == "go"
            && matches!(
                node.payload,
                NodePayload::CollectionExpression {
                    kind: CollectionSyntaxKind::Object,
                    ..
                }
            )
        {
            let raw = node.span.slice().as_trimmed(self.source);
            if let Some((head, _)) = raw.split_once('{') {
                let ty = head.trim();
                if !ty.is_empty()
                    && ty.len() <= 120
                    && !ty.contains(char::is_whitespace)
                    && !ty.contains('(')
                    && !ty.starts_with("struct")
                    && !ty.starts_with("map[")
                {
                    let short = strip_generics(ty);
                    if is_non_primitive_type(short) {
                        return Some(binding_type_name(ty, self.language));
                    }
                }
            }
        }
        None
    }

    fn inferred_lambda_return_type(&self, nid: NodeId) -> Option<String> {
        let node = self.arena.get(nid)?;
        let lambda_id = match &node.payload {
            NodePayload::LambdaExpression { .. } => nid,
            NodePayload::CallExpression { arguments, .. } => {
                let args = self.arena.children_of(*arguments);
                if args.len() != 1 {
                    return None;
                }
                let arg_expr = match self.arena.get(args[0]).map(|a| &a.payload) {
                    Some(NodePayload::Argument {
                        expression: Some(e),
                        ..
                    }) => *e,
                    _ => args[0],
                };
                if matches!(
                    self.arena.get(arg_expr).map(|n| &n.payload),
                    Some(NodePayload::LambdaExpression { .. })
                ) {
                    arg_expr
                } else {
                    return None;
                }
            }
            _ => return None,
        };
        let lnode = self.arena.get(lambda_id)?;
        let NodePayload::LambdaExpression {
            body: Some(body_id),
            ..
        } = &lnode.payload
        else {
            return None;
        };
        let bnode = self.arena.get(*body_id)?;
        let start = lnode.span.start_byte as usize;
        let body_start = bnode.span.start_byte as usize;
        if start >= body_start || body_start > self.source.len() {
            return None;
        }
        let header = self.source.get(start..body_start)?.trim();
        let close_paren = header.rfind(')')?;
        let tail = header[close_paren + 1..]
            .trim()
            .trim_start_matches("->")
            .trim_start_matches(':')
            .trim_end_matches("=>")
            .trim();
        if tail.is_empty() || tail.len() > 120 || tail.contains('{') || tail.contains('\n') {
            return None;
        }
        let first = if let Some(inner) = tail.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
            inner.split(',').next().unwrap_or("").trim()
        } else {
            tail
        };
        let ty_token = first.split_whitespace().last().unwrap_or(first).trim();
        let short = strip_generics(ty_token);
        if is_non_primitive_type(short) {
            Some(binding_type_name(ty_token, self.language))
        } else {
            None
        }
    }

    fn infer_rhs_binding_type(&self, rhs: NodeId) -> Option<String> {
        if let Some(ctor_ty) = self.inferred_constructor_type(rhs) {
            return Some(ctor_ty);
        }
        if let Some(NodePayload::TypeCastExpression {
            target_type: Some(tr),
            ..
        }) = self.arena.get(rhs).map(|n| &n.payload)
        {
            let dt = self.type_ref_text(*tr);
            let short = strip_generics(&dt);
            if is_non_primitive_type(short) {
                return Some(binding_type_name(&dt, self.language));
            }
        }
        if let Some(call_marker) = self.concise_call_expr_marker(rhs) {
            return Some(call_marker);
        }
        if let Some(NodePayload::IndexExpression {
            object: Some(obj), ..
        }) = self.arena.get(rhs).map(|n| &n.payload)
        {
            let obj_txt = self.expr_text(*obj);
            if !obj_txt.is_empty()
                && obj_txt.len() <= 200
                && !obj_txt.contains('(')
                && !obj_txt.contains("=>")
            {
                return Some(format!("{obj_txt}[]"));
            }
        }
        if matches!(
            self.arena.get(rhs).map(|n| &n.payload),
            Some(
                NodePayload::MemberAccessExpression { .. }
                    | NodePayload::IdentifierExpression { .. }
            )
        ) {
            let raw_init = self.expr_text(rhs);
            if !raw_init.is_empty()
                && raw_init.len() <= 200
                && !raw_init.contains('(')
                && !raw_init.contains("=>")
            {
                return Some(raw_init);
            }
        }
        None
    }

    fn concise_call_expr_marker(&self, nid: NodeId) -> Option<String> {
        let node = self.arena.get(nid)?;
        let NodePayload::CallExpression {
            kind,
            callee,
            receiver,
            method,
            ..
        } = &node.payload
        else {
            return None;
        };
        if *kind == CallSyntaxKind::Constructor {
            return None;
        }
        let recv = self.arena.slice_trimmed(*receiver, self.source);
        let meth = self.arena.slice_trimmed(*method, self.source);
        if recv.is_empty() && matches!(meth, "require" | "import") {
            return None;
        }
        let head = if !recv.is_empty() && !meth.is_empty() {
            format!("{recv}.{meth}()")
        } else if !meth.is_empty() {
            format!("{meth}()")
        } else if let Some(cid) = callee {
            let txt = self.expr_text(*cid);
            if txt.is_empty() {
                return None;
            }
            format!("{txt}()")
        } else {
            return None;
        };
        (head.len() <= 160 && !head.contains('\n')).then_some(head)
    }

    #[allow(clippy::too_many_arguments)]
    fn extract_import_declaration(
        &mut self,
        span: ce_uast::TextSpan,
        imp: ce_uast::SourceSlice,
        alias: ce_uast::SourceSlice,
        is_reexport: bool,
        specifiers: NodeRange,
        parent: LocalNodeIdx,
        enclosing_type: Option<&str>,
        enclosing_is_test: bool,
        depth: usize,
    ) {
        let target = self
            .arena
            .slice_trimmed(imp, self.source)
            .trim_matches(|c| matches!(c, '"' | '\'' | '`'));
        // Normalize Python dot-relative imports (`.ctx` -> `./ctx`, `.sansio.app` -> `./sansio/app`,
        // `..helpers` -> `../helpers`) so relative file resolution matches them deterministically.
        let py_rel_prefix: Option<String> = if self.language == "python" && target.starts_with('.') {
            let dots = target.bytes().take_while(|&b| b == b'.').count();
            let rest = &target[dots..];
            let base = if dots <= 1 {
                ".".to_owned()
            } else {
                vec![".."; dots - 1].join("/")
            };
            if rest.is_empty() {
                Some(base)
            } else {
                Some(format!("{base}/{}", rest.replace('.', "/")))
            }
        } else {
            None
        };
        let py_pure_dots = self.language == "python"
            && !target.is_empty()
            && target.bytes().all(|b| b == b'.');
        let resolved_target = py_rel_prefix.as_deref().unwrap_or(target);
        let mod_stem = target
            .trim_start_matches('.')
            .rsplit(['.', '/'])
            .next()
            .unwrap_or("")
            .trim();
        let al_top = self.arena.slice_trimmed(alias, self.source);
        if !target.is_empty() {
            self.out.semantics.imports.push(target.to_owned());
            self.out.unresolved_refs.push(LocalUnresolvedRef {
                source: FILE_LOCAL,
                target_name: resolved_target.to_owned(),
                receiver: (!al_top.is_empty()).then(|| al_top.to_owned()),
                kind: RelationshipKind::DependsOn,
                line: Some(span.start_line.saturating_add(1)),
                col: Some(span.start_col.saturating_add(1)),
                call_props: None,
            });
        }
        if !al_top.is_empty() {
            self.imported_symbols.insert(al_top.to_owned());
            if !target.is_empty() {
                self.out.semantics.imported_symbol_sources.push((
                    al_top.to_owned(),
                    al_top.to_owned(),
                    target.to_owned(),
                ));
            }
            if !mod_stem.is_empty() {
                self.out
                    .semantics
                    .import_alias_modules
                    .push((al_top.to_owned(), mod_stem.to_owned()));
            }
        }
        if is_reexport {
            for &spec in self.arena.children_of(specifiers) {
                self.visit_top(spec, parent, enclosing_type, enclosing_is_test, depth + 1);
            }
        } else {
            let spec_children = self.arena.children_of(specifiers);
            if spec_children.is_empty()
                && al_top.is_empty()
                && !target.is_empty()
                && let Some((mod_prefix, tail)) =
                    target.rsplit_once("::").or_else(|| target.rsplit_once('.'))
            {
                let mp = mod_prefix.trim();
                let tl = tail.trim();
                if !mp.is_empty()
                    && !tl.is_empty()
                    && tl != "*"
                    && tl
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    && (tl.as_bytes()[0].is_ascii_uppercase() || target.contains("::"))
                {
                    self.out.semantics.imported_symbol_sources.push((
                        tl.to_owned(),
                        tl.to_owned(),
                        mp.to_owned(),
                    ));
                }
            }
            for &spec in spec_children {
                let raw_spec = self.expr_text(spec);
                let clean = raw_spec
                    .trim()
                    .trim_matches(|c| matches!(c, '{' | '}' | '(' | ')'));
                for item in clean.split(',') {
                    let part = item.trim();
                    let part = part.strip_prefix("type ").map(str::trim).unwrap_or(part);
                    if part.is_empty() {
                        continue;
                    }
                    if let Some((orig, al)) =
                        part.split_once(" as ").or_else(|| part.split_once(':'))
                    {
                        let o = orig.trim();
                        let o = o.strip_prefix("type ").map(str::trim).unwrap_or(o);
                        let a = al.trim();
                        if !o.is_empty() && !a.is_empty() {
                            self.import_aliases.insert(a.to_owned(), o.to_owned());
                            self.imported_symbols.insert(a.to_owned());
                            if !target.is_empty() {
                                self.out.semantics.imported_symbol_sources.push((
                                    a.to_owned(),
                                    o.to_owned(),
                                    target.to_owned(),
                                ));
                            }
                            if !mod_stem.is_empty() {
                                self.out
                                    .semantics
                                    .import_alias_modules
                                    .push((a.to_owned(), mod_stem.to_owned()));
                            } else if py_pure_dots
                                && let Some(ref base) = py_rel_prefix
                            {
                                self.out.unresolved_refs.push(LocalUnresolvedRef {
                                    source: FILE_LOCAL,
                                    target_name: format!("{base}/{o}"),
                                    receiver: Some(a.to_owned()),
                                    kind: RelationshipKind::DependsOn,
                                    line: Some(span.start_line.saturating_add(1)),
                                    col: Some(span.start_col.saturating_add(1)),
                                    call_props: None,
                                });
                                self.out
                                    .semantics
                                    .import_alias_modules
                                    .push((a.to_owned(), o.to_owned()));
                            }
                        }
                    } else if part == "self"
                        && target.contains("::")
                        && let Some((_, tail)) = target.rsplit_once("::")
                        && !tail.is_empty()
                        && tail
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    {
                        self.imported_symbols.insert(tail.to_owned());
                        self.out.semantics.imported_symbol_sources.push((
                            tail.to_owned(),
                            tail.to_owned(),
                            target.to_owned(),
                        ));
                    } else if part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
                    {
                        self.imported_symbols.insert(part.to_owned());
                        if !target.is_empty() {
                            self.out.semantics.imported_symbol_sources.push((
                                part.to_owned(),
                                part.to_owned(),
                                target.to_owned(),
                            ));
                        }
                        if py_pure_dots
                            && let Some(ref base) = py_rel_prefix
                        {
                            self.out.unresolved_refs.push(LocalUnresolvedRef {
                                source: FILE_LOCAL,
                                target_name: format!("{base}/{part}"),
                                receiver: Some(part.to_owned()),
                                kind: RelationshipKind::DependsOn,
                                line: Some(span.start_line.saturating_add(1)),
                                col: Some(span.start_col.saturating_add(1)),
                                call_props: None,
                            });
                            self.out
                                .semantics
                                .import_alias_modules
                                .push((part.to_owned(), part.to_owned()));
                        }
                        if !mod_stem.is_empty() && matches!(part, "router" | "routes") {
                            self.out
                                .semantics
                                .import_alias_modules
                                .push((part.to_owned(), mod_stem.to_owned()));
                        }
                    }
                }
            }
        }
    }

    fn count_string_literals(&self, nid: NodeId, depth: usize) -> u32 {
        if depth > 32 {
            return 0;
        }
        let Some(node) = self.arena.get(nid) else {
            return 0;
        };
        if matches!(
            node.payload,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String | LiteralSyntaxKind::RawString,
                ..
            }
        ) {
            return 1;
        }
        let mut total = 0u32;
        self.arena.visit_direct_children(nid, |c| {
            total = total.saturating_add(self.count_string_literals(c, depth + 1));
        });
        total
    }
}

fn span_coords(span: ce_uast::TextSpan) -> (u32, u32, u32, u32, u32) {
    let sl = span.start_line.saturating_add(1);
    let el = span.end_line.saturating_add(1).max(sl);
    let sc = span.start_col.saturating_add(1);
    let ec = span.end_col.saturating_add(1);
    let loc = el.saturating_sub(sl).saturating_add(1);
    (sl, el, sc, ec, loc)
}

fn count_lines(source: &str) -> u32 {
    if source.is_empty() {
        return 0;
    }
    let nl = source.bytes().filter(|&b| b == b'\n').count();
    let extra = usize::from(!source.ends_with('\n'));
    (nl + extra) as u32
}

fn map_visibility(m: SyntaxModifiers) -> Visibility {
    if m.contains(SyntaxModifiers::PUBLIC) || m.contains(SyntaxModifiers::EXPORT) {
        Visibility::Public
    } else if m.contains(SyntaxModifiers::PROTECTED) {
        Visibility::Protected
    } else if m.contains(SyntaxModifiers::INTERNAL) {
        Visibility::Internal
    } else if m.contains(SyntaxModifiers::PRIVATE) {
        Visibility::Private
    } else {
        Visibility::Unknown
    }
}

fn map_type_kind(k: TypeSyntaxKind) -> TypeKind {
    match k {
        TypeSyntaxKind::Class => TypeKind::Class,
        TypeSyntaxKind::Interface | TypeSyntaxKind::Protocol => TypeKind::Interface,
        TypeSyntaxKind::Struct => TypeKind::Struct,
        TypeSyntaxKind::Record => TypeKind::Record,
        TypeSyntaxKind::Enum | TypeSyntaxKind::SumType => TypeKind::Enum,
        TypeSyntaxKind::Trait => TypeKind::Trait,
        TypeSyntaxKind::Union => TypeKind::Union,
        TypeSyntaxKind::TypeAlias => TypeKind::TypeAlias,
        _ => TypeKind::Other,
    }
}

fn map_fn_kind(k: FunctionSyntaxKind) -> FunctionKind {
    match k {
        FunctionSyntaxKind::Function => FunctionKind::Function,
        FunctionSyntaxKind::Method => FunctionKind::Method,
        FunctionSyntaxKind::Constructor => FunctionKind::Constructor,
        FunctionSyntaxKind::Destructor => FunctionKind::Destructor,
        FunctionSyntaxKind::Accessor => FunctionKind::PropertyAccessor,
        FunctionSyntaxKind::Operator => FunctionKind::Operator,
        FunctionSyntaxKind::Macro => FunctionKind::Macro,
    }
}

fn map_member_kind(k: MemberSyntaxKind) -> MemberKind {
    match k {
        MemberSyntaxKind::Field => MemberKind::Field,
        MemberSyntaxKind::Property => MemberKind::Property,
        MemberSyntaxKind::Event => MemberKind::Event,
        MemberSyntaxKind::Constant => MemberKind::Constant,
        MemberSyntaxKind::EnumMember | MemberSyntaxKind::Variant => MemberKind::EnumMember,
    }
}

fn map_scope_kind(k: UastScopeKind) -> ScopeKind {
    match k {
        UastScopeKind::Branch => ScopeKind::Conditional,
        UastScopeKind::Loop => ScopeKind::Loop,
        UastScopeKind::Try => ScopeKind::Try,
        UastScopeKind::Catch => ScopeKind::Catch,
        UastScopeKind::Finally => ScopeKind::Finally,
        UastScopeKind::Resource => ScopeKind::Using,
        UastScopeKind::Lock => ScopeKind::Lock,
        UastScopeKind::TaskSpawn | UastScopeKind::Effect => ScopeKind::Block,
    }
}

fn map_literal_kind(k: LiteralSyntaxKind) -> LiteralKind {
    match k {
        LiteralSyntaxKind::String | LiteralSyntaxKind::RawString => LiteralKind::String,
        LiteralSyntaxKind::Char => LiteralKind::Char,
        LiteralSyntaxKind::Integer | LiteralSyntaxKind::Float => LiteralKind::Number,
        LiteralSyntaxKind::Boolean => LiteralKind::Boolean,
        LiteralSyntaxKind::Null => LiteralKind::Null,
        LiteralSyntaxKind::Regex => LiteralKind::Regex,
    }
}

/// Filters out low-signal literals (booleans, nulls, empty/punctuation-only strings,
/// trivial numbers `0/1/2/-1`, assertions, and non-SQL formatting strings).
fn should_emit_call_literal(
    lk: LiteralSyntaxKind,
    role: CallLiteralRole,
    value: &str,
    is_sql_lit: bool,
) -> bool {
    if matches!(lk, LiteralSyntaxKind::Boolean | LiteralSyntaxKind::Null) {
        return false;
    }
    if role == CallLiteralRole::Assertion {
        return false;
    }
    if role == CallLiteralRole::Formatting && !is_sql_lit {
        return false;
    }
    let trimmed = value.trim();
    if trimmed.is_empty() || !trimmed.chars().any(char::is_alphanumeric) {
        return false;
    }
    if matches!(lk, LiteralSyntaxKind::Integer | LiteralSyntaxKind::Float)
        && is_trivial_numeric_literal(trimmed)
    {
        return false;
    }
    true
}

#[inline]
fn is_trivial_numeric_literal(trimmed: &str) -> bool {
    ce_semantics::lexicon::is_trivial_numeric_literal(trimmed)
}

/// Only persist `CallArgument` graph nodes when the call carries a semantic role
/// (config, query builder, routing, exception, or reflection). In-memory `call_slices`
/// remain complete for Layer 5 inter-procedural constant propagation regardless.
fn should_emit_call_argument(role: CallLiteralRole) -> bool {
    matches!(
        role,
        CallLiteralRole::Config
            | CallLiteralRole::QueryBuilder
            | CallLiteralRole::Routing
            | CallLiteralRole::Exception
            | CallLiteralRole::Reflection
    )
}

fn map_sql_op(op: SqlOperationKind, raw: &str) -> &'static str {
    match op {
        SqlOperationKind::Select => "SELECT",
        SqlOperationKind::Insert => "INSERT",
        SqlOperationKind::Update => "UPDATE",
        SqlOperationKind::Delete => "DELETE",
        SqlOperationKind::CreateTable
        | SqlOperationKind::CreateProcedure
        | SqlOperationKind::CreateFunction
        | SqlOperationKind::CreateView
        | SqlOperationKind::CreateTrigger
        | SqlOperationKind::CreateDatabase => "CREATE",
        SqlOperationKind::AlterTable => "ALTER",
        SqlOperationKind::DropTable => "DROP",
        SqlOperationKind::Exec => "EXEC",
        SqlOperationKind::Merge => "MERGE",
        SqlOperationKind::Unknown => sql_op_verb(raw),
    }
}

fn sql_op_verb(raw: &str) -> &'static str {
    classify_sql_query_name(raw)
        .strip_suffix(" Query")
        .filter(|s| *s != "SQL")
        .unwrap_or("UNKNOWN")
}

fn unquote_literal(raw: &str) -> String {
    let trimmed = raw
        .trim()
        .trim_start_matches(['@', 'r', 'R', 'b', 'B', 'f', 'F', 'u', 'U', '$'])
        .trim_start_matches('#');
    // Handle raw string literals with 3+ quotes (e.g. C# `"""..."""` / `""""...""""`, Python/Java `"""..."""`).
    let leading_dq = trimmed.bytes().take_while(|&b| b == b'"').count();
    if leading_dq >= 3 && trimmed.len() >= leading_dq * 2 {
        let trailing_dq = trimmed.bytes().rev().take_while(|&b| b == b'"').count();
        if trailing_dq >= leading_dq {
            return trimmed[leading_dq..trimmed.len() - leading_dq].to_owned();
        }
    }
    for delim in ["'''", "\"", "'", "`"] {
        if let Some(inner) = trimmed
            .strip_prefix(delim)
            .and_then(|s| s.strip_suffix(delim))
        {
            return inner.to_owned();
        }
    }
    raw.to_owned()
}

fn strip_rust_lifetime_prefix(s: &str) -> Option<&str> {
    let rest = s.strip_prefix('\'')?;
    let bytes = rest.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
        i += 1;
    }
    if i == 0 || !bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
        return None;
    }
    Some(rest[i..].trim_start())
}

fn looks_like_class_ident(s: &str) -> bool {
    let trimmed = s.trim().trim_start_matches('_');
    !trimmed.is_empty()
        && trimmed.bytes().next().is_some_and(|b| b.is_ascii_uppercase())
        && trimmed.bytes().any(|b| b.is_ascii_lowercase())
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn unwrap_python_class_type_annotation(raw: &str) -> Option<&str> {
    let s = raw.split('|').next().unwrap_or(raw).trim();
    let open = s.find('[')?;
    let close = s.rfind(']')?;
    if close <= open + 1 {
        return None;
    }
    let head = s[..open].trim();
    let leaf = head.rsplit('.').next().unwrap_or(head).trim();
    if matches!(leaf, "type" | "Type") {
        let inner = s[open + 1..close].trim();
        (!inner.is_empty()).then_some(inner)
    } else {
        None
    }
}

fn extract_collection_element_type(raw: &str, language: &str) -> Option<String> {
    let trimmed = split_top_level_pipes(raw).into_iter().next().unwrap_or(raw).trim();
    if let Some(arr_base) = trimmed.strip_suffix("[]") {
        let base = arr_base.trim();
        let short = strip_generics(base);
        if is_non_primitive_type(short) {
            return Some(binding_type_name(base, language));
        }
        return None;
    }
    let (open_ch, close_ch) = if trimmed.contains('<') {
        ('<', '>')
    } else if trimmed.contains('[') {
        ('[', ']')
    } else {
        return None;
    };
    let open = trimmed.find(open_ch)?;
    let close = trimmed.rfind(close_ch)?;
    if close <= open + 1 {
        return None;
    }
    let outer_raw = trimmed[..open].trim();
    let outer = outer_raw
        .rsplit(['.', ':'])
        .next()
        .unwrap_or(outer_raw)
        .trim();
    let arg_idx = if ce_semantics::lexicon::is_generic_collection_container(outer) {
        0usize
    } else if ce_semantics::lexicon::is_generic_map_container(outer) {
        1usize
    } else {
        return None;
    };
    let inner = &trimmed[open + 1..close];
    let elem_arg = split_top_level_commas(inner).into_iter().nth(arg_idx)?;
    let elem_primary = split_top_level_pipes(elem_arg)
        .into_iter()
        .next()
        .unwrap_or(elem_arg)
        .trim();
    let short = strip_generics(elem_primary);
    if is_non_primitive_type(short) {
        Some(binding_type_name(elem_primary, language))
    } else {
        None
    }
}

fn find_top_level_assign_eq(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut angle = 0i32;
    let mut paren = 0i32;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'<' => angle += 1,
            b'>' => angle = (angle - 1).max(0),
            b'(' => paren += 1,
            b')' => paren = (paren - 1).max(0),
            b'=' if angle == 0
                && paren == 0
                && bytes.get(i + 1) != Some(&b'>')
                && bytes.get(i + 1) != Some(&b'=') =>
            {
                return Some(i);
            }
            _ => {}
        }
    }
    None
}

fn split_top_level_pipes(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (i, b) in s.bytes().enumerate() {
        match b {
            b'<' | b'(' | b'[' | b'{' => depth += 1,
            b'>' | b')' | b']' | b'}' => depth = (depth - 1).max(0),
            b'|' if depth == 0 => {
                let part = s[start..i].trim();
                if !part.is_empty() {
                    out.push(part);
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    let tail = s[start..].trim();
    if !tail.is_empty() {
        out.push(tail);
    }
    out
}

fn unwrap_transparent_generic_arg(raw: &str) -> &str {
    let mut cur = strip_type_prefixes(raw);
    for _ in 0..3 {
        let Some(open) = cur.find('<') else {
            break;
        };
        let Some(close) = cur.rfind('>') else {
            break;
        };
        if close <= open + 1 {
            break;
        }
        let outer = cur[..open]
            .trim()
            .rsplit(['.', ':'])
            .next()
            .unwrap_or("")
            .trim();
        if !ce_semantics::lexicon::is_transparent_type_wrapper(outer) {
            break;
        }
        let Some(first) = split_top_level_commas(&cur[open + 1..close])
            .into_iter()
            .find(|a| !a.starts_with('\''))
        else {
            break;
        };
        cur = strip_type_prefixes(first);
    }
    cur
}

fn extract_tuple_variant_payload(raw_variant: &str, language: &str) -> Option<String> {
    let open = raw_variant.find('(')?;
    let close = raw_variant.rfind(')')?;
    if close <= open + 1 {
        return None;
    }
    let inner = raw_variant[open + 1..close].trim();
    let parts = split_top_level_commas(inner);
    if parts.len() != 1 {
        return None;
    }
    let payload = unwrap_transparent_generic_arg(parts[0]);
    let short = strip_generics(payload);
    if is_non_primitive_type(short) {
        Some(binding_type_name(payload, language))
    } else {
        None
    }
}

fn extract_dsl_receiver_type(dt: &str, language: &str) -> Option<String> {
    let mut angle = 0i32;
    let bytes = dt.as_bytes();
    for i in 0..bytes.len().saturating_sub(1) {
        match bytes[i] {
            b'<' => angle += 1,
            b'>' => angle = (angle - 1).max(0),
            b'.' if angle == 0 && bytes[i + 1] == b'(' => {
                let tail = &dt[i + 2..];
                if !tail.contains("->") {
                    return None;
                }
                let lhs = dt[..i]
                    .trim()
                    .trim_start_matches("suspend ")
                    .trim()
                    .trim_end_matches('?')
                    .trim();
                let short = strip_generics(lhs);
                if is_non_primitive_type(short) {
                    return Some(binding_type_name(lhs, language));
                }
                return None;
            }
            _ => {}
        }
    }
    None
}

fn extract_callback_param_types(dt: &str, language: &str) -> Vec<(usize, String)> {
    let trimmed = dt.trim().trim_end_matches('?').trim();
    let mut out = Vec::new();
    // C#/Java delegate generic types: `Action<T1, T2>`, `Func<T1, ..., TResult>`, `Predicate<T>`, `Consumer<T>`.
    if let Some(open) = trimmed.find('<')
        && let Some(close) = trimmed.rfind('>')
        && close > open + 1
    {
        let outer_raw = trimmed[..open].trim();
        let outer = outer_raw
            .rsplit(['.', ':'])
            .next()
            .unwrap_or(outer_raw)
            .trim();
        let args = split_top_level_commas(&trimmed[open + 1..close]);
        let param_slice = if matches!(outer, "Action" | "Predicate" | "Consumer" | "BiConsumer") {
            Some(args.as_slice())
        } else if outer == "Func" && args.len() >= 2 {
            Some(&args[..args.len() - 1])
        } else {
            None
        };
        if let Some(ps) = param_slice {
            for (p_pos, raw_arg) in ps.iter().enumerate() {
                let short = strip_generics(raw_arg);
                if is_non_primitive_type(short) {
                    out.push((p_pos, binding_type_name(raw_arg, language)));
                }
            }
            return out;
        }
    }
    // Function type syntax: `(a: Foo, b: Bar) => void` or `(Foo, Bar) -> Unit`.
    if let Some(after_open) = trimmed.strip_prefix('(') {
        let mut depth = 1i32;
        let mut close_idx = None;
        for (i, b) in after_open.bytes().enumerate() {
            match b {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        close_idx = Some(i);
                        break;
                    }
                }
                _ => {}
            }
        }
        if let Some(ci) = close_idx {
            let tail = after_open[ci + 1..].trim_start();
            if tail.starts_with("=>") || tail.starts_with("->") {
                for (p_pos, part) in split_top_level_commas(&after_open[..ci]).into_iter().enumerate() {
                    let ty_raw = part.split_once(':').map_or(part, |(_, t)| t).trim();
                    let short = strip_generics(ty_raw);
                    if is_non_primitive_type(short) {
                        out.push((p_pos, binding_type_name(ty_raw, language)));
                    }
                }
            }
        }
    }
    out
}

fn is_simple_var_path(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 80
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'$'))
}

fn extract_switch_subject(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    while let Some(inner) = s.strip_prefix('(').and_then(|x| x.strip_suffix(')')) {
        s = inner.trim();
    }
    if let Some(rest) = s.strip_prefix("val ").or_else(|| s.strip_prefix("var ")) {
        let var = rest.split(['=', ':']).next()?.trim();
        return is_simple_var_path(var).then(|| var.to_owned());
    }
    let clean = s.trim_start_matches(['&', '*']).trim();
    let clean = clean.strip_prefix("mut ").unwrap_or(clean).trim();
    is_simple_var_path(clean).then(|| clean.to_owned())
}

fn extract_rust_pattern_narrowings(
    pat: &str,
    subject: Option<&str>,
    file_enum_variants: &FxHashMap<String, String>,
) -> Vec<(String, String)> {
    let trimmed = pat.trim();
    if trimmed.contains('|') {
        return Vec::new();
    }
    // Struct-variant pattern: `Enum::Variant { field, other: alias, .. }`
    if let Some(open_b) = trimmed.find('{')
        && trimmed[..open_b].find('(').is_none()
        && let Some(close_b) = trimmed.rfind('}')
        && close_b > open_b + 1
    {
        let head = trimmed[..open_b].trim();
        let inner = trimmed[open_b + 1..close_b].trim();
        let (enum_opt, variant) = match head.rsplit_once("::") {
            Some((e, v)) => (Some(e.rsplit("::").next().unwrap_or(e).trim()), v.trim()),
            None => (None, head),
        };
        if variant.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for part in split_top_level_commas(inner) {
            let p = part.trim();
            if p.is_empty() || p == ".." {
                continue;
            }
            let (field, binding_raw) = match p.split_once(':') {
                Some((f, b)) => (f.trim(), b.trim()),
                None => {
                    let cleaned = p
                        .strip_prefix("ref mut ")
                        .or_else(|| p.strip_prefix("mut "))
                        .or_else(|| p.strip_prefix("ref "))
                        .unwrap_or(p)
                        .trim();
                    (cleaned, cleaned)
                }
            };
            let binding = binding_raw
                .strip_prefix("ref mut ")
                .or_else(|| binding_raw.strip_prefix("mut "))
                .or_else(|| binding_raw.strip_prefix("ref "))
                .unwrap_or(binding_raw)
                .trim();
            if field.is_empty()
                || binding.is_empty()
                || binding == "_"
                || !field.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || !binding.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                continue;
            }
            let resolved_ty = enum_opt
                .and_then(|en| {
                    file_enum_variants
                        .get(&format!("{en}::{variant}::{field}"))
                        .filter(|s| !s.is_empty())
                        .cloned()
                })
                .or_else(|| {
                    file_enum_variants
                        .get(&format!("{variant}::{field}"))
                        .filter(|s| !s.is_empty())
                        .cloned()
                })
                .or_else(|| {
                    enum_opt
                        .filter(|en| {
                            is_non_primitive_type(en)
                                && !ce_semantics::lexicon::is_transparent_type_wrapper(en)
                        })
                        .map(|en| format!("$vfield:{en}:{variant}:{field}"))
                });
            if let Some(ty) = resolved_ty {
                out.push((binding.to_owned(), ty));
            }
        }
        return out;
    }

    let Some(open) = trimmed.find('(') else {
        return Vec::new();
    };
    let Some(close) = trimmed.rfind(')') else {
        return Vec::new();
    };
    if close <= open + 1 {
        return Vec::new();
    }
    let head = trimmed[..open].trim();
    let inner = trimmed[open + 1..close].trim();
    if inner.contains(',') || inner.contains('(') || inner.contains('{') {
        return Vec::new();
    }
    let binding = inner
        .strip_prefix("ref mut ")
        .or_else(|| inner.strip_prefix("mut "))
        .or_else(|| inner.strip_prefix("ref "))
        .unwrap_or(inner)
        .trim();
    if binding.is_empty()
        || binding == "_"
        || !binding.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Vec::new();
    }
    let (enum_opt, variant) = match head.rsplit_once("::") {
        Some((e, v)) => (Some(e.rsplit("::").next().unwrap_or(e).trim()), v.trim()),
        None => (None, head),
    };
    if variant.is_empty() {
        return Vec::new();
    }
    if matches!(variant, "Some" | "Ok") {
        if let Some(subj) = subject
            && subj != binding
            && is_simple_var_path(subj)
        {
            return vec![(binding.to_owned(), subj.to_owned())];
        }
        return Vec::new();
    }
    if let Some(en) = enum_opt {
        let qkey = format!("{en}::{variant}");
        if let Some(ty) = file_enum_variants.get(&qkey)
            && !ty.is_empty()
        {
            return vec![(binding.to_owned(), ty.clone())];
        }
    }
    if let Some(ty) = file_enum_variants.get(variant)
        && !ty.is_empty()
    {
        return vec![(binding.to_owned(), ty.clone())];
    }
    if let Some(en) = enum_opt
        && is_non_primitive_type(en)
        && !ce_semantics::lexicon::is_transparent_type_wrapper(en)
    {
        return vec![(binding.to_owned(), format!("$enumvar:{en}:{variant}"))];
    }
    Vec::new()
}

fn extract_branch_narrowings(
    cond_txt: &str,
    subject: Option<&str>,
    language: &str,
    file_enum_variants: &FxHashMap<String, String>,
) -> Vec<(String, String)> {
    let trimmed = cond_txt.trim();
    if let Some(rest) = trimmed.strip_prefix("is ")
        && let Some(subj) = subject
    {
        let ty_raw = rest.trim();
        let short = strip_generics(ty_raw);
        if is_non_primitive_type(short) {
            return vec![(subj.to_owned(), binding_type_name(ty_raw, language))];
        }
    }
    if language == "rust" {
        return extract_rust_pattern_narrowings(trimmed, subject, file_enum_variants);
    }
    Vec::new()
}

fn extract_if_narrowings(
    cond_txt: &str,
    language: &str,
    file_enum_variants: &FxHashMap<String, String>,
) -> Vec<(String, String)> {
    let mut s = cond_txt.trim();
    while let Some(inner) = s.strip_prefix('(').and_then(|x| x.strip_suffix(')')) {
        s = inner.trim();
    }
    if s.is_empty()
        || s.starts_with('!')
        || s.starts_with("not ")
        || s.contains("||")
        || s.contains(" or ")
    {
        return Vec::new();
    }
    if language == "rust"
        && let Some(rest) = s.strip_prefix("let ")
        && let Some((pat, rhs)) = rest.split_once('=')
    {
        let subj = extract_switch_subject(rhs);
        return extract_rust_pattern_narrowings(pat.trim(), subj.as_deref(), file_enum_variants);
    }
    let mut out = Vec::new();
    for clause in s.split("&&") {
        let c = clause.trim();
        if c.starts_with('!') {
            continue;
        }
        if let Some((lhs, rhs)) = c
            .split_once(" instanceof ")
            .or_else(|| c.split_once(" is "))
        {
            let var = lhs.trim();
            let rhs_parts: Vec<&str> = rhs.split_whitespace().collect();
            let ty_raw = rhs_parts.first().copied().unwrap_or("");
            let short = strip_generics(ty_raw);
            // `x is not null` / `x is not None` / `x is not Foo` is a negated test: `not` is the
            // operator, never the type of `x`, and the branch keeps the type `x` already has.
            if ty_raw != "not" && is_simple_var_path(var) && is_non_primitive_type(short) {
                let bound = binding_type_name(ty_raw, language);
                out.push((var.to_owned(), bound.clone()));
                // Java/C# pattern variable: `if (x instanceof Foo f)` / `if (x is Foo f)`.
                if let Some(&pat_var) = rhs_parts.get(1)
                    && pat_var.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                {
                    out.push((pat_var.to_owned(), bound));
                }
            }
        } else if let Some(inner) = c
            .strip_prefix("isinstance(")
            .and_then(|r| r.strip_suffix(')'))
        {
            let parts = split_top_level_commas(inner);
            if parts.len() == 2 {
                let var = parts[0].trim();
                let ty_raw = parts[1].trim();
                let short = strip_generics(ty_raw);
                if is_simple_var_path(var)
                    && is_non_primitive_type(short)
                    && !ty_raw.starts_with('(')
                {
                    out.push((var.to_owned(), binding_type_name(ty_raw, language)));
                }
            }
        }
    }
    out
}

fn strip_type_prefixes(mut s: &str) -> &str {
    loop {
        let prev = s;
        s = s.trim();
        if let Some(rest) = s.strip_prefix("...") {
            s = rest;
        } else if let Some(rest) = s.strip_prefix("[]") {
            s = rest;
        } else if let Some(rest) = s.strip_prefix("<-chan ") {
            s = rest;
        } else if let Some(rest) = s.strip_prefix("chan<- ") {
            s = rest;
        } else if let Some(rest) = s.strip_prefix("chan ") {
            s = rest;
        } else if let Some(rest) = s.strip_prefix("mut ") {
            s = rest;
        } else if let Some(rest) = strip_rust_lifetime_prefix(s) {
            s = rest;
        } else {
            s = s.trim_start_matches(['*', '&']);
        }
        if s == prev {
            break;
        }
    }
    s.trim()
}

fn strip_generics(raw: &str) -> &str {
    let stripped = strip_type_prefixes(raw);
    let before = stripped.split(['<', '(']).next().unwrap_or(stripped).trim();
    let before_bracket = match before.find('[') {
        Some(idx) if idx > 0 => before[..idx].trim(),
        _ => before,
    };
    let trimmed = before_bracket.trim_end_matches(['?', '[', ']', '&', '*']).trim();
    let leaf = trimmed.rsplit(['.', ':']).next().unwrap_or(trimmed).trim();
    strip_type_prefixes(leaf)
}

fn split_top_level_commas(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (i, b) in s.bytes().enumerate() {
        match b {
            b'<' | b'(' | b'[' => depth += 1,
            b'>' | b')' | b']' => depth = (depth - 1).max(0),
            b',' if depth == 0 => {
                out.push(s[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    let tail = s[start..].trim();
    if !tail.is_empty() {
        out.push(tail);
    }
    out
}

fn parse_single_generic_bound(clause: &str) -> Option<(String, String)> {
    let c = clause.trim();
    if c.is_empty() || c.as_bytes().first() == Some(&b'\'') {
        return None;
    }
    let (lhs_raw, rhs_raw) = if let Some((l, r)) = c.split_once(" extends ") {
        (l.trim(), r.trim())
    } else {
        let colon_idx = c.find(':')?;
        let bytes = c.as_bytes();
        if bytes.get(colon_idx + 1) == Some(&b':') {
            return None;
        }
        (c[..colon_idx].trim(), c[colon_idx + 1..].trim())
    };
    let tp = lhs_raw
        .rsplit(char::is_whitespace)
        .next()
        .unwrap_or("")
        .trim();
    if tp.is_empty()
        || tp.len() > 24
        || !tp.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || !tp.bytes().next().is_some_and(|b| b.is_ascii_uppercase())
    {
        return None;
    }
    for part in rhs_raw.split(['+', '&']) {
        let p = part.trim();
        if p.is_empty() || matches!(p.as_bytes().first(), Some(b'?' | b'\'')) {
            continue;
        }
        let clean = strip_generics(p);
        if clean.is_empty()
            || ce_semantics::lexicon::is_non_callable_generic_bound_marker(clean)
            || !is_non_primitive_type(clean)
        {
            continue;
        }
        return Some((tp.to_owned(), clean.to_owned()));
    }
    None
}

fn extract_generic_bounds_from_header(header: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let bytes = header.as_bytes();
    // 1. Scan angle-bracket generic parameter list `<...>` before `(` or `where`.
    let scan_end = header.find("where").unwrap_or(header.len());
    let mut i = 0usize;
    while i < scan_end {
        if bytes[i] == b'(' {
            break;
        }
        if bytes[i] == b'<' {
            let mut depth = 1i32;
            let mut j = i + 1;
            while j < scan_end && depth > 0 {
                match bytes[j] {
                    b'<' => depth += 1,
                    b'>' => depth -= 1,
                    _ => {}
                }
                j += 1;
            }
            if depth == 0 && j > i + 1 {
                let inner = &header[i + 1..j - 1];
                for part in split_top_level_commas(inner) {
                    if let Some(pair) = parse_single_generic_bound(part) {
                        out.push(pair);
                    }
                }
            }
            i = j;
            continue;
        }
        i += 1;
    }
    // 2. Scan `where` clause (`where R: Read<'de>, W: io::Write` / `where T : IFoo`).
    let mut search_from = 0usize;
    while let Some(rel) = header[search_from..].find("where") {
        let w_pos = search_from + rel;
        let prev_ok = w_pos == 0
            || !bytes[w_pos - 1].is_ascii_alphanumeric() && bytes[w_pos - 1] != b'_';
        let after_pos = w_pos + 5;
        let next_ok = bytes
            .get(after_pos)
            .is_some_and(|b| b.is_ascii_whitespace());
        if prev_ok && next_ok {
            let tail = &header[after_pos..];
            // Stop at next `where` (C# multiple `where T : ... where U : ...`)
            let clause_end = tail
                .find(" where ")
                .or_else(|| tail.find("\nwhere "))
                .unwrap_or(tail.len());
            for part in split_top_level_commas(&tail[..clause_end]) {
                if let Some(pair) = parse_single_generic_bound(part) {
                    out.push(pair);
                }
            }
        }
        search_from = after_pos;
    }
    out
}

fn extract_declared_type_params_from_header(header: &str) -> Vec<String> {
    let mut scan_end = header.len();
    for kw in [" extends ", " implements ", " where ", "\nwhere "] {
        if let Some(pos) = header.find(kw) {
            scan_end = scan_end.min(pos);
        }
    }
    let bytes = header.as_bytes();
    let mut i = 0usize;
    while i < scan_end {
        if matches!(bytes[i], b'(' | b':' | b'=') {
            return Vec::new();
        }
        if bytes[i] == b'<' {
            let mut depth = 1i32;
            let mut j = i + 1;
            while j < header.len() && depth > 0 {
                match bytes[j] {
                    b'<' => depth += 1,
                    b'>' => depth -= 1,
                    _ => {}
                }
                j += 1;
            }
            if depth != 0 || j <= i + 1 {
                return Vec::new();
            }
            let inner = &header[i + 1..j - 1];
            let mut out = Vec::new();
            for part in split_top_level_commas(inner) {
                let mut p = part.trim();
                if p.is_empty() || p.starts_with('\'') {
                    continue;
                }
                for kw in ["reified ", "out ", "in ", "const "] {
                    if let Some(rest) = p.strip_prefix(kw) {
                        p = rest.trim();
                    }
                }
                let ident = p
                    .split([':', '=', ' ', '\t', '\r', '\n'])
                    .next()
                    .unwrap_or("")
                    .trim();
                if !ident.is_empty()
                    && ident.len() <= 32
                    && ident.bytes().next().is_some_and(|b| b.is_ascii_uppercase())
                    && ident
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    && !out.iter().any(|existing| existing == ident)
                {
                    out.push(ident.to_owned());
                }
            }
            return out;
        }
        i += 1;
    }
    Vec::new()
}

fn binding_type_name(raw: &str, language: &str) -> String {
    let stripped = strip_type_prefixes(raw);
    let before = stripped.split(['<', '(']).next().unwrap_or(stripped).trim();
    let before_bracket = match before.find('[') {
        Some(idx) if idx > 0 => before[..idx].trim(),
        _ => before,
    };
    let cleaned = before_bracket
        .trim_end_matches(['?', '!', '[', ']', '&', '*'])
        .trim();
    if language == "go" {
        if let Some((pkg, ty)) = cleaned.split_once('.')
            && !pkg.is_empty()
            && !ty.is_empty()
            && !ty.contains('.')
            && pkg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && ty.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return format!("{pkg}.{ty}");
        }
    } else if let Some((prefix, inner)) = cleaned.rsplit_once('.') {
        let outer = prefix.rsplit('.').next().unwrap_or(prefix).trim();
        if !outer.is_empty()
            && !inner.is_empty()
            && outer.bytes().next().is_some_and(|b| b.is_ascii_uppercase())
            && inner.bytes().next().is_some_and(|b| b.is_ascii_uppercase())
            && outer.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && inner.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return format!("{outer}.{inner}");
        }
    }
    strip_generics(raw).to_owned()
}

fn collect_bracket_type_args(raw: &str, out: &mut Vec<String>) {
    collect_bracket_type_args_depth(raw, out, 0);
}

fn collect_bracket_type_args_depth(raw: &str, out: &mut Vec<String>, rec_depth: usize) {
    if rec_depth > 32 {
        return;
    }
    let Some(start) = raw.find('<') else {
        return;
    };
    let Some(end) = raw.rfind('>') else {
        return;
    };
    if end <= start + 1 {
        return;
    }
    let inner = &raw[start + 1..end];
    let mut depth = 0i32;
    let mut seg_start = 0usize;
    for (i, ch) in inner.char_indices() {
        match ch {
            '<' | '[' | '(' => depth += 1,
            '>' | ']' | ')' => depth = (depth - 1).max(0),
            ',' if depth == 0 => {
                let seg = inner[seg_start..i].trim();
                if !seg.is_empty() {
                    out.push(seg.to_owned());
                    collect_bracket_type_args_depth(seg, out, rec_depth + 1);
                }
                seg_start = i + 1;
            }
            _ => {}
        }
    }
    let tail = inner[seg_start..].trim();
    if !tail.is_empty() {
        out.push(tail.to_owned());
        collect_bracket_type_args_depth(tail, out, rec_depth + 1);
    }
}

#[inline]
fn is_parallel_batch_call(recv: &str, meth: &str) -> bool {
    ce_semantics::lexicon::is_parallel_batch_call(recv, meth)
}

fn unwrap_df_expr(arena: &UastArena, mut nid: NodeId) -> NodeId {
    for _ in 0..4 {
        let Some(node) = arena.get(nid) else {
            break;
        };
        match &node.payload {
            NodePayload::ParenthesizedExpression {
                expression: Some(inner),
            }
            | NodePayload::TypeCastExpression {
                expression: Some(inner),
                ..
            } => nid = *inner,
            _ => break,
        }
    }
    nid
}

fn extract_call_recv_meth(arena: &UastArena, nid: NodeId, source: &str) -> (String, String) {
    let Some(node) = arena.get(nid) else {
        return (String::new(), String::new());
    };
    let NodePayload::CallExpression {
        callee,
        receiver,
        method,
        ..
    } = &node.payload
    else {
        return (String::new(), String::new());
    };
    let mut recv = arena.slice_trimmed(*receiver, source).to_owned();
    let mut meth = arena.slice_trimmed(*method, source).to_owned();
    if meth.is_empty()
        && let Some(cid) = callee
        && let Some(cn) = arena.get(*cid)
    {
        let full = cn.span.slice().as_trimmed(source);
        if let Some((r, m)) = full.rsplit_once(['.', ':']) {
            recv = r.trim_end_matches(':').trim().to_owned();
            meth = m.trim().to_owned();
        } else {
            meth = full.to_owned();
        }
    }
    (recv, meth)
}

fn bind_loop_iter_vars(
    arena: &UastArena,
    condition: Option<NodeId>,
    children: NodeRange,
    source: &str,
    env: &mut FxHashMap<String, String>,
) {
    let mut idents: Vec<String> = Vec::new();
    let mut origin: Option<String> = None;
    let mut scan_node = |id: NodeId| {
        let Some(n) = arena.get(id) else {
            return;
        };
        match &n.payload {
            NodePayload::VariableDeclaration {
                name,
                initializer: None,
                ..
            } => {
                let s = arena.slice_trimmed(*name, source);
                if !s.is_empty() {
                    idents.push(s.to_owned());
                }
            }
            NodePayload::IdentifierExpression { name, .. } => {
                let s = arena.slice_trimmed(*name, source);
                if origin.is_none()
                    && let Some(o) = env.get(s)
                {
                    origin = Some(o.clone());
                } else if !s.is_empty() && !matches!(s, "var" | "let" | "const" | "val") {
                    idents.push(s.to_owned());
                }
            }
            _ => {
                if origin.is_none() {
                    origin = df_resolve_expr(arena, id, source, env);
                }
            }
        }
    };
    if let Some(c) = condition {
        scan_node(c);
    }
    for &ch in arena.children_of(children) {
        scan_node(ch);
    }
    if let Some(orig) = origin {
        for v in idents {
            env.entry(v).or_insert_with(|| orig.clone());
        }
    }
}

#[allow(clippy::type_complexity)]
fn analyze_fn_dataflow(
    arena: &UastArena,
    body: NodeId,
    source: &str,
    param_names: &[String],
) -> (
    Option<String>,
    Option<String>,
    Option<String>,
    FxHashMap<NodeId, String>,
    FxHashSet<NodeId>,
    FxHashSet<NodeId>,
) {
    let mut env: FxHashMap<String, String> = FxHashMap::default();
    for (idx, pname) in param_names.iter().enumerate() {
        env.insert(pname.clone(), format!("p{idx}"));
    }
    let mut var_to_call: FxHashMap<String, NodeId> = FxHashMap::default();
    let mut awaited_nodes: FxHashSet<NodeId> = FxHashSet::default();
    let mut parallel_call_ids: FxHashSet<NodeId> = FxHashSet::default();
    let mut parallel_awaited_ids: FxHashSet<NodeId> = FxHashSet::default();
    let mut call_arg_flows: FxHashMap<NodeId, String> = FxHashMap::default();
    let mut returns: Vec<String> = Vec::new();
    let mut writes: Vec<String> = Vec::new();
    let mut calls: Vec<String> = Vec::new();

    arena.walk_preorder_pruning(body, |nid| {
        let Some(node) = arena.get(nid) else {
            return false;
        };
        if nid != body
            && matches!(
                node.payload,
                NodePayload::FunctionDeclaration { .. }
                    | NodePayload::LambdaExpression { .. }
                    | NodePayload::TypeDeclaration { .. }
            )
        {
            return false;
        }
        match &node.payload {
            NodePayload::UnaryExpression {
                operator,
                operand: Some(op),
            } if arena.slice_trimmed(*operator, source) == "await" => {
                awaited_nodes.insert(unwrap_df_expr(arena, *op));
            }
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Loop,
                condition,
                children,
                ..
            } => {
                bind_loop_iter_vars(arena, *condition, *children, source, &mut env);
            }
            NodePayload::VariableDeclaration {
                name,
                initializer: Some(init),
                ..
            } => {
                let v = arena.slice_trimmed(*name, source);
                if !v.is_empty() {
                    let unwrapped = unwrap_df_expr(arena, *init);
                    if let Some(in_node) = arena.get(unwrapped)
                        && matches!(in_node.payload, NodePayload::CallExpression { .. })
                    {
                        var_to_call.insert(v.to_owned(), unwrapped);
                    }
                    if let Some(origin) = df_resolve_expr(arena, *init, source, &env) {
                        env.insert(v.to_owned(), origin);
                    }
                }
            }
            NodePayload::AssignmentExpression {
                left: Some(lhs),
                right: Some(rhs),
                ..
            } => {
                let origin = df_resolve_expr(arena, *rhs, source, &env);
                if let Some(ln) = arena.get(*lhs) {
                    match &ln.payload {
                        NodePayload::MemberAccessExpression { member, .. } => {
                            let f = arena.slice_trimmed(*member, source);
                            if !f.is_empty()
                                && let Some(ref orig) = origin
                            {
                                let entry = format!("{f}<-{orig}");
                                if !writes.contains(&entry) {
                                    writes.push(entry);
                                }
                            }
                        }
                        NodePayload::IdentifierExpression { name, .. } => {
                            let v = arena.slice_trimmed(*name, source);
                            if !v.is_empty() {
                                let unwrapped = unwrap_df_expr(arena, *rhs);
                                if let Some(in_node) = arena.get(unwrapped)
                                    && matches!(in_node.payload, NodePayload::CallExpression { .. })
                                {
                                    var_to_call.insert(v.to_owned(), unwrapped);
                                }
                                if let Some(orig) = origin {
                                    env.insert(v.to_owned(), orig);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            NodePayload::ReturnStatement {
                expression: Some(expr),
            } => {
                if let Some(orig) = df_resolve_expr(arena, *expr, source, &env)
                    && !returns.contains(&orig)
                {
                    returns.push(orig);
                }
            }
            NodePayload::CallExpression { arguments, .. } => {
                let (recv, m) = extract_call_recv_meth(arena, nid, source);
                if is_parallel_batch_call(&recv, &m) {
                    let batch_awaited = awaited_nodes.contains(&nid);
                    for &aid in arena.children_of(*arguments) {
                        let expr = match arena.get(aid).map(|n| &n.payload) {
                            Some(NodePayload::Argument {
                                expression: Some(e),
                                ..
                            }) => *e,
                            _ => aid,
                        };
                        let u = unwrap_df_expr(arena, expr);
                        if let Some(en) = arena.get(u) {
                            match &en.payload {
                                NodePayload::CallExpression { .. } => {
                                    parallel_call_ids.insert(u);
                                    if batch_awaited {
                                        parallel_awaited_ids.insert(u);
                                    }
                                }
                                NodePayload::IdentifierExpression { name, .. } => {
                                    let var_s = arena.slice_trimmed(*name, source);
                                    if let Some(&call_id) = var_to_call.get(var_s) {
                                        parallel_call_ids.insert(call_id);
                                        if batch_awaited {
                                            parallel_awaited_ids.insert(call_id);
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                if !m.is_empty() && !env.is_empty() {
                    let mut arg_flows = Vec::new();
                    for (idx, &aid) in arena.children_of(*arguments).iter().enumerate() {
                        let expr = match arena.get(aid).map(|n| &n.payload) {
                            Some(NodePayload::Argument {
                                expression: Some(e),
                                ..
                            }) => *e,
                            _ => aid,
                        };
                        if let Some(orig) = df_resolve_expr(arena, expr, source, &env) {
                            arg_flows.push(format!("{idx}<-{orig}"));
                        }
                    }
                    if !arg_flows.is_empty() {
                        let joined = arg_flows.join(",");
                        call_arg_flows.insert(nid, joined.clone());
                        calls.push(format!("{m}:{joined}"));
                    }
                }
            }
            _ => {}
        }
        true
    });

    let df_return = (!returns.is_empty()).then(|| returns.join(","));
    let df_writes = (!writes.is_empty()).then(|| writes.join(","));
    let mut sum_parts = Vec::new();
    if let Some(ref r) = df_return {
        sum_parts.push(format!("ret:{r}"));
    }
    if let Some(ref w) = df_writes {
        sum_parts.push(format!("writes:{w}"));
    }
    for c in calls {
        sum_parts.push(format!("calls:{c}"));
    }
    let df_summary = (!sum_parts.is_empty()).then(|| sum_parts.join("; "));
    (
        df_return,
        df_writes,
        df_summary,
        call_arg_flows,
        parallel_call_ids,
        parallel_awaited_ids,
    )
}

fn df_resolve_expr(
    arena: &UastArena,
    nid: NodeId,
    source: &str,
    env: &FxHashMap<String, String>,
) -> Option<String> {
    df_resolve_expr_rec(arena, nid, source, env, 0)
}

fn df_resolve_expr_rec(
    arena: &UastArena,
    nid: NodeId,
    source: &str,
    env: &FxHashMap<String, String>,
    depth: u8,
) -> Option<String> {
    if env.is_empty() || depth > 24 {
        return None;
    }
    let node = arena.get(nid)?;
    match &node.payload {
        NodePayload::IdentifierExpression { name, .. } => {
            let ident = arena.slice_trimmed(*name, source);
            env.get(ident).cloned()
        }
        NodePayload::ParenthesizedExpression {
            expression: Some(inner),
        }
        | NodePayload::TypeCastExpression {
            expression: Some(inner),
            ..
        }
        | NodePayload::UnaryExpression {
            operand: Some(inner),
            ..
        } => df_resolve_expr_rec(arena, *inner, source, env, depth + 1),
        NodePayload::MemberAccessExpression {
            object: Some(obj), ..
        }
        | NodePayload::IndexExpression {
            object: Some(obj), ..
        } => df_resolve_expr_rec(arena, *obj, source, env, depth + 1),
        NodePayload::BinaryExpression { left, right, .. } => left
            .and_then(|l| df_resolve_expr_rec(arena, l, source, env, depth + 1))
            .or_else(|| right.and_then(|r| df_resolve_expr_rec(arena, r, source, env, depth + 1))),
        NodePayload::ConditionalExpression {
            consequence,
            alternative,
            ..
        } => consequence
            .and_then(|c| df_resolve_expr_rec(arena, c, source, env, depth + 1))
            .or_else(|| {
                alternative.and_then(|a| df_resolve_expr_rec(arena, a, source, env, depth + 1))
            }),
        NodePayload::CallExpression { arguments, .. } => {
            for &aid in arena.children_of(*arguments) {
                let expr = match arena.get(aid).map(|n| &n.payload) {
                    Some(NodePayload::Argument {
                        expression: Some(e),
                        ..
                    }) => *e,
                    _ => aid,
                };
                if let Some(orig) = df_resolve_expr_rec(arena, expr, source, env, depth + 1) {
                    return Some(orig);
                }
            }
            None
        }
        _ => {
            let txt = node.span.slice().as_trimmed(source);
            env.get(txt).cloned()
        }
    }
}

fn truncate(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        s.to_owned()
    } else {
        s[..s.floor_char_boundary(max_bytes)].to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ce_ontology::NodeData;
    use ce_parser_sdk::ParserId;
    use ce_uast::{SourceSlice, TextSpan};

    struct TestSemantics;
    impl LanguageSemantics for TestSemantics {
        fn parser_id(&self) -> ParserId {
            ParserId("test")
        }
    }

    fn slice_of(src: &str, needle: &str) -> SourceSlice {
        let start = src.find(needle).expect("needle present");
        SourceSlice::new(start, start + needle.len())
    }

    #[test]
    fn extracts_named_lambdas_field_initializers_and_decorator_methods() {
        let src = "class S { load = () => run(); @Attr({ validator() {} }) f = 1; } exports.default = () => {};";
        let mut arena = UastArena::with_capacity(32);
        let span = TextSpan::default();

        // 1. Named lambda inside class field initializer: `load = () => run()`
        let call_run = arena.alloc(
            span,
            NodePayload::CallExpression {
                kind: CallSyntaxKind::Function,
                semantics: ce_uast::CallValueSemantics::None,
                callee: None,
                receiver: SourceSlice::EMPTY,
                method: slice_of(src, "run"),
                arguments: NodeRange::EMPTY,
            },
        );
        let load_lambda = arena.alloc(
            span,
            NodePayload::LambdaExpression {
                name: slice_of(src, "load"),
                is_async: false,
                parameters: NodeRange::EMPTY,
                body: Some(call_run),
            },
        );
        let field_load = arena.alloc(
            span,
            NodePayload::MemberDeclaration {
                kind: MemberSyntaxKind::Field,
                name: slice_of(src, "load"),
                modifiers: SyntaxModifiers::NONE,
                type_ref: None,
                initializer: Some(load_lambda),
                annotations: NodeRange::EMPTY,
            },
        );

        // 2. Method inside decorator argument on a field: `@Attr({ validator() {} }) f = 1;`
        let validator_fn = arena.alloc(
            span,
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Method,
                name: slice_of(src, "validator"),
                receiver_type: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::NONE,
                annotations: NodeRange::EMPTY,
                parameters: NodeRange::EMPTY,
                return_type: None,
                body: None,
            },
        );
        let dec_obj_elems = arena.push_children(&[validator_fn]);
        let dec_obj = arena.alloc(
            span,
            NodePayload::CollectionExpression {
                kind: ce_uast::CollectionSyntaxKind::Object,
                elements: dec_obj_elems,
            },
        );
        let dec_arg = arena.alloc(
            span,
            NodePayload::Argument {
                name: SourceSlice::EMPTY,
                expression: Some(dec_obj),
            },
        );
        let dec_args = arena.push_children(&[dec_arg]);
        let dec = arena.alloc(
            span,
            NodePayload::Annotation {
                name: slice_of(src, "Attr"),
                arguments: dec_args,
            },
        );
        let field_anns = arena.push_children(&[dec]);
        let field_f = arena.alloc(
            span,
            NodePayload::MemberDeclaration {
                kind: MemberSyntaxKind::Field,
                name: slice_of(src, "f"),
                modifiers: SyntaxModifiers::NONE,
                type_ref: None,
                initializer: None,
                annotations: field_anns,
            },
        );
        let members = arena.push_children(&[field_load, field_f]);
        let cls = arena.alloc(
            span,
            NodePayload::TypeDeclaration {
                kind: TypeSyntaxKind::Class,
                name: slice_of(src, "S"),
                modifiers: SyntaxModifiers::NONE,
                annotations: NodeRange::EMPTY,
                base_types: NodeRange::EMPTY,
                members,
            },
        );

        // 3. Top-level named lambda: `exports.default = () => {}`
        let export_lambda = arena.alloc(
            span,
            NodePayload::LambdaExpression {
                name: slice_of(src, "exports.default"),
                is_async: true,
                parameters: NodeRange::EMPTY,
                body: None,
            },
        );
        let doc_kids = arena.push_children(&[cls, export_lambda]);
        let root = arena.alloc(span, NodePayload::Document { children: doc_kids });
        arena.root = Some(root);

        let sem = TestSemantics;
        let payload = extract_layer3_from_uast(
            &arena,
            root,
            &Layer3ExtractInput {
                rel_path: "sample.src",
                source: src,
                language: "generic",
                project_name: None,
                is_test: false,
                runtime_family: 1,
                policy: ExtractionPolicy::CODE_DEFAULT,
            },
            &sem,
        );

        let fn_names: Vec<&str> = payload
            .nodes
            .iter()
            .filter_map(|n| matches!(n.data, NodeData::Function(_)).then_some(n.name.as_str()))
            .collect();
        assert!(fn_names.contains(&"load"), "missing field lambda: {fn_names:?}");
        assert!(fn_names.contains(&"validator"), "missing decorator method: {fn_names:?}");
        assert!(
            fn_names.contains(&"exports.default"),
            "missing assignment lambda: {fn_names:?}"
        );
        assert!(
            payload
                .unresolved_refs
                .iter()
                .any(|r| r.target_name == "run" && r.kind == RelationshipKind::Calls),
            "missing call inside field initializer lambda"
        );
    }

    #[test]
    fn top_level_calls_attach_to_module_init_and_object_keys_do_not_leak_globals() {
        let src = "const cfg = { url: \"/api/orders\", id: \"42\" }; db.query(\"SELECT * FROM users\")";
        let mut arena = UastArena::with_capacity(32);
        let span = TextSpan::default();

        // Build `const cfg = { url: "/api/orders", id: "42" }`
        let url_lit = arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: slice_of(src, "\"/api/orders\""),
            },
        );
        let id_lit = arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: slice_of(src, "\"42\""),
            },
        );
        let kv_url = arena.alloc(
            span,
            NodePayload::KeyValueExpression {
                key: slice_of(src, "url"),
                value: Some(url_lit),
            },
        );
        let kv_id = arena.alloc(
            span,
            NodePayload::KeyValueExpression {
                key: slice_of(src, "id"),
                value: Some(id_lit),
            },
        );
        let obj_elems = arena.push_children(&[kv_url, kv_id]);
        let obj = arena.alloc(
            span,
            NodePayload::CollectionExpression {
                kind: ce_uast::CollectionSyntaxKind::Object,
                elements: obj_elems,
            },
        );
        let cfg_var = arena.alloc(
            span,
            NodePayload::VariableDeclaration {
                name: slice_of(src, "cfg"),
                modifiers: SyntaxModifiers(SyntaxModifiers::EXPORT.0 | SyntaxModifiers::CONST.0),
                type_ref: None,
                initializer: Some(obj),
                is_global: true,
            },
        );

        // Build top-level call `db.query("SELECT * FROM users")`
        let sql_lit = arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: slice_of(src, "\"SELECT * FROM users\""),
            },
        );
        let arg = arena.alloc(
            span,
            NodePayload::Argument {
                name: SourceSlice::EMPTY,
                expression: Some(sql_lit),
            },
        );
        let args = arena.push_children(&[arg]);
        let call = arena.alloc(
            span,
            NodePayload::CallExpression {
                kind: CallSyntaxKind::Method,
                semantics: CallValueSemantics::None,
                callee: None,
                receiver: slice_of(src, "db"),
                method: slice_of(src, "query"),
                arguments: args,
            },
        );

        let doc_kids = arena.push_children(&[cfg_var, call]);
        let root = arena.alloc(span, NodePayload::Document { children: doc_kids });
        arena.root = Some(root);

        let sem = TestSemantics;
        let payload = extract_layer3_from_uast(
            &arena,
            root,
            &Layer3ExtractInput {
                rel_path: "script.ts",
                source: src,
                language: "typescript",
                project_name: None,
                is_test: false,
                runtime_family: 1,
                policy: ExtractionPolicy::CODE_DEFAULT,
            },
            &sem,
        );

        // Object literal keys must be stored ONLY under qualified `cfg.*`, never bare `url` or `id`.
        assert!(
            payload.consts.iter().any(|c| c.name == "cfg.url" && c.value == "/api/orders"),
            "expected qualified cfg.url const: {:?}",
            payload.consts
        );
        assert!(
            !payload.consts.iter().any(|c| c.name == "url" || c.name == "id"),
            "bare object keys must NOT leak into global consts: {:?}",
            payload.consts
        );

        // Top-level call artifacts must attach to `<module_init>`, not `FILE_LOCAL`.
        let mod_init_idx = payload
            .nodes
            .iter()
            .position(|n| n.name == "<module_init>" && matches!(n.data, NodeData::Function(_)))
            .map(|i| LocalNodeIdx((i + 1) as u32))
            .expect("expected synthetic <module_init> function for top-level call");

        assert!(
            payload
                .edges
                .iter()
                .any(|e| e.from == mod_init_idx && e.kind == RelationshipKind::PassesLiteral),
            "PassesLiteral must attach to <module_init>, not FILE_LOCAL"
        );
        assert!(
            payload
                .semantics
                .sql_sites
                .iter()
                .all(|s| s.enclosing == mod_init_idx),
            "top-level sql_sites must attach to <module_init>: {:?}",
            payload.semantics.sql_sites
        );
        assert!(
            payload
                .call_slices
                .iter()
                .all(|s| s.caller == mod_init_idx),
            "top-level call_slices must attach to <module_init>: {:?}",
            payload.call_slices
        );
    }

    #[test]
    fn test_minimal_policy_skips_call_slices_literals_args_and_consts_while_keeping_calls() {
        let src = "const URL = \"/api/orders\"; db.query(\"SELECT * FROM users\")";
        let mut arena = UastArena::with_capacity(16);
        let span = TextSpan::default();
        let url_lit = arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: slice_of(src, "\"/api/orders\""),
            },
        );
        let url_var = arena.alloc(
            span,
            NodePayload::VariableDeclaration {
                name: slice_of(src, "URL"),
                modifiers: SyntaxModifiers::CONST,
                type_ref: None,
                initializer: Some(url_lit),
                is_global: true,
            },
        );
        let sql_lit = arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: slice_of(src, "\"SELECT * FROM users\""),
            },
        );
        let arg = arena.alloc(
            span,
            NodePayload::Argument {
                name: SourceSlice::EMPTY,
                expression: Some(sql_lit),
            },
        );
        let args = arena.push_children(&[arg]);
        let call = arena.alloc(
            span,
            NodePayload::CallExpression {
                kind: CallSyntaxKind::Method,
                semantics: CallValueSemantics::None,
                callee: None,
                receiver: slice_of(src, "db"),
                method: slice_of(src, "query"),
                arguments: args,
            },
        );
        let doc_kids = arena.push_children(&[url_var, call]);
        let root = arena.alloc(span, NodePayload::Document { children: doc_kids });
        arena.root = Some(root);

        let sem = TestSemantics;
        let payload = extract_layer3_from_uast(
            &arena,
            root,
            &Layer3ExtractInput {
                rel_path: "orders.spec.ts",
                source: src,
                language: "typescript",
                project_name: None,
                is_test: true,
                runtime_family: 1,
                policy: ExtractionPolicy::TEST_MINIMAL,
            },
            &sem,
        );
        assert!(payload.consts.is_empty(), "TEST_MINIMAL must not populate consts");
        assert!(payload.call_slices.is_empty(), "TEST_MINIMAL must not populate call_slices");
        assert!(
            !payload
                .nodes
                .iter()
                .any(|n| matches!(n.data, NodeData::CallLiteral(_) | NodeData::CallArgument(_) | NodeData::Scope(_) | NodeData::Parameter(_))),
            "TEST_MINIMAL must not emit CallLiteral/CallArgument/Scope/Parameter"
        );
        assert!(
            payload
                .unresolved_refs
                .iter()
                .any(|r| r.target_name == "query" && r.kind == RelationshipKind::Calls),
            "TEST_MINIMAL must retain CALLS references for test impact analysis"
        );
    }

    #[test]
    fn value_relevance_filters_reject_pure_numbers_bools_nulls_and_keep_urls_sql() {
        assert!(!is_relevant_const_value(""));
        assert!(!is_relevant_const_value("42"));
        assert!(!is_relevant_const_value("60_000"));
        assert!(!is_relevant_const_value("-3.14"));
        assert!(!is_relevant_const_value("0xff"));
        assert!(!is_relevant_const_value("true"));
        assert!(!is_relevant_const_value("FALSE"));
        assert!(!is_relevant_const_value("null"));
        assert!(!is_relevant_const_value("undefined"));
        assert!(is_relevant_const_value("/api/v1/orders"));
        assert!(is_relevant_const_value("orders-topic"));
        assert!(is_relevant_const_value("SELECT id\nFROM orders\nWHERE active = 1\nORDER BY id"));
        assert!(!is_relevant_config_kv_value("true"));
        assert!(!is_relevant_config_kv_value("5432"));
        assert!(!is_relevant_config_kv_value("line1\nline2"));
        assert!(is_relevant_config_kv_value("postgres://localhost:5432/orders_db"));
    }

    #[test]
    fn go_type_stripping_qualified_bindings_and_named_returns() {
        assert_eq!(strip_generics("*Context"), "Context");
        assert_eq!(strip_generics("[]*Error"), "Error");
        assert_eq!(strip_generics("...Option"), "Option");
        assert_eq!(strip_generics("*Engine[T]"), "Engine");
        assert_eq!(strip_generics("&mut OrderService"), "OrderService");

        assert_eq!(binding_type_name("*Context", "go"), "Context");
        assert_eq!(binding_type_name("http.ResponseWriter", "go"), "http.ResponseWriter");
        assert_eq!(binding_type_name("*pkg.Engine", "go"), "pkg.Engine");
        assert_eq!(binding_type_name("http.ResponseWriter", "csharp"), "ResponseWriter");

        use ce_semantics::go::extract_go_named_returns;
        assert_eq!(
            extract_go_named_returns("(c *Context, r *Engine)"),
            vec![
                ("c".to_owned(), "*Context".to_owned()),
                ("r".to_owned(), "*Engine".to_owned()),
            ]
        );
        assert_eq!(
            extract_go_named_returns("(a, b *Item)"),
            vec![
                ("a".to_owned(), "*Item".to_owned()),
                ("b".to_owned(), "*Item".to_owned()),
            ]
        );
        assert!(extract_go_named_returns("(*Engine, error)").is_empty());
        assert!(extract_go_named_returns("(func(int) error, error)").is_empty());
    }

    #[test]
    fn rust_lifetimes_generic_bounds_nested_types_and_collections() {
        // Rust lifetime & mut prefix stripping
        assert_eq!(strip_generics("&'a mut Deserializer<R>"), "Deserializer");
        assert_eq!(strip_generics("&'de str"), "str");
        assert_eq!(strip_generics("&'static RawValue"), "RawValue");
        assert_eq!(binding_type_name("&'a mut Map<String, Value>", "rust"), "Map");

        // Qualified nested type names preserved when both Outer and Inner are PascalCase
        assert_eq!(binding_type_name("FunSpec.Builder", "kotlin"), "FunSpec.Builder");
        assert_eq!(
            binding_type_name("com.squareup.kotlinpoet.CodeBlock.Builder?", "kotlin"),
            "CodeBlock.Builder"
        );
        assert_eq!(binding_type_name("http.ResponseWriter", "csharp"), "ResponseWriter");

        // Generic trait / interface bounds from headers (inline + where clause)
        assert_eq!(
            extract_generic_bounds_from_header("impl<'de, R: Read<'de>> Deserializer<R>"),
            vec![("R".to_owned(), "Read".to_owned())]
        );
        assert_eq!(
            extract_generic_bounds_from_header("fn fmt<W: ?Sized + io::Write>(w: &mut W)"),
            vec![("W".to_owned(), "Write".to_owned())]
        );
        assert_eq!(
            extract_generic_bounds_from_header("fn parse<R>(r: R) where R: Read<'de>"),
            vec![("R".to_owned(), "Read".to_owned())]
        );

        // Collection element type extraction
        assert_eq!(
            extract_collection_element_type("List<RuleComponent<T, TProperty>>", "csharp").as_deref(),
            Some("RuleComponent")
        );
        assert_eq!(
            extract_collection_element_type("Accept[]", "typescript").as_deref(),
            Some("Accept")
        );
        assert_eq!(
            extract_collection_element_type("list[OrderItem]", "python").as_deref(),
            Some("OrderItem")
        );

        // Python class-reference annotations & leading-underscore class idents
        assert_eq!(
            unwrap_python_class_type_annotation("type[JSONProvider]"),
            Some("JSONProvider")
        );
        assert_eq!(
            unwrap_python_class_type_annotation("t.Type[FlaskClient] | None"),
            Some("FlaskClient")
        );
        assert!(looks_like_class_ident("_CollectErrors"));
        assert!(looks_like_class_ident("DefaultJSONProvider"));
        assert!(!looks_like_class_ident("ALL_CAPS_CONST"));
        assert!(!looks_like_class_ident("helper_fn"));
    }

    #[test]
    fn batch_d_narrowing_dsl_callbacks_enums_and_maps() {
        // Generic map value extraction
        assert_eq!(
            extract_collection_element_type("dict[str, JSONTag]", "python").as_deref(),
            Some("JSONTag")
        );
        assert_eq!(
            extract_collection_element_type("Map<String, RouteHandler>", "kotlin").as_deref(),
            Some("RouteHandler")
        );
        assert_eq!(
            extract_collection_element_type("dict[str, JSONTag] | None", "python").as_deref(),
            Some("JSONTag")
        );

        // Rust tuple enum variant payloads (including Box<T> unwrapping)
        assert_eq!(
            extract_tuple_variant_payload("Occupied(OccupiedEntry<'a>)", "rust").as_deref(),
            Some("OccupiedEntry")
        );
        assert_eq!(
            extract_tuple_variant_payload("Object(Map<String, Value>)", "rust").as_deref(),
            Some("Map")
        );
        assert_eq!(
            extract_tuple_variant_payload("Inner(Box<ErrorImpl>)", "rust").as_deref(),
            Some("ErrorImpl")
        );

        // Kotlin DSL receiver lambdas & C#/TS callback params
        assert_eq!(
            extract_dsl_receiver_type("CodeBlock.Builder.() -> Unit", "kotlin").as_deref(),
            Some("CodeBlock.Builder")
        );
        assert_eq!(
            extract_callback_param_types("Action<ValidationStrategy<T>>", "csharp"),
            vec![(0, "ValidationStrategy".to_owned())]
        );
        assert_eq!(
            extract_callback_param_types("Func<OrderContext, bool>", "csharp"),
            vec![(0, "OrderContext".to_owned())]
        );

        // Flow-sensitive narrowing: Kotlin `when (o) { is TypeSpec -> ... }`, Rust `match`, TS/Java/Py `if`
        let mut variants = FxHashMap::default();
        variants.insert("Entry::Occupied".to_owned(), "OccupiedEntry".to_owned());
        variants.insert("Occupied".to_owned(), "OccupiedEntry".to_owned());

        assert_eq!(extract_switch_subject("(o)").as_deref(), Some("o"));
        assert_eq!(
            extract_branch_narrowings("is TypeSpec", Some("o"), "kotlin", &variants),
            vec![("o".to_owned(), "TypeSpec".to_owned())]
        );
        assert_eq!(
            extract_branch_narrowings("Entry::Occupied(mut e)", Some("self"), "rust", &variants),
            vec![("e".to_owned(), "OccupiedEntry".to_owned())]
        );
        assert_eq!(
            extract_branch_narrowings("Value::Object(map)", Some("val"), "rust", &variants),
            vec![("map".to_owned(), "$enumvar:Value:Object".to_owned())]
        );
        assert_eq!(
            extract_if_narrowings("child instanceof JSXNode", "typescript", &variants),
            vec![("child".to_owned(), "JSXNode".to_owned())]
        );
        assert_eq!(
            extract_if_narrowings("isinstance(tag, JSONTag)", "python", &variants),
            vec![("tag".to_owned(), "JSONTag".to_owned())]
        );
        assert!(extract_if_narrowings("!(x instanceof JSXNode)", "typescript", &variants).is_empty());
        // A null guard says nothing about the type: `not` must not be read as one.
        assert!(extract_if_narrowings("prices is not null", "csharp", &variants).is_empty());
        assert!(extract_if_narrowings("prices is not None", "python", &variants).is_empty());
        assert_eq!(
            extract_if_narrowings("a is not null && b is OrderContext", "csharp", &variants),
            vec![("b".to_owned(), "OrderContext".to_owned())]
        );
    }

    #[test]
    fn batch_e_rust_struct_variant_patterns_and_aliases() {
        let mut variants = FxHashMap::default();
        variants.insert("Compound::Map::ser".to_owned(), "Serializer".to_owned());
        variants.insert("Map::ser".to_owned(), "Serializer".to_owned());
        variants.insert("Compound::Map::state".to_owned(), "State".to_owned());

        assert_eq!(
            extract_branch_narrowings("Compound::Map { ser, state }", Some("self"), "rust", &variants),
            vec![
                ("ser".to_owned(), "Serializer".to_owned()),
                ("state".to_owned(), "State".to_owned()),
            ]
        );
        assert_eq!(
            extract_branch_narrowings(
                "Compound::Map { ser: mut s, .. }",
                Some("self"),
                "rust",
                &variants
            ),
            vec![("s".to_owned(), "Serializer".to_owned())]
        );
        assert_eq!(
            extract_branch_narrowings(
                "OtherEnum::Node { writer }",
                Some("self"),
                "rust",
                &variants
            ),
            vec![("writer".to_owned(), "$vfield:OtherEnum:Node:writer".to_owned())]
        );
        // Declared type parameter extraction (CRTP) must capture declared `<T>` but never base args.
        assert_eq!(
            extract_declared_type_params_from_header(
                "public interface Builder<out T : Builder<T>> : Super<Concrete>"
            ),
            vec!["T".to_owned()]
        );
        assert_eq!(
            extract_declared_type_params_from_header(
                "public class RuleBuilder<T, TProperty> : IRuleBuilder<T, TProperty>"
            ),
            vec!["T".to_owned(), "TProperty".to_owned()]
        );
        assert!(
            extract_declared_type_params_from_header(
                "class JsonAdapter extends TypeAdapter<JsonElement>"
            )
            .is_empty()
        );
        assert!(
            extract_declared_type_params_from_header(
                "class JsonAdapter : TypeAdapter<JsonElement>"
            )
            .is_empty()
        );
    }
}
