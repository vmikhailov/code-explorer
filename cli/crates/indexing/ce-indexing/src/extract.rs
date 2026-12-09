//! Universal, language-agnostic Layer 3 extractor operating strictly over [`ce_uast::UastArena`].
//!
//! Emits strongly-typed [`ce_ontology::NodeData`] records directly into [`Layer3FilePayload`]
//! with **zero** language-name branches (`if lang == ...`), zero `serde_json::Value` maps,
//! and zero `tree-sitter` imports.

use ce_ontology::{
    CallArgumentProps, CallLiteralProps, EdgeData, FunctionKind, FunctionProps, GraphNode,
    LiteralKind, LiteralArgEdgeProps, MemberKind, MemberProps, NodeData, ParameterProps,
    RelationshipKind, ScopeKind, ScopeProps, TypeKind, TypeProps, Visibility,
};
use ce_uast::enricher::analyze_function_body_scopes_with_profile;
use ce_uast::{
    CallSyntaxKind, FunctionSyntaxKind, LiteralSyntaxKind, MemberSyntaxKind, NodeId, NodePayload,
    NodeRange, ScopeKind as UastScopeKind, SqlOperationKind, SyntaxListKind, SyntaxModifiers,
    TypeSyntaxKind, UastArena,
};
use rustc_hash::FxHashMap;

use ce_semantics::{classify_sql_query_name, looks_like_sql, typed_bridge::is_non_primitive_type};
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
    };
    ex.visit_top(root, FILE_LOCAL, None, input.is_test, 0);
    payload
}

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
}

impl<'a> Extractor<'a> {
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
                for &c in self.arena.children_of(*children) {
                    self.visit_top(c, parent, enclosing_type, enclosing_is_test, depth + 1);
                }
            }
            NodePayload::NamespaceDeclaration { name, children, .. } => {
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
                for &c in self.arena.children_of(*children) {
                    self.visit_top(c, parent, enclosing_type, enclosing_is_test, depth + 1);
                }
                if pushed {
                    self.namespace_stack.pop();
                }
            }
            NodePayload::ImportDeclaration {
                source: imp,
                is_reexport,
                specifiers,
                ..
            } => {
                let target = self
                    .arena
                    .slice_trimmed(*imp, self.source)
                    .trim_matches(|c| matches!(c, '"' | '\'' | '`'));
                if !target.is_empty() {
                    self.out.semantics.imports.push(target.to_owned());
                    self.out.unresolved_refs.push(LocalUnresolvedRef {
                        source: FILE_LOCAL,
                        target_name: target.to_owned(),
                        receiver: None,
                        kind: RelationshipKind::DependsOn,
                        line: Some(span.start_line.saturating_add(1)),
                        col: Some(span.start_col.saturating_add(1)),
                    });
                }
                if *is_reexport {
                    for &spec in self.arena.children_of(*specifiers) {
                        self.visit_top(spec, parent, enclosing_type, enclosing_is_test, depth + 1);
                    }
                }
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
                    });
                }
                for &m in self.arena.children_of(*members) {
                    self.visit_top(m, parent, enc.as_deref(), enclosing_is_test, depth + 1);
                }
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
                self.extract_config_kv(span.start_line.saturating_add(1), *key, *value, depth);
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
                start_line,
                end_line,
                start_col,
                end_col,
                loc,
                attributes: attr_names,
            }),
        )
        .with_path(self.rel_path)
        .with_file_path(self.rel_path);

        let type_local = self.push_node(node);
        let rel = if parent == FILE_LOCAL {
            RelationshipKind::DeclaresType
        } else {
            RelationshipKind::Contains
        };
        self.push_edge(parent, type_local, rel, EdgeData::None);
        self.record_decorators(annotations, type_local, parent, name, true, is_test, depth);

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
                    self.out.semantics.base_types.push(CachedBaseTypeSite {
                        owner: type_local,
                        owner_name: name.to_owned(),
                        base_raw: raw_base.clone(),
                        is_interface: is_iface,
                        line: bt_node.span.start_line.saturating_add(1),
                    });
                    self.out.unresolved_refs.push(LocalUnresolvedRef {
                        source: type_local,
                        target_name: short.to_owned(),
                        receiver: None,
                        kind: if is_iface {
                            RelationshipKind::Implements
                        } else {
                            RelationshipKind::InheritsFrom
                        },
                        line: Some(bt_node.span.start_line.saturating_add(1)),
                        col: Some(bt_node.span.start_col.saturating_add(1)),
                    });
                }
            }
        }
        if is_db_context || !base_names.is_empty() {
            self.out.type_hints.push((
                type_local,
                TypeScratchHints {
                    is_db_context,
                    framework: None,
                    selector: None,
                    base_types: base_names,
                },
            ));
        }

        for &m in self.arena.children_of(members) {
            self.visit_top(m, type_local, Some(&qualified), is_test, depth + 1);
        }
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
        let param_ids = self.arena.children_of(parameters);
        let ret_str = return_type.map(|r| self.type_ref_text(r)).filter(|s| !s.is_empty());

        let scope_res = body.map(|b| {
            analyze_function_body_scopes_with_profile(
                self.arena,
                b,
                self.source,
                self.semantics.scope_profile(),
            )
        });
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
            attributes: attr_names,
        };

        let fn_local = self.push_node(
            GraphNode::new(fid.clone(), name, NodeData::Function(fn_props))
                .with_path(self.rel_path)
                .with_file_path(self.rel_path),
        );
        let rel = if parent == FILE_LOCAL {
            RelationshipKind::Contains
        } else {
            RelationshipKind::HasMethod
        };
        self.push_edge(parent, fn_local, rel, EdgeData::None);
        self.record_decorators(annotations, fn_local, parent, name, false, is_test, depth);

        if let Some(rt) = ret_str {
            let short = strip_generics(&rt);
            if is_non_primitive_type(short) {
                self.out.unresolved_refs.push(LocalUnresolvedRef {
                    source: fn_local,
                    target_name: short.to_owned(),
                    receiver: None,
                    kind: RelationshipKind::UsesType,
                    line: Some(start_line),
                    col: Some(start_col),
                });
            }
        }

        if local_loop > 0 || !recv_text.is_empty() {
            self.out.fn_hints.push((
                fn_local,
                FunctionScratchHints {
                    is_extension: false,
                    receiver_type: (!recv_text.is_empty()).then(|| recv_text.to_owned()),
                    trait_name: None,
                    local_max_loop_depth: local_loop,
                },
            ));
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
                self.push_edge(fn_local, param_local, RelationshipKind::HasParameter, EdgeData::None);
                self.out.fn_params.push(LocalFnParam {
                    function: fn_local,
                    position,
                    name: pname.to_owned(),
                    data_type: ptype.clone(),
                    nature,
                });
                if let Some(ref dt) = ptype {
                    let short = strip_generics(dt);
                    if is_non_primitive_type(short) {
                        self.out.var_bindings.push(LocalVarBinding {
                            scope: fn_local,
                            var_name: pname.to_owned(),
                            type_name: short.to_owned(),
                        });
                        self.out.unresolved_refs.push(LocalUnresolvedRef {
                            source: fn_local,
                            target_name: short.to_owned(),
                            receiver: None,
                            kind: RelationshipKind::UsesType,
                            line: Some(pn.span.start_line.saturating_add(1)),
                            col: Some(pn.span.start_col.saturating_add(1)),
                        });
                    }
                }
            }
        }

        // Control-flow scopes computed once from the same `UastArena`.
        if let Some(res) = scope_res {
            for (seq, sc) in res.scopes.into_iter().enumerate() {
                let s_id = ids::scope_id(&fid, sc.scope_kind.as_str(), sc.start_line, seq as u32);
                let loc = sc.end_line.saturating_sub(sc.start_line).saturating_add(1);
                let s_local = self.push_node(
                    GraphNode::new(
                        s_id,
                        sc.scope_name,
                        NodeData::Scope(ScopeProps {
                            kind: map_scope_kind(sc.scope_kind),
                            depth: sc.depth.min(u16::MAX as u32) as u16,
                            start_line: sc.start_line,
                            end_line: sc.end_line,
                            loc,
                            is_empty: sc.is_empty,
                            has_comment: sc.has_comment,
                            has_linear_scan: sc.linear_scan_count > 0,
                        }),
                    )
                    .with_file_path(self.rel_path),
                );
                self.push_edge(fn_local, s_local, RelationshipKind::Contains, EdgeData::None);
            }
        }

        if let Some(b) = body {
            self.visit_expr(b, fn_local, is_test, depth + 1);
        }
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
        let is_const =
            kind == MemberSyntaxKind::Constant || modifiers.contains(SyntaxModifiers::CONST);
        let init_preview = initializer.map(|i| self.node_preview(i));
        let str_lits = initializer.map_or(0, |i| self.count_string_literals(i, 0));
        let attrs = self.collect_annotation_names(annotations);

        if is_const
            && let Some(init_id) = initializer
            && let Some(val) = self.eval_string_literal(init_id)
        {
            self.out.consts.push(ConstEntry {
                name: name.to_owned(),
                value: val,
                is_exported: modifiers.contains(SyntaxModifiers::PUBLIC)
                    || modifiers.contains(SyntaxModifiers::EXPORT),
            });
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

        if let Some(raw_dt) = dt {
            self.out.semantics.member_types.push(CachedMemberTypeSite {
                owner: parent,
                member: m_local,
                member_name: name.to_owned(),
                type_raw: raw_dt.clone(),
                line: start_line,
            });
            let short = strip_generics(&raw_dt);
            if is_non_primitive_type(short) {
                self.out.var_bindings.push(LocalVarBinding {
                    scope: parent,
                    var_name: name.to_owned(),
                    type_name: short.to_owned(),
                });
                self.out.unresolved_refs.push(LocalUnresolvedRef {
                    source: m_local,
                    target_name: short.to_owned(),
                    receiver: None,
                    kind: RelationshipKind::UsesType,
                    line: Some(start_line),
                    col: None,
                });
            }
        }

        if let Some(init_id) = initializer {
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
        let is_const = modifiers.contains(SyntaxModifiers::CONST);
        if let Some(tr) = type_ref {
            let dt = self.type_ref_text(tr);
            let short = strip_generics(&dt);
            if is_non_primitive_type(short) {
                self.out.var_bindings.push(LocalVarBinding {
                    scope: enclosing,
                    var_name: name.to_owned(),
                    type_name: short.to_owned(),
                });
            }
        } else if let Some(init_id) = initializer
            && let Some(ctor_ty) = self.inferred_constructor_type(init_id)
        {
            self.out.var_bindings.push(LocalVarBinding {
                scope: enclosing,
                var_name: name.to_owned(),
                type_name: ctor_ty,
            });
        }

        if let Some(init_id) = initializer {
            if let Some(init_node) = self.arena.get(init_id)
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
                return;
            }
        }

        // Emit module-level variable/constant declarations (`enclosing == FILE_LOCAL`) as
        // `Member` nodes (excluding callable initializers, which are emitted as `Function`).
        let is_callable_init = initializer
            .and_then(|id| self.arena.get(id))
            .is_some_and(|n| {
                matches!(
                    n.payload,
                    NodePayload::FunctionDeclaration { .. } | NodePayload::LambdaExpression { .. }
                )
            });
        if enclosing == FILE_LOCAL && !is_callable_init {
            let (start_line, end_line, _, _, loc) = span_coords(span);
            let qualified = self.qualify(None, name);
            let symbol = self.full_symbol(&qualified);
            let mid = self.unique_id(ids::member_id(self.rel_path, &qualified, start_line));
            let dt = type_ref
                .map(|t| self.type_ref_text(t))
                .filter(|s| !s.is_empty());
            let is_upper_const = name.len() >= 2
                && name
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
                && name.bytes().any(|b| b.is_ascii_uppercase());
            let eff_const = is_const || is_upper_const;
            let init_preview = initializer.map(|i| self.node_preview(i));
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
            self.push_edge(FILE_LOCAL, m_local, RelationshipKind::Contains, EdgeData::None);
        }

        if let Some(init_id) = initializer {
            if let Some(val) = self.eval_string_literal(init_id) {
                if is_const || enclosing == FILE_LOCAL {
                    self.out.consts.push(ConstEntry {
                        name: name.to_owned(),
                        value: val.clone(),
                        is_exported: modifiers.contains(SyntaxModifiers::PUBLIC)
                            || modifiers.contains(SyntaxModifiers::EXPORT),
                    });
                }
                if looks_like_sql(&val) {
                    self.out.semantics.sql_sites.push(CachedSqlSite {
                        enclosing,
                        operation: sql_op_verb(&val).to_owned(),
                        raw_sql: val,
                        line: span.start_line.saturating_add(1),
                    });
                }
            } else if (is_const || enclosing == FILE_LOCAL)
                && let Some(init_node) = self.arena.get(init_id)
                && let NodePayload::CollectionExpression {
                    kind: ce_uast::CollectionSyntaxKind::Object,
                    elements,
                } = &init_node.payload
            {
                let is_exp = modifiers.contains(SyntaxModifiers::PUBLIC)
                    || modifiers.contains(SyntaxModifiers::EXPORT);
                for &eid in self.arena.children_of(*elements) {
                    if let Some(en) = self.arena.get(eid)
                        && let NodePayload::KeyValueExpression {
                            key,
                            value: Some(vid),
                        } = &en.payload
                        && let Some(val) = self.eval_string_literal(*vid)
                    {
                        let k = unquote_literal(self.arena.slice_trimmed(*key, self.source));
                        if !k.is_empty() {
                            self.out.consts.push(ConstEntry {
                                name: format!("{name}.{k}"),
                                value: val.clone(),
                                is_exported: is_exp,
                            });
                            self.out.consts.push(ConstEntry {
                                name: k,
                                value: val,
                                is_exported: is_exp,
                            });
                        }
                    }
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
            NodePayload::CallExpression {
                kind,
                callee,
                receiver,
                method,
                arguments,
                ..
            } => {
                self.extract_call(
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

        if !meth.is_empty() {
            let rel_kind = if kind == CallSyntaxKind::Constructor {
                RelationshipKind::Instantiates
            } else {
                RelationshipKind::Calls
            };
            self.out.unresolved_refs.push(LocalUnresolvedRef {
                source: enclosing,
                target_name: strip_generics(&meth).to_owned(),
                receiver: (!recv.is_empty()).then(|| recv.clone()),
                kind: rel_kind,
                line: Some(line),
                col: Some(col),
            });
        }

        let arg_ids = self.arena.children_of(arguments);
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
            let raw_expr = self.node_preview(expr_id);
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

            if let Some(lit_node) = self.arena.get(expr_id)
                && let NodePayload::LiteralExpression { kind: lk, .. } = &lit_node.payload
            {
                let lit_val = string_val
                    .clone()
                    .unwrap_or_else(|| self.expr_text(expr_id));
                let role = self
                    .semantics
                    .classify_call_literal_role(&meth, &lit_val, is_numeric);
                let l_line = lit_node.span.start_line.saturating_add(1);
                let l_col = lit_node.span.start_col.saturating_add(1);
                let lid = self.unique_id(ids::call_literal_id(self.rel_path, l_line, l_col, pos));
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
                            is_test: enclosing_is_test,
                        }),
                    )
                    .with_file_path(self.rel_path),
                );
                self.push_edge(
                    enclosing,
                    lit_local,
                    RelationshipKind::PassesLiteral,
                    EdgeData::LiteralArg(LiteralArgEdgeProps {
                        arg_index: pos,
                        role,
                    }),
                );
                if matches!(lk, LiteralSyntaxKind::String | LiteralSyntaxKind::RawString)
                    && looks_like_sql(&lit_val)
                {
                    self.out.semantics.sql_sites.push(CachedSqlSite {
                        enclosing,
                        operation: sql_op_verb(&lit_val).to_owned(),
                        raw_sql: lit_val.clone(),
                        line: l_line,
                    });
                }
                self.out.call_slices.push(LocalCallSlice {
                    caller: enclosing,
                    callee_name: meth.clone(),
                    receiver: (!recv.is_empty()).then(|| recv.clone()),
                    arg_index: pos,
                    raw_expr,
                    resolved_value: Some(lit_val),
                    role,
                    line,
                });
            } else if !raw_expr.is_empty() {
                let role = self
                    .semantics
                    .classify_call_literal_role(&meth, &raw_expr, false);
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
                        }),
                    )
                    .with_file_path(self.rel_path),
                );
                self.push_edge(
                    enclosing,
                    arg_local,
                    RelationshipKind::PassesArgument,
                    EdgeData::None,
                );
                self.out.call_slices.push(LocalCallSlice {
                    caller: enclosing,
                    callee_name: meth.clone(),
                    receiver: (!recv.is_empty()).then(|| recv.clone()),
                    arg_index: pos,
                    raw_expr,
                    resolved_value: string_val,
                    role,
                    line,
                });
            }

            // Recurse into nested call expressions inside arguments.
            self.visit_expr(expr_id, enclosing, enclosing_is_test, depth + 1);
        }

        if let Some(cid) = callee {
            self.visit_expr(cid, enclosing, enclosing_is_test, depth + 1);
        }

        if !meth.is_empty() {
            self.out.semantics.calls.push(CachedCallSite {
                enclosing,
                receiver: recv,
                method: meth,
                args: cached_args,
                line,
                col,
            });
        }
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
                    self.out.config_kv.push(ConfigEntry {
                        key: self.config_key_stack.join("."),
                        value: v_str,
                        line,
                    });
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
                    if idx < MAX_CALL_ARGS {
                        args.push(CachedArg {
                            raw: self.node_preview(expr_id),
                            string_value: self.eval_string_literal(expr_id),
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

    fn type_ref_text(&self, nid: NodeId) -> String {
        let Some(node) = self.arena.get(nid) else {
            return String::new();
        };
        if let NodePayload::TypeReference { name, type_args, .. } = &node.payload {
            let base = self.arena.slice_trimmed(*name, self.source);
            let args = self.arena.children_of(*type_args);
            if args.is_empty() {
                return base.to_owned();
            }
            let arg_strs: Vec<String> = args.iter().map(|&a| self.type_ref_text(a)).collect();
            return format!("{base}<{}>", arg_strs.join(", "));
        }
        self.expr_text(nid)
    }

    fn expr_text(&self, nid: NodeId) -> String {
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
                match object.map(|o| self.expr_text(o)).filter(|s| !s.is_empty()) {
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
        let node = self.arena.get(nid)?;
        match &node.payload {
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String | LiteralSyntaxKind::RawString,
                value,
            } => Some(unquote_literal(self.arena.slice_trimmed(*value, self.source))),
            NodePayload::ParenthesizedExpression { expression: Some(inner) } => {
                self.eval_string_literal(*inner)
            }
            NodePayload::BinaryExpression {
                operator,
                left: Some(l),
                right: Some(r),
            } => {
                let op = self.arena.slice_trimmed(*operator, self.source);
                if op == "+" {
                    let mut a = self.eval_string_literal(*l)?;
                    let b = self.eval_string_literal(*r)?;
                    a.push_str(&b);
                    Some(a)
                } else if op == "??" || op == "||" {
                    self.eval_string_literal(*l)
                        .or_else(|| self.eval_string_literal(*r))
                } else {
                    None
                }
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

    fn inferred_constructor_type(&self, nid: NodeId) -> Option<String> {
        let node = self.arena.get(nid)?;
        if let NodePayload::CallExpression {
            kind: CallSyntaxKind::Constructor,
            method,
            callee,
            ..
        } = &node.payload
        {
            let m = self.arena.slice_trimmed(*method, self.source);
            let raw = if !m.is_empty() {
                m.to_owned()
            } else {
                callee.map(|c| self.expr_text(c)).unwrap_or_default()
            };
            let short = strip_generics(&raw);
            if is_non_primitive_type(short) {
                return Some(short.to_owned());
            }
        }
        None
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
        .trim_start_matches(['@', 'r', 'b', 'f', '$'])
        .trim_start_matches('#');
    for delim in ["\"\"\"", "'''", "\"", "'", "`"] {
        if let Some(inner) = trimmed
            .strip_prefix(delim)
            .and_then(|s| s.strip_suffix(delim))
        {
            return inner.to_owned();
        }
    }
    raw.to_owned()
}

fn strip_generics(raw: &str) -> &str {
    let before = raw.split('<').next().unwrap_or(raw).trim();
    let trimmed = before.trim_end_matches(['?', '[', ']', '&', '*']).trim();
    trimmed.rsplit(['.', ':']).next().unwrap_or(trimmed).trim()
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
}
