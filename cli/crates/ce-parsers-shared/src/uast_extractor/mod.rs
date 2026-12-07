//! Universal language-agnostic Layer 3 graph extractor operating directly on [`ce_uast::UastArena`].
//!
//! Mirrors C# `Layer3SyntacticAnalyzer` + `Layer3SemanticArgumentCollector`: every UAST-backed
//! language parser lowers CST -> `UastArena` (already 100% parity-verified against C#), and this
//! single engine emits `File`, `Type`, `Function`, `Member`, `Scope`, `CallLiteral`,
//! `FnParamSignal`, `CallSliceSignal`, `UnresolvedRef`, `var_bindings`, and Layer 4 `CallSite`s
//! identically across all languages.

pub mod arg_collector;
pub mod enricher;

pub use enricher::enrich_parsed_file_with_uast;

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::enricher::analyze_function_body_scopes_with_profile;
use ce_uast::{
    LiteralSyntaxKind, NodeId, NodePayload, NodeRange, SyntaxModifiers, TypeSyntaxKind, UastArena,
};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::ast_common::{emit_call_literal_node, emit_uast_scopes};
use crate::ids;
use crate::ir::{ExtractedEdge, ExtractedNode, FnParamSignal, ParsedFile, UnresolvedRef};
use crate::parser::{LanguageParser, ParseContext};
use crate::semantics::{CallArg, CallSite, DecoratorSite};

use arg_collector::{
    UastValueEnv, collect_assignment_slice_uast, collect_call_slices_uast, collect_flat_children,
    unquote_uast_literal,
};

const MAX_CALL_SITE_ARGS: usize = 6;

/// Complete output of the universal Layer 3 UAST pass, ready for Layer 4 declarative extensions.
pub struct UastExtractOutput<'a> {
    pub parsed: ParsedFile,
    pub imports: Vec<String>,
    pub calls: Vec<CallSite<'a>>,
    pub decorators: Vec<DecoratorSite<'a>>,
    pub is_test: bool,
}

/// Extracts all Layer 3 syntactic nodes, edges, unresolved references, parameter/call-slice
/// signals, and Layer 4 call/decorator sites from a file-level [`UastArena`].
pub fn extract_from_uast<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &ParseContext<'a>,
    parser: &dyn LanguageParser,
) -> UastExtractOutput<'a> {
    let lang = parser.name();
    let is_test = ctx.is_test_project || parser.is_test_file(ctx.file_path);
    let file_id = ctx.file_id();
    let mut pf =
        ParsedFile::new(ctx.file_path, lang).with_semantic_profile(parser.semantic_profile());

    let file_node = ExtractedNode::new(&file_id, NodeKind::File, ctx.file_name())
        .with_path(ctx.file_path)
        .with_file_path(ctx.file_path)
        .with_language(lang)
        .with_prop("is_test", is_test);
    pf.add_node(file_node);

    let env = UastValueEnv::build(arena, root, ctx.source);
    let mut extractor = UniversalUastExtractor {
        arena,
        ctx,
        parser,
        lang,
        file_id: &file_id,
        env: &env,
        pf: &mut pf,
        imports: Vec::new(),
        calls: Vec::new(),
        decorators: Vec::new(),
        seen_ids: FxHashSet::default(),
        seen_scope_ids: FxHashSet::default(),
        seen_lit_ids: FxHashSet::default(),
        local_types: FxHashMap::default(),
        namespace_stack: Vec::new(),
    };
    extractor.visit_container(root, &file_id, None, is_test);

    let imports = extractor.imports;
    let calls = extractor.calls;
    let decorators = extractor.decorators;
    UastExtractOutput {
        parsed: pf,
        imports,
        calls,
        decorators,
        is_test,
    }
}

struct UniversalUastExtractor<'a, 'b> {
    arena: &'b UastArena,
    ctx: &'b ParseContext<'a>,
    parser: &'b dyn LanguageParser,
    lang: &'static str,
    file_id: &'b str,
    env: &'b UastValueEnv,
    pf: &'b mut ParsedFile,
    imports: Vec<String>,
    calls: Vec<CallSite<'a>>,
    decorators: Vec<DecoratorSite<'a>>,
    seen_ids: FxHashSet<String>,
    seen_scope_ids: FxHashSet<String>,
    seen_lit_ids: FxHashSet<String>,
    local_types: FxHashMap<String, String>,
    namespace_stack: Vec<String>,
}

impl<'a, 'b> UniversalUastExtractor<'a, 'b> {
    fn unique_id(&mut self, base: String, line: u32) -> String {
        if self.seen_ids.insert(base.clone()) {
            base
        } else {
            let disamb = format!("{base}@{line}");
            self.seen_ids.insert(disamb.clone());
            disamb
        }
    }

    fn current_namespace(&self) -> Option<String> {
        if self.namespace_stack.is_empty() {
            None
        } else {
            Some(self.namespace_stack.join("."))
        }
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
            NodePayload::SyntaxList { items, .. } => {
                for &c in self.arena.children_of(*items) {
                    self.visit_container(c, parent_id, enclosing_type, in_test);
                }
            }
            NodePayload::NamespaceDeclaration { name, children, .. } => {
                let ns = name.as_trimmed(src);
                if !ns.is_empty() {
                    self.namespace_stack.push(ns.to_owned());
                }
                for &c in self.arena.children_of(*children) {
                    self.visit_container(c, parent_id, enclosing_type, in_test);
                }
                if !ns.is_empty() {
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
                let target = unquote_uast_literal(source.as_trimmed(src));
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
                    name.as_trimmed(src),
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
                let target = target_type.as_trimmed(src);
                let tr = trait_type.as_trimmed(src);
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
                name,
                receiver_type,
                modifiers,
                annotations,
                parameters,
                return_type,
                body,
                ..
            } => {
                self.handle_function_decl(
                    node,
                    name.as_trimmed(src),
                    receiver_type.as_trimmed(src),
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
                name,
                modifiers,
                type_ref,
                ..
            } => {
                self.handle_member_decl(
                    node,
                    name.as_trimmed(src),
                    *modifiers,
                    *type_ref,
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
                let vname = name.as_trimmed(src);
                if !vname.is_empty() {
                    if let Some(tr_id) = type_ref
                        && let Some(ty_name) = self.type_ref_name(*tr_id)
                    {
                        self.pf.add_var_binding(vname, ty_name);
                    }
                    if enclosing_type.is_none() {
                        self.handle_member_decl(
                            node,
                            vname,
                            *modifiers,
                            *type_ref,
                            parent_id,
                            None,
                            in_test,
                        );
                    }
                    if let Some(init_id) = initializer {
                        self.walk_expr_for_calls(*init_id, parent_id, in_test);
                    }
                }
            }
            _ => {
                self.walk_expr_for_calls(node_id, parent_id, in_test);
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
        let (start_line, end_line) = node.span.line_range_1based();
        let qualified = match enclosing_type {
            Some(enc) => format!("{enc}.{name}"),
            None => name.to_owned(),
        };
        let type_id = self.unique_id(ids::type_id(self.ctx.file_path, &qualified), start_line);
        let type_kind_str = kind.as_type_kind_str();
        let attrs = self.collect_annotations(annotations, &type_id, name);
        let type_is_test = in_test || self.has_test_annotation(&attrs);

        let mut extracted = ExtractedNode::new(&type_id, NodeKind::Type, name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language(self.lang)
            .with_symbol(&qualified)
            .with_visibility(modifiers.visibility_str("internal"))
            .with_line_range(start_line, end_line)
            .with_prop("type_kind", type_kind_str)
            .with_prop("is_test", type_is_test);
        if let Some(ns) = self.current_namespace() {
            extracted.set_prop("namespace", ns);
        }
        if !attrs.is_empty() {
            extracted.set_prop("attributes", attrs);
        }
        self.pf.add_node(extracted);
        self.pf
            .add_edge(ExtractedEdge::new(parent_id, &type_id, RelationshipKind::Contains));
        self.local_types
            .entry(name.to_owned())
            .or_insert_with(|| type_id.clone());

        for &bt_id in self.arena.children_of(base_types) {
            if let Some(bt_node) = self.arena.get(bt_id)
                && let NodePayload::BaseTypeClause {
                    type_ref,
                    is_interface,
                } = &bt_node.payload
                && let Some(base_name) = self.type_ref_name(*type_ref)
            {
                let rel = if *is_interface {
                    RelationshipKind::Implements
                } else {
                    RelationshipKind::InheritsFrom
                };
                self.pf.add_unresolved(
                    UnresolvedRef::new(&type_id, base_name, rel).with_line(start_line),
                );
            }
        }

        for &m in self.arena.children_of(members) {
            self.visit_container(m, &type_id, Some(&qualified), type_is_test);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_function_decl(
        &mut self,
        node: &ce_uast::UastNode,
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
        if name.is_empty() {
            return;
        }
        let src = self.ctx.source;
        let (start_line, end_line) = node.span.line_range_1based();
        let owner_type = if !receiver_type.is_empty() {
            Some(receiver_type)
        } else {
            enclosing_type
        };
        let qualified = match owner_type {
            Some(enc) => format!("{enc}.{name}"),
            None => name.to_owned(),
        };
        let fn_id = self.unique_id(ids::function_id(self.ctx.file_path, &qualified), start_line);
        let attrs = self.collect_annotations(annotations, &fn_id, name);
        let fn_is_test = in_test || self.has_test_annotation(&attrs);

        let scope_res = body.map(|b| {
            analyze_function_body_scopes_with_profile(
                self.arena,
                b,
                src,
                self.parser.scope_profile(),
            )
        });
        let metrics = scope_res.as_ref().map(|r| r.metrics).unwrap_or_default();
        let mut flat_params = Vec::new();
        collect_flat_children(self.arena, parameters, src, &mut flat_params);
        if flat_params.is_empty()
            && let Some(body_id) = body
            && let Some(bn) = self.arena.get(body_id)
            && let NodePayload::SyntaxList { items, .. } = &bn.payload
        {
            collect_flat_children(self.arena, *items, src, &mut flat_params);
        }
        let param_nodes: Vec<NodeId> = flat_params
            .into_iter()
            .filter(|&pid| {
                self.arena
                    .get(pid)
                    .is_some_and(|n| matches!(n.payload, NodePayload::ParameterDeclaration { .. }))
            })
            .collect();

        let extracted = build_extracted_fn_node(
            &fn_id,
            name,
            &qualified,
            self.ctx.file_path,
            self.lang,
            modifiers,
            start_line,
            end_line,
            owner_type.is_some(),
            param_nodes.len() as u32,
            &metrics,
            fn_is_test,
            attrs,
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
        let parent_rel = if owner_type.is_some() && effective_parent != self.file_id {
            RelationshipKind::HasMethod
        } else {
            RelationshipKind::Contains
        };
        self.pf
            .add_edge(ExtractedEdge::new(effective_parent, &fn_id, parent_rel));

        // Emit FnParamSignal + var_bindings + UsesType for parameters
        for (idx, &p_id) in param_nodes.iter().enumerate() {
            if let Some(p_node) = self.arena.get(p_id)
                && let NodePayload::ParameterDeclaration { name, type_ref, .. } = &p_node.payload
            {
                let pname = name.as_trimmed(src);
                let ptype = type_ref.and_then(|tr| self.type_ref_name(tr)).unwrap_or("");
                if !pname.is_empty() && !ptype.is_empty() {
                    self.pf.add_var_binding(pname, ptype);
                    self.pf.add_unresolved(
                        UnresolvedRef::new(&fn_id, ptype, RelationshipKind::UsesType)
                            .with_line(start_line),
                    );
                }
                if !fn_is_test && !pname.is_empty() && pname != "_" {
                    let (pline, _) = p_node.span.start_pos_1based();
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
            self.pf.add_unresolved(
                UnresolvedRef::new(&fn_id, rt_name, RelationshipKind::UsesType)
                    .with_line(start_line),
            );
        }

        if !fn_is_test
            && let Some(ref sr) = scope_res
        {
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
            self.walk_expr_for_calls(body_id, &fn_id, fn_is_test);
        }
        // In file-level UAST, some languages store parameters/body inside `parameters` SyntaxList
        // when `body` is None; walk any non-parameter children as body statements.
        if body.is_none() {
            for &cid in self.arena.children_of(parameters) {
                if self.arena.get(cid).is_some_and(|n| {
                    !matches!(n.payload, NodePayload::ParameterDeclaration { .. })
                }) {
                    self.walk_expr_for_calls(cid, &fn_id, fn_is_test);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_member_decl(
        &mut self,
        node: &ce_uast::UastNode,
        name: &'a str,
        modifiers: SyntaxModifiers,
        type_ref: Option<NodeId>,
        parent_id: &str,
        enclosing_type: Option<&str>,
        in_test: bool,
    ) {
        if name.is_empty() {
            return;
        }
        let (start_line, end_line) = node.span.line_range_1based();
        let qualified = match enclosing_type {
            Some(enc) => format!("{enc}.{name}"),
            None => name.to_owned(),
        };
        let mid = self.unique_id(ids::member_id(self.ctx.file_path, &qualified), start_line);
        let mut extracted = ExtractedNode::new(&mid, NodeKind::Member, name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language(self.lang)
            .with_symbol(&qualified)
            .with_visibility(modifiers.visibility_str("internal"))
            .with_line_range(start_line, end_line)
            .with_prop("is_test", in_test);
        if let Some(tr_id) = type_ref
            && let Some(ty_name) = self.type_ref_name(tr_id)
        {
            extracted.set_prop("field_type", ty_name);
            self.pf.add_var_binding(name, ty_name);
            self.pf.add_unresolved(
                UnresolvedRef::new(&mid, ty_name, RelationshipKind::OfType).with_line(start_line),
            );
        }
        self.pf.add_node(extracted);
        let rel = if enclosing_type.is_some() && parent_id != self.file_id {
            RelationshipKind::HasMember
        } else {
            RelationshipKind::Contains
        };
        self.pf.add_edge(ExtractedEdge::new(parent_id, &mid, rel));
    }

    fn walk_expr_for_calls(&mut self, node_id: NodeId, caller_id: &str, in_test: bool) {
        let Some(node) = self.arena.get(node_id) else {
            return;
        };
        let src = self.ctx.source;
        match &node.payload {
            NodePayload::TypeDeclaration { .. } | NodePayload::FunctionDeclaration { .. } => {
                // Nested named declarations are walked via `visit_container`.
                self.visit_container(node_id, caller_id, None, in_test);
                return;
            }
            NodePayload::VariableDeclaration { name, type_ref, .. } => {
                let vname = name.as_trimmed(src);
                if !vname.is_empty()
                    && let Some(tr_id) = type_ref
                    && let Some(ty_name) = self.type_ref_name(*tr_id)
                {
                    self.pf.add_var_binding(vname, ty_name);
                }
            }
            NodePayload::AssignmentExpression {
                left: Some(l),
                right: Some(r),
                ..
            } => {
                collect_assignment_slice_uast(
                    self.arena, *l, *r, caller_id, src, in_test, self.env, self.pf,
                );
            }
            NodePayload::SyntaxList { items, .. } => {
                let slice = self.arena.children_of(*items);
                if slice.len() == 2 {
                    let raw = node.span.slice().as_trimmed(src);
                    if raw.contains(" = ") {
                        collect_assignment_slice_uast(
                            self.arena, slice[0], slice[1], caller_id, src, in_test, self.env,
                            self.pf,
                        );
                    }
                }
            }
            NodePayload::CallExpression {
                receiver,
                method,
                arguments,
                ..
            } => {
                let recv_str = receiver.as_trimmed(src);
                let meth_str = method.as_trimmed(src);
                let (line, col) = node.span.start_pos_1based();
                let full_callee_owned = if recv_str.is_empty() {
                    meth_str.to_owned()
                } else if meth_str.is_empty() {
                    recv_str.to_owned()
                } else {
                    format!("{recv_str}.{meth_str}")
                };

                if !meth_str.is_empty() {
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
                    self.env,
                    self.pf,
                );

                // Emit string CallLiterals + build CallSite for Layer 4 declarative extensions.
                let mut call_args = Vec::new();
                for (arg_idx, &arg_id) in self.arena.children_of(*arguments).iter().enumerate() {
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
                    let Some(expr_node) = self.arena.get(expr_id) else {
                        continue;
                    };
                    let raw = expr_node.span.slice().as_trimmed(src);
                    let mut string_value: Option<String> = None;
                    let mut is_numeric = false;
                    if let NodePayload::LiteralExpression { kind, value } = &expr_node.payload {
                        match kind {
                            LiteralSyntaxKind::String | LiteralSyntaxKind::Char => {
                                let unq = unquote_uast_literal(value.as_trimmed(src));
                                if !in_test && !unq.trim().is_empty() {
                                    let (ll, lc) = expr_node.span.start_pos_1based();
                                    let dedup = format!("{ll}:{lc}");
                                    if self.seen_lit_ids.insert(dedup) {
                                        emit_call_literal_node(
                                            self.pf,
                                            self.ctx.file_path,
                                            caller_id,
                                            &full_callee_owned,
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
                                string_value = Some(unq.to_owned());
                            }
                            LiteralSyntaxKind::Integer | LiteralSyntaxKind::Float => {
                                is_numeric = true;
                            }
                            _ => {}
                        }
                    } else if let Some(resolved) = self.env.resolve_string(self.arena, expr_id, src)
                    {
                        string_value = Some(resolved);
                    }
                    if call_args.len() < MAX_CALL_SITE_ARGS {
                        call_args.push(CallArg {
                            raw,
                            string_value,
                            is_numeric,
                        });
                    }
                }

                if !meth_str.is_empty() {
                    let full_callee_slice = node.span.slice().as_trimmed(src);
                    self.calls.push(CallSite {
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
            _ => {}
        }

        let mut kids = Vec::new();
        self.arena.visit_direct_children(node_id, |c| kids.push(c));
        for c in kids {
            self.walk_expr_for_calls(c, caller_id, in_test);
        }
    }

    fn collect_annotations(
        &mut self,
        range: NodeRange,
        target_id: &str,
        target_name: &'a str,
    ) -> Vec<String> {
        let src = self.ctx.source;
        let mut out = Vec::new();
        for &aid in self.arena.children_of(range) {
            let Some(anode) = self.arena.get(aid) else {
                continue;
            };
            if let NodePayload::Annotation { name, arguments } = &anode.payload {
                let aname = name.as_trimmed(src);
                if aname.is_empty() {
                    continue;
                }
                out.push(aname.to_owned());
                let (line, _) = anode.span.start_pos_1based();
                let mut args = Vec::new();
                for &arg_id in self.arena.children_of(*arguments) {
                    if let Some(arg_n) = self.arena.get(arg_id) {
                        let raw = arg_n.span.slice().as_trimmed(src);
                        let txt = unquote_uast_literal(raw);
                        if !raw.is_empty() {
                            args.push(CallArg {
                                raw,
                                string_value: if txt.is_empty() {
                                    None
                                } else {
                                    Some(txt.to_owned())
                                },
                                is_numeric: false,
                            });
                        }
                    }
                }
                self.decorators.push(DecoratorSite {
                    name: aname,
                    args,
                    line,
                    target_id: target_id.to_owned(),
                    target_name: target_name.to_owned(),
                    class_route_prefix: String::new(),
                    ..Default::default()
                });
            }
        }
        out
    }

    fn type_ref_name(&self, node_id: NodeId) -> Option<&'a str> {
        let node = self.arena.get(node_id)?;
        let src = self.ctx.source;
        match &node.payload {
            NodePayload::TypeReference { name, .. } => {
                let n = name.as_trimmed(src);
                if n.is_empty() { None } else { Some(n) }
            }
            _ => {
                let raw = node.span.slice().as_trimmed(src);
                if raw.is_empty() { None } else { Some(raw) }
            }
        }
    }
    fn has_test_annotation(&self, attrs: &[String]) -> bool {
        let profile = self.parser.semantic_profile();
        attrs.iter().any(|raw| profile.is_test_annotation(raw))
    }
}

const FN_PROP_IS_METHOD: &str = "is_method";
const FN_PROP_IS_ASYNC: &str = "is_async";
const FN_PROP_IS_STATIC: &str = "is_static";
const FN_PROP_PARAM_COUNT: &str = "parameter_count";
const FN_PROP_EMPTY_CATCH: &str = "has_empty_catch";
const FN_PROP_MAGIC_COUNT: &str = "magic_number_count";
const FN_PROP_IS_TEST: &str = "is_test";
const FN_PROP_STR_COUNT: &str = "string_literal_count";
const FN_PROP_STR_ARMS: &str = "string_match_arms";
const FN_PROP_ATTRS: &str = "attributes";

#[allow(clippy::too_many_arguments)]
fn build_extracted_fn_node(
    fn_id: &str,
    name: &str,
    qualified: &str,
    file_path: &str,
    lang: &str,
    modifiers: SyntaxModifiers,
    start_line: u32,
    end_line: u32,
    is_method: bool,
    param_count: u32,
    metrics: &ce_uast::enricher::FunctionScopeMetrics,
    fn_is_test: bool,
    attrs: Vec<String>,
) -> ExtractedNode {
    let mut extracted = ExtractedNode::new(fn_id, NodeKind::Function, name)
        .with_path(file_path)
        .with_file_path(file_path)
        .with_language(lang)
        .with_symbol(qualified)
        .with_visibility(modifiers.visibility_str("internal"))
        .with_line_range(start_line, end_line)
        .with_complexity(metrics.cyclomatic_complexity.max(1))
        .with_prop(FN_PROP_IS_METHOD, is_method)
        .with_prop(FN_PROP_IS_ASYNC, modifiers.contains(SyntaxModifiers::ASYNC))
        .with_prop(FN_PROP_IS_STATIC, modifiers.contains(SyntaxModifiers::STATIC))
        .with_prop(FN_PROP_PARAM_COUNT, param_count)
        .with_prop(FN_PROP_EMPTY_CATCH, metrics.has_empty_catch)
        .with_prop(FN_PROP_MAGIC_COUNT, metrics.magic_number_count)
        .with_prop(FN_PROP_IS_TEST, fn_is_test);
    if metrics.string_literal_count > 0 {
        extracted.set_prop(FN_PROP_STR_COUNT, metrics.string_literal_count);
    }
    if metrics.string_match_arms > 0 {
        extracted.set_prop(FN_PROP_STR_ARMS, metrics.string_match_arms);
    }
    if !attrs.is_empty() {
        extracted.set_prop(FN_PROP_ATTRS, attrs);
    }
    extracted
}
