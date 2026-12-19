//! Universal language-agnostic Layer 3 graph extractor operating directly on [`ce_uast::UastArena`].
//!
//! Zero `tree-sitter`, zero language-name branches (`docs/architecture/parser-architecture.md`).

pub mod arg_collector;

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::enricher::analyze_function_body_scopes_with_profile;
use ce_uast::{
    CallSyntaxKind, FunctionSyntaxKind, LiteralSyntaxKind, MemberSyntaxKind, NodeId, NodePayload,
    NodeRange, SyntaxListKind, SyntaxModifiers, TypeSyntaxKind, UastArena,
};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::ast_common::{
    apply_uast_scope_metrics, bounded_initializer_text, classify_raw_variable,
    emit_call_literal_node, emit_uast_scopes,
};
use crate::extract_file_node_from_ctx;
use crate::ids;
use crate::ir::{ExtractedEdge, ExtractedNode, FnParamSignal, ParsedFile, UnresolvedRef};
use crate::semantics::{
    BaseTypeSite, CallArg, CallSite, DecoratorSite, FileSemantics, MemberTypeSite, MethodSite,
};
use crate::{LanguageSemantics, SemanticFileContext};

use arg_collector::{
    UastValueEnv, collect_assignment_slice_uast, collect_call_slices_uast, collect_flat_children,
    unquote_uast_literal,
};

const MAX_CALL_SITE_ARGS: usize = 6;

/// Complete output of the universal Layer 3 UAST pass, ready for bounded language UAST hooks
/// and Layer 4 declarative extensions.
pub struct UastExtractOutput<'a> {
    pub parsed: ParsedFile,
    pub imports: Vec<String>,
    pub semantics: FileSemantics<'a>,
    pub is_test: bool,
    pub file_namespace: Option<String>,
    pub first_top_level_stmt_line: Option<u32>,
}

/// Extracts all Layer 3 syntactic nodes, edges, unresolved references, parameter/call-slice
/// signals, and Layer 4 `FileSemantics` from a file-level [`UastArena`] in a single pass.
pub fn extract_from_uast<'a, S: LanguageSemantics + ?Sized>(
    arena: &'a UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    semantics: &S,
) -> UastExtractOutput<'a> {
    let lang = semantics.parser_id().as_str();
    let is_test = ctx.is_test_project || ctx.is_test_file;
    let file_id = ctx.file_id();
    let mut pf =
        ParsedFile::new(ctx.file_path, lang).with_semantic_profile(semantics.semantic_profile());

    let file_node = extract_file_node_from_ctx(ctx, lang).with_prop("is_test", is_test);
    pf.add_node(file_node);

    let env = UastValueEnv::build(arena, root, ctx.source);
    let mut extractor = UniversalUastExtractor {
        arena,
        ctx,
        semantics_spec: semantics,
        lang,
        file_id: &file_id,
        env: &env,
        pf: &mut pf,
        imports: Vec::new(),
        semantics: FileSemantics::default(),
        emitted_counts: FxHashMap::default(),
        seen_table_ids: FxHashSet::default(),
        seen_scope_ids: FxHashSet::default(),
        seen_lit_ids: FxHashSet::default(),
        local_types: FxHashMap::default(),
        namespace_stack: Vec::new(),
        file_namespace: None,
        first_top_level_stmt_line: None,
        query_counter: 0,
    };
    extractor.visit_container(root, &file_id, None, is_test);

    let file_namespace = extractor.file_namespace;
    let first_top_level_stmt_line = extractor.first_top_level_stmt_line;
    let imports = extractor.imports;
    let file_semantics = extractor.semantics;

    if let Some(ref ns) = file_namespace
        && let Some(file_node) = pf.nodes.first_mut()
    {
        file_node.set_prop("namespace", ns.as_str());
    }

    UastExtractOutput {
        parsed: pf,
        imports,
        semantics: file_semantics,
        is_test,
        file_namespace,
        first_top_level_stmt_line,
    }
}

struct UniversalUastExtractor<'a, 'b, S: LanguageSemantics + ?Sized> {
    arena: &'a UastArena,
    ctx: &'b SemanticFileContext<'a>,
    semantics_spec: &'b S,
    lang: &'static str,
    file_id: &'b str,
    env: &'b UastValueEnv,
    pf: &'b mut ParsedFile,
    imports: Vec<String>,
    semantics: FileSemantics<'a>,
    emitted_counts: FxHashMap<String, u32>,
    seen_table_ids: FxHashSet<String>,
    seen_scope_ids: FxHashSet<String>,
    seen_lit_ids: FxHashSet<String>,
    local_types: FxHashMap<String, String>,
    namespace_stack: Vec<String>,
    file_namespace: Option<String>,
    first_top_level_stmt_line: Option<u32>,
    query_counter: u32,
}

impl<'a, 'b, S: LanguageSemantics + ?Sized> UniversalUastExtractor<'a, 'b, S> {
    fn unique_id(&mut self, base: String) -> String {
        let count = {
            let entry = self.emitted_counts.entry(base.clone()).or_insert(0);
            *entry += 1;
            *entry
        };
        if count == 1 {
            base
        } else {
            format!("{base}#{count}")
        }
    }

    fn unique_member_id(&mut self, base: String, line: u32) -> String {
        let count = {
            let entry = self.emitted_counts.entry(base.clone()).or_insert(0);
            *entry += 1;
            *entry
        };
        if count == 1 {
            base
        } else {
            format!("{base}:{line}")
        }
    }

    fn current_namespace(&self) -> Option<String> {
        if self.namespace_stack.is_empty() {
            None
        } else {
            Some(self.namespace_stack.join("."))
        }
    }

    fn ensure_table_node(&mut self, table_name: &str) -> String {
        let tbl_id = ids::table_id(table_name);
        if self.seen_table_ids.insert(tbl_id.clone()) {
            let tbl_node = ExtractedNode::new(&tbl_id, NodeKind::Table, table_name)
                .with_path(self.ctx.file_path)
                .with_file_path(self.ctx.file_path);
            self.pf.add_node(tbl_node);
        }
        tbl_id
    }

    fn visit_container(
        &mut self,
        node_id: NodeId,
        parent_id: &str,
        enclosing_type: Option<&str>,
        in_test: bool,
    ) {
        let Some(node) = self.arena.get(node_id) else {
            return;
        };
        let src = self.ctx.source;
        match &node.payload {
            NodePayload::Document { children } => {
                for &c in self.arena.children_of(*children) {
                    self.visit_container(c, parent_id, enclosing_type, in_test);
                }
            }
            NodePayload::SyntaxList { kind, items } => {
                if *kind == SyntaxListKind::TopLevelStatement {
                    let (start_line, _) = node.span.line_range_1based();
                    if self.first_top_level_stmt_line.is_none() {
                        self.first_top_level_stmt_line = Some(start_line);
                    }
                    let mut seen_calls = FxHashSet::default();
                    for &c in self.arena.children_of(*items) {
                        self.walk_expr_for_calls(
                            c,
                            self.file_id,
                            enclosing_type,
                            in_test,
                            self.env,
                            &mut seen_calls,
                        );
                    }
                    return;
                }
                for &c in self.arena.children_of(*items) {
                    self.visit_container(c, parent_id, enclosing_type, in_test);
                }
            }
            NodePayload::NamespaceDeclaration {
                name,
                is_file_scoped,
                children,
                ..
            } => {
                let ns = self.arena.slice_trimmed(*name, src);
                let profile = self.semantics_spec.semantic_profile();
                let is_test_ns = ns == "tests"
                    || self.arena.children_of(*children).iter().any(|&cid| {
                        self.arena.get(cid).is_some_and(|cn| {
                            if let NodePayload::Annotation {
                                name: aname,
                                arguments,
                            } = &cn.payload
                            {
                                self.arena.slice_trimmed(*aname, src) == "cfg"
                                    && self.arena.children_of(*arguments).iter().any(|&aid| {
                                        self.arena.get(aid).is_some_and(|an| {
                                            profile.is_test_annotation(an.span.slice().as_trimmed(src))
                                        })
                                    })
                            } else {
                                false
                            }
                        })
                    });
                let child_in_test = in_test || is_test_ns;
                if !ns.is_empty() {
                    self.namespace_stack.push(ns.to_owned());
                    if self.file_namespace.is_none() {
                        self.file_namespace = self.current_namespace();
                    }
                }
                for &c in self.arena.children_of(*children) {
                    self.visit_container(c, parent_id, enclosing_type, child_in_test);
                }
                if !ns.is_empty() && !*is_file_scoped {
                    self.namespace_stack.pop();
                }
            }
            NodePayload::BlockStatement { statements, .. } => {
                for &c in self.arena.children_of(*statements) {
                    self.visit_container(c, parent_id, enclosing_type, in_test);
                }
            }
            NodePayload::ImportDeclaration {
                source,
                is_reexport,
                specifiers,
                ..
            } => {
                let target = unquote_uast_literal(self.arena.slice_trimmed(*source, src));
                if !target.is_empty() {
                    let (line, _) = node.span.start_pos_1based();
                    self.imports.push(target.to_owned());
                    self.pf.add_unresolved(
                        UnresolvedRef::new(self.file_id, target, RelationshipKind::DependsOn)
                            .with_line(line),
                    );
                }
                if *is_reexport {
                    for &s in self.arena.children_of(*specifiers) {
                        self.visit_container(s, parent_id, enclosing_type, in_test);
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
                self.handle_type_decl(
                    node,
                    *kind,
                    self.arena.slice_trimmed(*name, src),
                    *modifiers,
                    *annotations,
                    *base_types,
                    *members,
                    parent_id,
                    enclosing_type,
                    in_test,
                );
            }
            NodePayload::ImplDeclaration {
                target_type,
                trait_type,
                members,
                ..
            } => {
                let target = self.arena.slice_trimmed(*target_type, src);
                let tr = self.arena.slice_trimmed(*trait_type, src);
                let (line, _) = node.span.start_pos_1based();
                let owner_id = self
                    .local_types
                    .get(target)
                    .cloned()
                    .unwrap_or_else(|| parent_id.to_owned());
                if !tr.is_empty() && !target.is_empty() {
                    self.pf.add_unresolved(
                        UnresolvedRef::new(&owner_id, tr, RelationshipKind::Implements)
                            .with_line(line),
                    );
                }
                let enc = if target.is_empty() {
                    enclosing_type
                } else {
                    Some(target)
                };
                for &m in self.arena.children_of(*members) {
                    self.visit_container(m, &owner_id, enc, in_test);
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
                self.handle_function_decl(
                    node,
                    *kind,
                    self.arena.slice_trimmed(*name, src),
                    self.arena.slice_trimmed(*receiver_type, src),
                    *modifiers,
                    *annotations,
                    *parameters,
                    *return_type,
                    *body,
                    parent_id,
                    enclosing_type,
                    in_test,
                );
            }
            NodePayload::MemberDeclaration {
                kind,
                name,
                modifiers,
                type_ref,
                initializer,
                ..
            } => {
                self.handle_member_decl(
                    node,
                    *kind,
                    self.arena.slice_trimmed(*name, src),
                    *modifiers,
                    *type_ref,
                    *initializer,
                    parent_id,
                    enclosing_type,
                    in_test,
                );
            }
            NodePayload::VariableDeclaration {
                name,
                modifiers,
                type_ref,
                initializer,
                ..
            } => {
                let vname = self.arena.slice_trimmed(*name, src);
                if !vname.is_empty() {
                    if let Some(tr_id) = type_ref
                        && let Some(ty_name) = self.type_ref_name(*tr_id)
                        && ty_name != "var"
                    {
                        self.pf.add_var_binding(vname, ty_name);
                    }
                    if enclosing_type.is_none() {
                        self.emit_single_member(
                            node,
                            MemberSyntaxKind::Field,
                            vname,
                            *modifiers,
                            *type_ref,
                            *initializer,
                            parent_id,
                            None,
                            in_test,
                        );
                    }
                    if let Some(init_id) = initializer {
                        let mut seen_calls = FxHashSet::default();
                        self.walk_expr_for_calls(
                            *init_id,
                            parent_id,
                            enclosing_type,
                            in_test,
                            self.env,
                            &mut seen_calls,
                        );
                    }
                }
            }
            NodePayload::SqlStatement { raw_sql, .. } => {
                if !in_test {
                    let sql = self.arena.slice_trimmed(*raw_sql, src);
                    let (line, _) = node.span.start_pos_1based();
                    self.try_emit_sql_query(sql, line, parent_id, enclosing_type);
                }
            }
            NodePayload::UiElement { .. }
            | NodePayload::WorkspaceDeclaration { .. }
            | NodePayload::ProjectDeclaration { .. }
            | NodePayload::PropertySheetDeclaration { .. } => {}
            _ => {
                let mut seen_calls = FxHashSet::default();
                self.walk_expr_for_calls(
                    node_id,
                    parent_id,
                    enclosing_type,
                    in_test,
                    self.env,
                    &mut seen_calls,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_type_decl(
        &mut self,
        node: &ce_uast::UastNode,
        kind: TypeSyntaxKind,
        name: &'a str,
        modifiers: SyntaxModifiers,
        annotations: NodeRange,
        base_types: NodeRange,
        members: NodeRange,
        parent_id: &str,
        enclosing_type: Option<&str>,
        in_test: bool,
    ) {
        if name.is_empty() {
            return;
        }
        if kind == TypeSyntaxKind::Enum && !self.semantics_spec.emit_enum_as_type() {
            return;
        }
        let (start_line, end_line) = node.span.line_range_1based();
        let (_, start_col) = node.span.start_pos_1based();
        let end_col = node.span.end_col.saturating_add(1);
        let loc = end_line.saturating_sub(start_line).saturating_add(1);
        let qualified = match enclosing_type {
            Some(enc) => format!("{enc}.{name}"),
            None => name.to_owned(),
        };
        let ns = self.current_namespace();
        let full_symbol = match &ns {
            Some(ns_str) => format!("{ns_str}.{qualified}"),
            None => qualified.clone(),
        };
        let type_id = self.unique_id(ids::type_id(self.ctx.file_path, name));
        let type_kind_str = kind.as_type_kind_str();
        let dec_mark = self.semantics.decorators.len();
        let attrs = self.collect_annotations(annotations, &type_id, &type_id, name, true, in_test);
        let type_is_test = in_test || self.has_test_annotation(&attrs);
        if type_is_test {
            self.semantics.decorators.truncate(dec_mark);
        }
        let visibility = modifiers.visibility_str("internal");

        let extracted = build_type_extracted_node(
            &type_id,
            name,
            self.ctx.file_path,
            self.lang,
            &full_symbol,
            visibility,
            (start_line, end_line, start_col, end_col, loc),
            type_kind_str,
            type_is_test,
            modifiers,
            ns.as_deref(),
            attrs,
        );

        for &bt_id in self.arena.children_of(base_types) {
            if let Some(bt_node) = self.arena.get(bt_id)
                && let NodePayload::BaseTypeClause {
                    type_ref,
                    is_interface,
                } = &bt_node.payload
                && let Some(base_raw) = self.type_ref_name(*type_ref)
            {
                let base_clean = strip_generic_args(base_raw);
                if base_clean.is_empty() {
                    continue;
                }
                let simple = last_segment(base_clean);
                let is_non_concrete_decl = matches!(
                    kind,
                    TypeSyntaxKind::Interface | TypeSyntaxKind::Trait | TypeSyntaxKind::Protocol
                );
                self.semantics.base_types.push(BaseTypeSite {
                    type_id: type_id.clone(),
                    type_name: name,
                    base_raw,
                    base_simple: simple,
                    line: start_line,
                    is_test: type_is_test,
                    is_interface_decl: is_non_concrete_decl,
                });
                let rel = if *is_interface {
                    RelationshipKind::Implements
                } else {
                    RelationshipKind::InheritsFrom
                };
                self.pf.add_unresolved(
                    UnresolvedRef::new(&type_id, base_clean, rel).with_line(start_line),
                );
            }
        }

        self.pf.add_node(extracted);
        self.pf
            .add_edge(ExtractedEdge::new(parent_id, &type_id, RelationshipKind::Contains));
        self.local_types
            .entry(name.to_owned())
            .or_insert_with(|| type_id.clone());

        let is_record = kind == TypeSyntaxKind::Record;
        for &m in self.arena.children_of(members) {
            if let Some(m_node) = self.arena.get(m)
                && let NodePayload::SyntaxList { items, .. } = &m_node.payload
            {
                let flat_params: Vec<NodeId> = self
                    .arena
                    .children_of(*items)
                    .iter()
                    .copied()
                    .filter(|&sub| {
                        self.arena.get(sub).is_some_and(|n| {
                            matches!(n.payload, NodePayload::ParameterDeclaration { .. })
                        })
                    })
                    .collect();
                if !flat_params.is_empty() {
                    self.emit_primary_ctor_members(
                        &flat_params,
                        &type_id,
                        &qualified,
                        is_record,
                        start_line,
                        type_is_test,
                    );
                    continue;
                }
            }
            if self
                .arena
                .get(m)
                .is_some_and(|n| matches!(n.payload, NodePayload::ParameterDeclaration { .. }))
            {
                self.emit_primary_ctor_members(
                    &[m],
                    &type_id,
                    &qualified,
                    is_record,
                    start_line,
                    type_is_test,
                );
                continue;
            }
            self.visit_container(m, &type_id, Some(&qualified), type_is_test);
        }
    }

    fn emit_primary_ctor_members(
        &mut self,
        param_ids: &[NodeId],
        type_id: &str,
        qualified_type: &str,
        is_record: bool,
        type_line: u32,
        is_test: bool,
    ) {
        let src = self.ctx.source;
        let member_kind = if is_record { "property" } else { "field" };
        let vis = if is_record { "public" } else { "private" };
        for &pid in param_ids {
            let Some(pnode) = self.arena.get(pid) else {
                continue;
            };
            let NodePayload::ParameterDeclaration { name, type_ref, .. } = &pnode.payload else {
                continue;
            };
            let pname = self.arena.slice_trimmed(*name, src);
            if pname.is_empty() {
                continue;
            }
            let (pline, _) = pnode.span.line_range_1based();
            let m_qual = format!("{qualified_type}.{pname}");
            let mem_id =
                self.unique_member_id(ids::member_id(self.ctx.file_path, pname), type_line);
            let mut m_node = ExtractedNode::new(&mem_id, NodeKind::Member, pname)
                .with_path(self.ctx.file_path)
                .with_file_path(self.ctx.file_path)
                .with_language(self.lang)
                .with_symbol(&m_qual)
                .with_visibility(vis)
                .with_line_range(pline, pline)
                .with_prop("member_kind", member_kind)
                .with_prop("is_test", is_test);
            if let Some(tr_id) = type_ref
                && let Some(ty_name) = self.type_ref_name(*tr_id)
            {
                m_node.set_prop("data_type", ty_name);
                self.pf.add_var_binding(pname, ty_name);
                self.semantics.member_types.push(MemberTypeSite {
                    parent_id: type_id.to_owned(),
                    member_id: mem_id.clone(),
                    member_name: pname,
                    type_raw: ty_name,
                    line: pline,
                });
            }
            self.pf.add_node(m_node);
            self.pf
                .add_edge(ExtractedEdge::new(type_id, &mem_id, RelationshipKind::Contains));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_function_decl(
        &mut self,
        node: &ce_uast::UastNode,
        kind: FunctionSyntaxKind,
        name: &'a str,
        receiver_type: &'a str,
        modifiers: SyntaxModifiers,
        annotations: NodeRange,
        parameters: NodeRange,
        return_type: Option<NodeId>,
        body: Option<NodeId>,
        parent_id: &str,
        enclosing_type: Option<&str>,
        in_test: bool,
    ) {
        if matches!(
            kind,
            FunctionSyntaxKind::Accessor
                | FunctionSyntaxKind::Destructor
                | FunctionSyntaxKind::Operator
        ) {
            if let Some(body_id) = body {
                let mut seen_calls = FxHashSet::default();
                self.walk_expr_for_calls(
                    body_id,
                    parent_id,
                    enclosing_type,
                    in_test,
                    self.env,
                    &mut seen_calls,
                );
            }
            return;
        }
        if name.is_empty() {
            return;
        }
        let src = self.ctx.source;
        let (start_line, end_line) = node.span.line_range_1based();
        let (_, start_col) = node.span.start_pos_1based();
        let end_col = node.span.end_col.saturating_add(1);
        let loc = end_line.saturating_sub(start_line).saturating_add(1);
        let owner_type = if !receiver_type.is_empty() {
            Some(receiver_type)
        } else {
            enclosing_type
        };
        let qualified = match owner_type {
            Some(enc) => format!("{enc}.{name}"),
            None => name.to_owned(),
        };
        let ns = self.current_namespace();
        let full_symbol = match &ns {
            Some(ns_str) => format!("{ns_str}.{qualified}"),
            None => qualified.clone(),
        };
        let fn_id = self.unique_id(ids::function_id(self.ctx.file_path, name));
        let dec_mark = self.semantics.decorators.len();
        let attrs = self.collect_annotations(annotations, parent_id, &fn_id, name, false, in_test);
        let fn_is_test = in_test || self.has_test_annotation(&attrs);
        if fn_is_test {
            self.semantics.decorators.truncate(dec_mark);
        }

        let scope_res = body.map(|b| {
            analyze_function_body_scopes_with_profile(
                self.arena,
                b,
                src,
                self.semantics_spec.scope_profile(),
            )
        });
        let metrics = scope_res
            .as_ref()
            .map(|r| r.metrics)
            .unwrap_or(ce_uast::enricher::FunctionScopeMetrics {
                cyclomatic_complexity: 1,
                ..Default::default()
            });

        let mut flat_params = Vec::new();
        collect_flat_children(self.arena, parameters, src, &mut flat_params);
        let param_nodes: Vec<NodeId> = flat_params
            .into_iter()
            .filter(|&pid| {
                self.arena
                    .get(pid)
                    .is_some_and(|n| matches!(n.payload, NodePayload::ParameterDeclaration { .. }))
            })
            .collect();

        let first_param_is_this = param_nodes.first().is_some_and(|&pid| {
            self.arena
                .get(pid)
                .is_some_and(|n| n.span.slice().as_trimmed(src).starts_with("this "))
        });
        let is_static = modifiers.contains(SyntaxModifiers::STATIC);
        let is_extension = is_static && first_param_is_this;
        let visibility = modifiers.visibility_str("internal");
        let member_kind = resolve_function_member_kind(kind, owner_type.is_some());

        let extracted = build_function_extracted_node(
            &fn_id,
            name,
            self.ctx.file_path,
            self.lang,
            &full_symbol,
            visibility,
            (start_line, end_line, start_col, end_col, loc),
            member_kind,
            owner_type.is_some(),
            fn_is_test,
            modifiers.contains(SyntaxModifiers::ASYNC),
            is_static,
            is_extension,
            &metrics,
            param_nodes.len() as u32,
            attrs,
            ns.as_deref(),
        );
        self.pf.add_node(extracted);

        let effective_parent = if !receiver_type.is_empty() {
            self.local_types
                .get(receiver_type)
                .map(String::as_str)
                .unwrap_or(parent_id)
        } else {
            parent_id
        };
        self.pf
            .add_edge(ExtractedEdge::new(effective_parent, &fn_id, RelationshipKind::Contains));

        if member_kind == "method"
            && let Some(enc) = owner_type
        {
            self.semantics.methods.push(MethodSite {
                owner_id: effective_parent.to_owned(),
                owner_type_name: enc.to_owned(),
                method_id: fn_id.clone(),
                method_name: name,
                visibility,
                line: start_line,
                is_test: fn_is_test,
            });
        }

        for (idx, &p_id) in param_nodes.iter().enumerate() {
            if let Some(p_node) = self.arena.get(p_id)
                && let NodePayload::ParameterDeclaration { name, type_ref, .. } = &p_node.payload
            {
                let pname = self.arena.slice_trimmed(*name, src);
                let ptype = type_ref.and_then(|tr| self.type_ref_name(tr)).unwrap_or("");
                let (pline, _) = p_node.span.start_pos_1based();
                if !pname.is_empty() && !ptype.is_empty() {
                    self.pf.add_var_binding(pname, ptype);
                    emit_type_ref_uses(self.pf, &fn_id, ptype, pline);
                }
                if !fn_is_test && !pname.is_empty() && pname != "_" {
                    self.pf.fn_params.push(FnParamSignal {
                        fn_id: fn_id.clone(),
                        file_path: self.ctx.file_path.to_owned(),
                        language: self.lang.to_owned(),
                        index: idx,
                        name: pname.to_owned(),
                        data_type: ptype.to_owned(),
                        line: pline,
                        is_test: fn_is_test,
                        nature: None,
                        sink_callee: None,
                    });
                }
            }
        }

        if let Some(rt_id) = return_type
            && let Some(rt_name) = self.type_ref_name(rt_id)
        {
            emit_type_ref_uses(self.pf, &fn_id, rt_name, start_line);
        }

        if let Some(ref sr) = scope_res {
            emit_uast_scopes(
                self.pf,
                self.ctx.file_path,
                &fn_id,
                &sr.scopes,
                fn_is_test,
                &mut self.seen_scope_ids,
            );
        }

        if let Some(body_id) = body {
            let scoped_env = if fn_is_test {
                self.env.clone()
            } else {
                self.env.with_function_body(self.arena, body_id, src)
            };
            let mut seen_calls = FxHashSet::default();
            self.walk_expr_for_calls(
                body_id,
                &fn_id,
                owner_type,
                fn_is_test,
                &scoped_env,
                &mut seen_calls,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_member_decl(
        &mut self,
        node: &ce_uast::UastNode,
        kind: MemberSyntaxKind,
        name: &'a str,
        modifiers: SyntaxModifiers,
        type_ref: Option<NodeId>,
        initializer: Option<NodeId>,
        parent_id: &str,
        enclosing_type: Option<&str>,
        in_test: bool,
    ) {
        if kind == MemberSyntaxKind::EnumMember {
            return;
        }
        if name.is_empty() {
            if let Some(init_id) = initializer {
                let mut decls = Vec::new();
                collect_variable_decls(self.arena, init_id, &mut decls);
                for decl_id in decls {
                    if let Some(dn) = self.arena.get(decl_id)
                        && let NodePayload::VariableDeclaration {
                            name: dname,
                            type_ref: dty,
                            initializer: dinit,
                            ..
                        } = &dn.payload
                    {
                        let n = self.arena.slice_trimmed(*dname, self.ctx.source);
                        if !n.is_empty() {
                            self.emit_single_member(
                                node,
                                kind,
                                n,
                                modifiers,
                                dty.or(type_ref),
                                *dinit,
                                parent_id,
                                enclosing_type,
                                in_test,
                            );
                        }
                    }
                }
            }
            return;
        }
        self.emit_single_member(
            node,
            kind,
            name,
            modifiers,
            type_ref,
            initializer,
            parent_id,
            enclosing_type,
            in_test,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_single_member(
        &mut self,
        node: &ce_uast::UastNode,
        kind: MemberSyntaxKind,
        name: &'a str,
        modifiers: SyntaxModifiers,
        type_ref: Option<NodeId>,
        initializer: Option<NodeId>,
        parent_id: &str,
        enclosing_type: Option<&str>,
        in_test: bool,
    ) {
        if name.is_empty() {
            return;
        }
        let src = self.ctx.source;
        let (start_line, end_line) = node.span.line_range_1based();
        let (_, start_col) = node.span.start_pos_1based();
        let end_col = node.span.end_col.saturating_add(1);
        let loc = end_line.saturating_sub(start_line).saturating_add(1);
        let qualified = match enclosing_type {
            Some(enc) => format!("{enc}.{name}"),
            None => name.to_owned(),
        };
        let mid = self.unique_member_id(ids::member_id(self.ctx.file_path, name), start_line);
        let member_kind = kind.as_member_kind_str();
        let is_const = modifiers.contains(SyntaxModifiers::CONST);
        let is_static = modifiers.contains(SyntaxModifiers::STATIC);
        let init_raw = initializer
            .and_then(|id| self.arena.get(id))
            .map(|n| n.span.slice().as_trimmed(src))
            .map(|raw| raw.strip_prefix('=').map(str::trim).unwrap_or(raw))
            .unwrap_or("");
        let init_text = bounded_initializer_text(init_raw, 512);
        let var_type = classify_raw_variable(name, &init_text, "class", is_const)
            .unwrap_or_else(|| member_kind.to_owned());
        let visibility = modifiers.visibility_str("internal");

        let mut extracted = build_member_extracted_node(
            &mid,
            name,
            self.ctx.file_path,
            self.lang,
            &qualified,
            visibility,
            (start_line, end_line, start_col, end_col, loc),
            member_kind,
            var_type,
            init_text,
            is_const,
            in_test,
            is_static,
            initializer.map(|init_id| count_string_literals_uast(self.arena, init_id)),
        );
        if let Some(tr_id) = type_ref
            && let Some(ty_name) = self.type_ref_name(tr_id)
        {
            extracted.set_prop("data_type", ty_name);
            self.pf.add_var_binding(name, ty_name);
            self.semantics.member_types.push(MemberTypeSite {
                parent_id: parent_id.to_owned(),
                member_id: mid.clone(),
                member_name: name,
                type_raw: ty_name,
                line: start_line,
            });
        } else if let Some(init_id) = initializer
            && let Some(ctor_ty) = self.find_constructor_type(init_id)
        {
            extracted.set_prop("data_type", ctor_ty);
            self.pf.add_var_binding(name, ctor_ty);
            self.semantics.member_types.push(MemberTypeSite {
                parent_id: parent_id.to_owned(),
                member_id: mid.clone(),
                member_name: name,
                type_raw: ctor_ty,
                line: start_line,
            });
        }
        self.pf.add_node(extracted);
        self.pf
            .add_edge(ExtractedEdge::new(parent_id, &mid, RelationshipKind::Contains));
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_expr_for_calls(
        &mut self,
        node_id: NodeId,
        caller_id: &str,
        enclosing_type: Option<&str>,
        in_test: bool,
        env: &UastValueEnv,
        seen_calls: &mut FxHashSet<&'a str>,
    ) {
        let Some(node) = self.arena.get(node_id) else {
            return;
        };
        let src = self.ctx.source;
        match &node.payload {
            NodePayload::TypeDeclaration { .. } | NodePayload::FunctionDeclaration { .. } => {
                self.visit_container(node_id, caller_id, enclosing_type, in_test);
                return;
            }
            NodePayload::VariableDeclaration {
                name,
                type_ref,
                initializer,
                ..
            } => {
                let vname = self.arena.slice_trimmed(*name, src);
                if !vname.is_empty() {
                    let declared_ty = type_ref
                        .and_then(|tr| self.type_ref_name(tr))
                        .filter(|t| *t != "var");
                    if let Some(ty_name) = declared_ty {
                        self.pf.add_var_binding(vname, ty_name);
                    } else if let Some(init_id) = initializer
                        && let Some(ctor_ty) = self.find_constructor_type(*init_id)
                    {
                        self.pf.add_var_binding(vname, ctor_ty);
                    }
                }
            }
            NodePayload::AssignmentExpression {
                left: Some(l),
                right: Some(r),
                ..
            } => {
                collect_assignment_slice_uast(
                    self.arena, *l, *r, caller_id, src, in_test, env, self.pf,
                );
                if let Some(ctor_ty) = self.find_constructor_type(*r)
                    && let Some(lhs_node) = self.arena.get(*l)
                {
                    let lhs_raw = lhs_node.span.slice().as_trimmed(src);
                    let lhs_leaf = lhs_raw.rsplit(['.', ':']).next().unwrap_or(lhs_raw).trim();
                    if !lhs_leaf.is_empty()
                        && lhs_leaf
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
                    {
                        self.pf.add_var_binding(lhs_leaf, ctor_ty);
                    }
                }
            }
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String | LiteralSyntaxKind::RawString,
                value,
            } => {
                if !in_test {
                    let cleaned = unquote_uast_literal(self.arena.slice_trimmed(*value, src));
                    let (line, _) = node.span.start_pos_1based();
                    self.try_emit_sql_query(cleaned, line, caller_id, enclosing_type);
                }
            }
            NodePayload::InterpolatedStringExpression { .. } => {
                if !in_test {
                    let cleaned = unquote_uast_literal(node.span.slice().as_trimmed(src));
                    let (line, _) = node.span.start_pos_1based();
                    self.try_emit_sql_query(cleaned, line, caller_id, enclosing_type);
                }
            }
            NodePayload::SqlStatement { raw_sql, .. } => {
                if !in_test {
                    let sql = self.arena.slice_trimmed(*raw_sql, src);
                    let (line, _) = node.span.start_pos_1based();
                    self.try_emit_sql_query(sql, line, caller_id, enclosing_type);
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
                let recv_str = self.arena.slice_trimmed(*receiver, src);
                let meth_raw = self.arena.slice_trimmed(*method, src);
                let (line, col) = node.span.start_pos_1based();
                let call_args = self.extract_uast_call_args(*arguments, env);

                if *kind == CallSyntaxKind::Constructor {
                    let simple = last_segment(strip_generic_args(meth_raw));
                    if !simple.is_empty() {
                        collect_call_slices_uast(
                            self.arena,
                            *arguments,
                            simple,
                            simple,
                            caller_id,
                            src,
                            in_test,
                            env,
                            self.pf,
                        );
                        self.emit_call_arg_literals(*arguments, simple, caller_id, in_test);
                        if !in_test {
                            self.semantics.calls.push(CallSite {
                                receiver: simple,
                                method: simple,
                                full_callee: simple,
                                args: call_args,
                                line,
                                col,
                                enclosing_id: caller_id.to_owned(),
                            });
                        }
                    }
                } else {
                    let meth_str = strip_generic_args(meth_raw);
                    if !meth_str.is_empty() {
                        let clean_recv = recv_str.strip_prefix("this.").unwrap_or(recv_str);
                        let full_callee_owned = if clean_recv.is_empty() {
                            meth_str.to_owned()
                        } else {
                            format!("{clean_recv}.{meth_str}")
                        };
                        let full_callee_slice = callee
                            .and_then(|cid| self.arena.get(cid))
                            .map(|cn| cn.span.slice().as_trimmed(src))
                            .filter(|s| !s.is_empty())
                            .unwrap_or(meth_str);

                        if matches!(
                            meth_str,
                            "Publish" | "PublishAsync" | "Send" | "SendAsync" | "Enqueue"
                        ) {
                            let mut uref = UnresolvedRef::new(
                                caller_id,
                                meth_str,
                                RelationshipKind::Publishes,
                            )
                            .with_line(line);
                            if !recv_str.is_empty() {
                                uref = uref.with_qualifier(recv_str);
                            }
                            self.pf.add_unresolved(uref);
                        }

                        if seen_calls.insert(meth_str) {
                            let mut uref =
                                UnresolvedRef::new(caller_id, meth_str, RelationshipKind::Calls)
                                    .with_line(line);
                            if !recv_str.is_empty() {
                                uref = uref.with_qualifier(recv_str);
                            }
                            self.pf.add_unresolved(uref);
                        }

                        collect_call_slices_uast(
                            self.arena,
                            *arguments,
                            &full_callee_owned,
                            meth_str,
                            caller_id,
                            src,
                            in_test,
                            env,
                            self.pf,
                        );
                        self.emit_call_arg_literals(
                            *arguments,
                            &full_callee_owned,
                            caller_id,
                            in_test,
                        );

                        if !in_test {
                            self.semantics.calls.push(CallSite {
                                receiver: recv_str,
                                method: meth_str,
                                full_callee: full_callee_slice,
                                args: call_args,
                                line,
                                col,
                                enclosing_id: caller_id.to_owned(),
                            });
                        }
                    }
                }
            }
            _ => {}
        }

        let mut kids = Vec::new();
        self.arena.visit_direct_children(node_id, |c| kids.push(c));
        for c in kids {
            self.walk_expr_for_calls(c, caller_id, enclosing_type, in_test, env, seen_calls);
        }
    }

    fn extract_uast_call_args(&self, arguments: NodeRange, env: &UastValueEnv) -> Vec<CallArg<'a>> {
        let src = self.ctx.source;
        let mut call_args = Vec::new();
        for &arg_id in self.arena.children_of(arguments) {
            let Some(arg_node) = self.arena.get(arg_id) else {
                continue;
            };
            let expr_id = match &arg_node.payload {
                NodePayload::Argument {
                    expression: Some(e),
                    ..
                } => *e,
                _ => arg_id,
            };
            let expr_node = self
                .find_literal_node(expr_id)
                .and_then(|lid| self.arena.get(lid))
                .or_else(|| self.arena.get(expr_id));
            let Some(expr_node) = expr_node else {
                continue;
            };
            let mut raw = arg_node.span.slice().as_trimmed(src);
            if raw.is_empty() {
                raw = match &expr_node.payload {
                    NodePayload::LiteralExpression { value, .. } => {
                        self.arena.slice_trimmed(*value, src)
                    }
                    NodePayload::IdentifierExpression { name, .. } => {
                        self.arena.slice_trimmed(*name, src)
                    }
                    _ => raw,
                };
            }
            let mut string_value: Option<String> = None;
            let mut is_numeric = false;
            match &expr_node.payload {
                NodePayload::LiteralExpression { kind, value } => match kind {
                    LiteralSyntaxKind::String
                    | LiteralSyntaxKind::RawString
                    | LiteralSyntaxKind::Char => {
                        string_value = Some(
                            unquote_uast_literal(self.arena.slice_trimmed(*value, src)).to_owned(),
                        );
                    }
                    LiteralSyntaxKind::Integer | LiteralSyntaxKind::Float => {
                        is_numeric = true;
                    }
                    _ => {}
                },
                NodePayload::InterpolatedStringExpression { .. } => {
                    string_value = Some(
                        env.resolve_string(self.arena, expr_id, src)
                            .unwrap_or_else(|| {
                                unquote_uast_literal(expr_node.span.slice().as_trimmed(src))
                                    .to_owned()
                            }),
                    );
                }
                _ => {
                    if let Some(resolved) = env.resolve_string(self.arena, expr_id, src) {
                        string_value = Some(resolved);
                    }
                }
            }
            if call_args.len() < MAX_CALL_SITE_ARGS {
                call_args.push(CallArg {
                    raw,
                    string_value,
                    is_numeric,
                });
            }
        }
        call_args
    }

    fn emit_call_arg_literals(
        &mut self,
        arguments: NodeRange,
        full_callee: &str,
        caller_id: &str,
        in_test: bool,
    ) {
        if in_test {
            return;
        }
        let src = self.ctx.source;
        for (arg_idx, &arg_id) in self.arena.children_of(arguments).iter().enumerate() {
            let Some(arg_node) = self.arena.get(arg_id) else {
                continue;
            };
            let expr_id = match &arg_node.payload {
                NodePayload::Argument {
                    expression: Some(e),
                    ..
                } => *e,
                _ => arg_id,
            };
            let Some(lit_id) = self.find_string_literal_node(expr_id) else {
                continue;
            };
            let Some(lit_node) = self.arena.get(lit_id) else {
                continue;
            };
            let unq = match &lit_node.payload {
                NodePayload::LiteralExpression { value, .. } => {
                    unquote_uast_literal(self.arena.slice_trimmed(*value, src))
                }
                _ => unquote_uast_literal(lit_node.span.slice().as_trimmed(src)),
            };
            if unq.trim().is_empty() {
                continue;
            }
            let (ll, lc) = lit_node.span.start_pos_1based();
            let dedup = format!("{ll}:{lc}");
            if self.seen_lit_ids.insert(dedup) {
                emit_call_literal_node(
                    self.pf,
                    self.ctx.file_path,
                    caller_id,
                    full_callee,
                    unq,
                    false,
                    arg_idx,
                    ll,
                    lc,
                    false,
                    in_test,
                );
            }
        }
    }

    fn find_literal_node(&self, node_id: NodeId) -> Option<NodeId> {
        let node = self.arena.get(node_id)?;
        match &node.payload {
            NodePayload::LiteralExpression { .. }
            | NodePayload::InterpolatedStringExpression { .. } => Some(node_id),
            NodePayload::ParenthesizedExpression {
                expression: Some(inner),
            } => self.find_literal_node(*inner),
            NodePayload::SyntaxList { items, .. } => {
                let kids = self.arena.children_of(*items);
                if let Some(&first) = kids.first()
                    && self.arena.get(first).is_some_and(|n| {
                        matches!(
                            n.payload,
                            NodePayload::LiteralExpression { .. }
                                | NodePayload::InterpolatedStringExpression { .. }
                        )
                    })
                {
                    return Some(first);
                }
                if kids.len() == 1 {
                    self.find_literal_node(kids[0])
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn find_string_literal_node(&self, node_id: NodeId) -> Option<NodeId> {
        let lit_id = self.find_literal_node(node_id)?;
        let lit = self.arena.get(lit_id)?;
        match &lit.payload {
            NodePayload::LiteralExpression {
                kind:
                    LiteralSyntaxKind::String
                    | LiteralSyntaxKind::RawString
                    | LiteralSyntaxKind::Char,
                ..
            }
            | NodePayload::InterpolatedStringExpression { .. } => Some(lit_id),
            _ => None,
        }
    }

    fn find_constructor_type(&self, node_id: NodeId) -> Option<&'a str> {
        let node = self.arena.get(node_id)?;
        match &node.payload {
            NodePayload::CallExpression {
                kind: CallSyntaxKind::Constructor,
                method,
                ..
            } => {
                let m = self.arena.slice_trimmed(*method, self.ctx.source);
                (!m.is_empty()).then_some(m)
            }
            NodePayload::CallExpression {
                receiver, method, ..
            } => {
                let m = self.arena.slice_trimmed(*method, self.ctx.source);
                if m.is_empty() {
                    return None;
                }
                let recv = self.arena.slice_trimmed(*receiver, self.ctx.source);
                if recv.is_empty() {
                    // Python/Kotlin/Go PascalCase constructor calls without `new`, e.g. `TableClient(...)`.
                    if m.bytes().next().is_some_and(|b| b.is_ascii_uppercase())
                        && m.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b':')
                    {
                        return Some(m);
                    }
                } else if matches!(m, "new" | "from_env" | "connect" | "open" | "build")
                    && recv.bytes().all(|b| {
                        b.is_ascii_alphanumeric() || matches!(b, b'_' | b':' | b'.')
                    })
                    && recv
                        .rsplit(['.', ':'])
                        .next()
                        .and_then(|seg| seg.bytes().next())
                        .is_some_and(|b| b.is_ascii_uppercase())
                {
                    // Static factory on a type path, e.g. `reqwest::Client::new()`, `aws_sdk_s3::Client::new()`.
                    return Some(recv);
                }
                None
            }
            NodePayload::SyntaxList { items, .. } => {
                for &c in self.arena.children_of(*items) {
                    if let Some(t) = self.find_constructor_type(c) {
                        return Some(t);
                    }
                }
                None
            }
            _ => None,
        }
    }

    fn try_emit_sql_query(
        &mut self,
        cleaned: &str,
        line: u32,
        scope_id: &str,
        enclosing_type: Option<&str>,
    ) {
        if !crate::looks_like_sql(cleaned) {
            return;
        }
        let sql_ops = crate::extract_sql_table_ops(cleaned);
        if sql_ops.is_empty() {
            return;
        }
        self.query_counter = self.query_counter.saturating_add(1);
        let q_key = match enclosing_type {
            Some(enc) => format!("{enc}:sql_{}", self.query_counter),
            None => format!("sql_{}", self.query_counter),
        };
        let q_id = ids::query_id(self.ctx.file_path, &q_key);
        let q_name = crate::classify_sql_query_name(cleaned);
        let preview = if cleaned.len() > 200 {
            &cleaned[..cleaned.floor_char_boundary(200)]
        } else {
            cleaned
        };
        let q_node = ExtractedNode::new(&q_id, NodeKind::Query, q_name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_line_range(line, line)
            .with_prop("line", line)
            .with_prop("sql_preview", preview)
            .with_prop("raw_sql", preview);
        self.pf.add_node(q_node);
        self.pf
            .add_edge(ExtractedEdge::new(scope_id, &q_id, RelationshipKind::QueriesDb));

        for op in sql_ops {
            let tbl_id = self.ensure_table_node(&op.table_name);
            self.pf
                .add_edge(ExtractedEdge::new(scope_id, &tbl_id, op.rel_kind));
            self.pf
                .add_edge(ExtractedEdge::new(&q_id, &tbl_id, op.rel_kind));
        }
    }

    fn collect_annotations(
        &mut self,
        range: NodeRange,
        owner_id: &str,
        target_id: &str,
        target_name: &'a str,
        is_type_level: bool,
        in_test: bool,
    ) -> Vec<String> {
        let src = self.ctx.source;
        let mut out = Vec::new();
        for &aid in self.arena.children_of(range) {
            let Some(anode) = self.arena.get(aid) else {
                continue;
            };
            if let NodePayload::Annotation { name, arguments } = &anode.payload {
                let aname = self.arena.slice_trimmed(*name, src);
                if aname.is_empty() {
                    continue;
                }
                out.push(aname.to_owned());
                if !in_test {
                    let (line, _) = anode.span.start_pos_1based();
                    let args = self.extract_uast_call_args(*arguments, self.env);
                    self.semantics.decorators.push(DecoratorSite {
                        name: aname,
                        args,
                        line,
                        owner_id: owner_id.to_owned(),
                        target_id: target_id.to_owned(),
                        target_name: target_name.to_owned(),
                        class_route_prefix: String::new(),
                        is_type_level,
                    });
                }
            }
        }
        out
    }

    fn type_ref_name(&self, node_id: NodeId) -> Option<&'a str> {
        let node = self.arena.get(node_id)?;
        let src = self.ctx.source;
        match &node.payload {
            NodePayload::TypeReference { name, .. } => {
                let n = self.arena.slice_trimmed(*name, src);
                if n.is_empty() { None } else { Some(n) }
            }
            _ => {
                let raw = node.span.slice().as_trimmed(src);
                if raw.is_empty() { None } else { Some(raw) }
            }
        }
    }

    fn has_test_annotation(&self, attrs: &[String]) -> bool {
        let profile = self.semantics_spec.semantic_profile();
        attrs.iter().any(|raw| profile.is_test_annotation(raw))
    }
}

fn strip_generic_args(raw: &str) -> &str {
    match raw.find('<') {
        Some(idx) => raw[..idx].trim(),
        None => raw.trim(),
    }
}

fn last_segment(raw: &str) -> &str {
    raw.rsplit('.').next().unwrap_or(raw).trim()
}

fn collect_variable_decls(arena: &UastArena, node_id: NodeId, out: &mut Vec<NodeId>) {
    let Some(node) = arena.get(node_id) else {
        return;
    };
    if matches!(node.payload, NodePayload::VariableDeclaration { .. }) {
        out.push(node_id);
        return;
    }
    let mut kids = Vec::new();
    arena.visit_direct_children(node_id, |c| kids.push(c));
    for c in kids {
        collect_variable_decls(arena, c, out);
    }
}

fn count_string_literals_uast(arena: &UastArena, node_id: NodeId) -> u32 {
    let Some(node) = arena.get(node_id) else {
        return 0;
    };
    let mut count = u32::from(matches!(
        node.payload,
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String | LiteralSyntaxKind::RawString,
            ..
        }
    ));
    let mut kids = Vec::new();
    arena.visit_direct_children(node_id, |c| kids.push(c));
    for c in kids {
        count = count.saturating_add(count_string_literals_uast(arena, c));
    }
    count
}

fn emit_type_ref_uses(pf: &mut ParsedFile, owner_id: &str, raw_type_text: &str, line: u32) {
    let bytes = raw_type_text.as_bytes();
    let mut i = 0usize;
    let mut seen_local: Vec<&str> = Vec::new();
    while i < bytes.len() {
        while i < bytes.len() && !(bytes[i].is_ascii_alphabetic() || bytes[i] == b'_') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let start = i;
        while i < bytes.len()
            && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.')
        {
            i += 1;
        }
        let token = raw_type_text[start..i].trim_end_matches('.');
        if token.len() <= 1 || is_builtin_type_keyword(token) {
            continue;
        }
        if !seen_local.contains(&token) {
            seen_local.push(token);
            pf.add_unresolved(
                UnresolvedRef::new(owner_id, token, RelationshipKind::UsesType).with_line(line),
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_type_extracted_node(
    type_id: &str,
    name: &str,
    file_path: &str,
    lang: &str,
    full_symbol: &str,
    visibility: &str,
    span_info: (u32, u32, u32, u32, u32),
    type_kind_str: &str,
    type_is_test: bool,
    modifiers: SyntaxModifiers,
    ns: Option<&str>,
    attrs: Vec<String>,
) -> ExtractedNode {
    let (start_line, end_line, start_col, end_col, loc) = span_info;
    let mut node = ExtractedNode::new(type_id, NodeKind::Type, name)
        .with_path(file_path)
        .with_file_path(file_path)
        .with_language(lang)
        .with_symbol(full_symbol)
        .with_visibility(visibility)
        .with_line_range(start_line, end_line)
        .with_prop("start_col", start_col)
        .with_prop("end_col", end_col)
        .with_prop("line_start", start_line)
        .with_prop("line_end", end_line)
        .with_prop("loc", loc);
    node.set_prop("type_kind", type_kind_str);
    node.set_prop("is_test", type_is_test);
    attach_type_modifier_flags(&mut node, modifiers, ns, attrs);
    node
}

fn attach_type_modifier_flags(
    node: &mut ExtractedNode,
    modifiers: SyntaxModifiers,
    ns: Option<&str>,
    attrs: Vec<String>,
) {
    node.set_prop("is_static", modifiers.contains(SyntaxModifiers::STATIC));
    node.set_prop("is_abstract", modifiers.contains(SyntaxModifiers::ABSTRACT));
    node.set_prop("is_sealed", modifiers.contains(SyntaxModifiers::SEALED));
    node.set_prop("is_partial", modifiers.contains(SyntaxModifiers::PARTIAL));
    if let Some(ns_str) = ns {
        node.set_prop("namespace", ns_str);
    }
    if !attrs.is_empty() {
        node.set_prop("attributes", attrs);
    }
}

#[allow(clippy::too_many_arguments)]
fn build_function_extracted_node(
    fn_id: &str,
    name: &str,
    file_path: &str,
    lang: &str,
    full_symbol: &str,
    visibility: &str,
    span_info: (u32, u32, u32, u32, u32),
    member_kind: &str,
    is_method: bool,
    fn_is_test: bool,
    is_async: bool,
    is_static: bool,
    is_extension: bool,
    metrics: &ce_uast::enricher::FunctionScopeMetrics,
    param_count: u32,
    attrs: Vec<String>,
    ns: Option<&str>,
) -> ExtractedNode {
    let (start_line, end_line, start_col, end_col, loc) = span_info;
    let mut node = ExtractedNode::new(fn_id, NodeKind::Function, name)
        .with_path(file_path)
        .with_file_path(file_path)
        .with_language(lang)
        .with_symbol(full_symbol)
        .with_visibility(visibility)
        .with_line_range(start_line, end_line)
        .with_complexity(metrics.cyclomatic_complexity.max(1))
        .with_prop("start_col", start_col)
        .with_prop("end_col", end_col)
        .with_prop("line_start", start_line)
        .with_prop("line_end", end_line)
        .with_prop("loc", loc);
    attach_function_role_and_flags(
        &mut node,
        member_kind,
        is_method,
        fn_is_test,
        is_async,
        is_static,
        is_extension,
        visibility == "public",
    );
    attach_function_metrics_and_attrs(&mut node, metrics, param_count, attrs, ns);
    node
}

#[allow(clippy::too_many_arguments)]
fn attach_function_role_and_flags(
    node: &mut ExtractedNode,
    member_kind: &str,
    is_method: bool,
    fn_is_test: bool,
    is_async: bool,
    is_static: bool,
    is_extension: bool,
    is_exported: bool,
) {
    node.set_prop("member_kind", member_kind);
    node.set_prop("is_method", is_method);
    node.set_prop("is_test", fn_is_test);
    node.set_prop("is_async", is_async);
    node.set_prop("is_static", is_static);
    node.set_prop("is_extension", is_extension);
    if is_exported {
        node.set_prop("is_exported", true);
    }
}

fn attach_function_metrics_and_attrs(
    node: &mut ExtractedNode,
    metrics: &ce_uast::enricher::FunctionScopeMetrics,
    param_count: u32,
    attrs: Vec<String>,
    ns: Option<&str>,
) {
    node.set_prop("has_empty_catch", metrics.has_empty_catch);
    node.set_prop("magic_number_count", metrics.magic_number_count);
    node.set_prop("parameter_count", param_count);
    apply_uast_scope_metrics(node, metrics);
    if !attrs.is_empty() {
        node.set_prop("attributes", attrs);
    }
    if let Some(ns_str) = ns {
        node.set_prop("namespace", ns_str);
    }
}

#[allow(clippy::too_many_arguments)]
fn build_member_extracted_node(
    mid: &str,
    name: &str,
    file_path: &str,
    lang: &str,
    qualified: &str,
    visibility: &str,
    span_info: (u32, u32, u32, u32, u32),
    member_kind: &str,
    var_type: String,
    init_text: String,
    is_const: bool,
    in_test: bool,
    is_static: bool,
    str_lit_count: Option<u32>,
) -> ExtractedNode {
    let (start_line, end_line, start_col, end_col, loc) = span_info;
    let mut node = ExtractedNode::new(mid, NodeKind::Member, name)
        .with_path(file_path)
        .with_file_path(file_path)
        .with_language(lang)
        .with_symbol(qualified)
        .with_visibility(visibility)
        .with_line_range(start_line, end_line)
        .with_prop("start_col", start_col)
        .with_prop("end_col", end_col)
        .with_prop("line_start", start_line)
        .with_prop("line_end", end_line)
        .with_prop("loc", loc);
    attach_member_semantic_props(
        &mut node,
        member_kind,
        var_type,
        init_text,
        is_const,
        in_test,
        is_static,
        str_lit_count,
    );
    node
}

#[allow(clippy::too_many_arguments)]
fn attach_member_semantic_props(
    node: &mut ExtractedNode,
    member_kind: &str,
    var_type: String,
    init_text: String,
    is_const: bool,
    in_test: bool,
    is_static: bool,
    str_lit_count: Option<u32>,
) {
    node.set_prop("member_kind", member_kind);
    node.set_prop("variable_type", var_type);
    node.set_prop("initializer_expression", init_text);
    node.set_prop("is_constant", is_const);
    node.set_prop("is_test", in_test);
    if is_static {
        node.set_prop("is_static", true);
    }
    if let Some(cnt) = str_lit_count.filter(|&c| c > 0) {
        node.set_prop("string_literal_count", cnt);
    }
}

#[inline]
fn resolve_function_member_kind(kind: FunctionSyntaxKind, has_owner: bool) -> &'static str {
    match kind {
        FunctionSyntaxKind::Constructor => "constructor",
        FunctionSyntaxKind::Method => "method",
        _ if has_owner => "method",
        _ => "function",
    }
}

#[inline]
fn is_builtin_type_keyword(tok: &str) -> bool {
    crate::lexicon::uast()
        .builtin_type_keywords
        .contains(tok)
}
