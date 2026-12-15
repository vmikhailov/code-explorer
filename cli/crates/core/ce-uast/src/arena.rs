//! Flat arena allocator for UAST nodes with pre-indexed declaration/call lists.

use crate::kinds::SyntaxListKind;
use crate::node::{NodePayload, UastNode};
use crate::span::{NodeId, NodeRange, SourceSlice, TextSpan};

/// Contiguous arena holding an entire parsed file's (or project manifest's) UAST.
///
/// Designed for reuse across files on a worker thread via [`UastArena::clear`], keeping
/// allocations near zero and AST traversal cache-local. Synthesized strings (such as
/// unescaped manifest values or inferred project names) are interned lazily into
/// `strings` and addressed via high-bit-tagged [`SourceSlice`] (allocating 0 bytes for
/// regular code files).
#[derive(Debug, Default)]
pub struct UastArena {
    pub nodes: Vec<UastNode>,
    pub children: Vec<NodeId>,
    pub strings: String,
    pub root: Option<NodeId>,
    pub all_types: Vec<NodeId>,
    pub all_functions: Vec<NodeId>,
    pub all_calls: Vec<NodeId>,
    pub all_imports: Vec<NodeId>,
    pub all_lambdas: Vec<NodeId>,
    pub syntax_errors: Vec<(u32, u32, String)>,
}

impl UastArena {
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_capacity(nodes: usize) -> Self {
        Self {
            nodes: Vec::with_capacity(nodes),
            children: Vec::with_capacity(nodes),
            strings: String::new(),
            root: None,
            all_types: Vec::with_capacity(16),
            all_functions: Vec::with_capacity(64),
            all_calls: Vec::with_capacity(128),
            all_imports: Vec::with_capacity(32),
            all_lambdas: Vec::with_capacity(32),
            syntax_errors: Vec::new(),
        }
    }

    pub fn clear(&mut self) {
        self.nodes.clear();
        self.children.clear();
        self.strings.clear();
        self.root = None;
        self.all_types.clear();
        self.all_functions.clear();
        self.all_calls.clear();
        self.all_imports.clear();
        self.all_lambdas.clear();
        self.syntax_errors.clear();
    }

    /// Interns a synthesized string into the arena's lazy string pool and returns a
    /// high-bit-tagged [`SourceSlice`].
    #[inline]
    pub fn intern_str(&mut self, s: &str) -> SourceSlice {
        if s.is_empty() {
            return SourceSlice::EMPTY;
        }
        let offset = self.strings.len();
        self.strings.push_str(s);
        SourceSlice::new_pooled(offset, s.len())
    }

    /// Resolves any [`SourceSlice`] (whether zero-copy into `source` or interned in `self.strings`).
    #[inline]
    pub fn slice_str<'a>(&'a self, slice: SourceSlice, source: &'a str) -> &'a str {
        slice.as_str_with_pool(source, &self.strings)
    }

    /// Resolves and trims any [`SourceSlice`].
    #[inline]
    pub fn slice_trimmed<'a>(&'a self, slice: SourceSlice, source: &'a str) -> &'a str {
        slice.as_trimmed_with_pool(source, &self.strings)
    }

    #[inline]
    pub fn alloc(&mut self, span: TextSpan, payload: NodePayload) -> NodeId {
        let id = NodeId(self.nodes.len() as u32);
        match &payload {
            NodePayload::TypeDeclaration { .. } => self.all_types.push(id),
            NodePayload::FunctionDeclaration { .. } => self.all_functions.push(id),
            NodePayload::CallExpression { .. } => self.all_calls.push(id),
            NodePayload::ImportDeclaration { .. } => self.all_imports.push(id),
            NodePayload::LambdaExpression { .. } => self.all_lambdas.push(id),
            _ => {}
        }
        self.nodes.push(UastNode {
            span,
            parent: None,
            payload,
        });
        id
    }

    #[inline]
    pub fn push_children(&mut self, ids: &[NodeId]) -> NodeRange {
        if ids.is_empty() {
            return NodeRange::EMPTY;
        }
        let start = self.children.len() as u32;
        self.children.extend_from_slice(ids);
        NodeRange {
            start,
            len: ids.len() as u32,
        }
    }

    #[inline]
    pub fn set_parent(&mut self, child: NodeId, parent: NodeId) {
        if let Some(n) = self.nodes.get_mut(child.index()) {
            n.parent = Some(parent);
        }
    }

    #[inline]
    pub fn set_parents(&mut self, range: NodeRange, parent: NodeId) {
        let s = range.start as usize;
        let e = s + range.len as usize;
        for idx in s..e {
            let cid = self.children[idx];
            if let Some(n) = self.nodes.get_mut(cid.index()) {
                n.parent = Some(parent);
            }
        }
    }

    #[inline]
    pub fn get(&self, id: NodeId) -> Option<&UastNode> {
        self.nodes.get(id.index())
    }

    #[inline]
    pub fn children_of(&self, range: NodeRange) -> &[NodeId] {
        if range.is_empty() {
            return &[];
        }
        let s = range.start as usize;
        let e = s + range.len as usize;
        self.children.get(s..e).unwrap_or(&[])
    }

    /// Visits immediate child `NodeId`s of any UAST node in deterministic structural order.
    pub fn visit_direct_children<F: FnMut(NodeId)>(&self, id: NodeId, mut f: F) {
        let Some(node) = self.get(id) else {
            return;
        };
        match &node.payload {
            NodePayload::Document { children }
            | NodePayload::NamespaceDeclaration { children, .. }
            | NodePayload::Pattern { children, .. } => {
                for &c in self.children_of(*children) {
                    f(c);
                }
            }
            NodePayload::ImportDeclaration { specifiers, .. } => {
                for &c in self.children_of(*specifiers) {
                    f(c);
                }
            }
            NodePayload::TypeDeclaration {
                annotations,
                base_types,
                members,
                ..
            } => {
                for &c in self.children_of(*annotations) {
                    f(c);
                }
                for &c in self.children_of(*base_types) {
                    f(c);
                }
                for &c in self.children_of(*members) {
                    f(c);
                }
            }
            NodePayload::ImplDeclaration {
                annotations,
                members,
                ..
            } => {
                for &c in self.children_of(*annotations) {
                    f(c);
                }
                for &c in self.children_of(*members) {
                    f(c);
                }
            }
            NodePayload::FunctionDeclaration {
                annotations,
                parameters,
                return_type,
                body,
                ..
            } => {
                for &c in self.children_of(*annotations) {
                    f(c);
                }
                for &c in self.children_of(*parameters) {
                    f(c);
                }
                if let Some(rt) = return_type {
                    f(*rt);
                }
                if let Some(b) = body {
                    f(*b);
                }
            }
            NodePayload::ParameterDeclaration {
                type_ref,
                default_value,
                pattern,
                annotations,
                ..
            } => {
                for &c in self.children_of(*annotations) {
                    f(c);
                }
                if let Some(t) = type_ref {
                    f(*t);
                }
                if let Some(p) = pattern {
                    f(*p);
                }
                if let Some(d) = default_value {
                    f(*d);
                }
            }
            NodePayload::MemberDeclaration {
                type_ref,
                initializer,
                annotations,
                ..
            } => {
                for &c in self.children_of(*annotations) {
                    f(c);
                }
                if let Some(t) = type_ref {
                    f(*t);
                }
                if let Some(i) = initializer {
                    f(*i);
                }
            }
            NodePayload::VariableDeclaration {
                type_ref,
                initializer,
                ..
            } => {
                if let Some(t) = type_ref {
                    f(*t);
                }
                if let Some(i) = initializer {
                    f(*i);
                }
            }
            NodePayload::Annotation { arguments, .. } => {
                for &c in self.children_of(*arguments) {
                    f(c);
                }
            }
            NodePayload::BaseTypeClause { type_ref, .. } => f(*type_ref),
            NodePayload::TypeReference { type_args, .. } => {
                for &c in self.children_of(*type_args) {
                    f(c);
                }
            }
            NodePayload::BlockStatement { statements, .. } => {
                for &c in self.children_of(*statements) {
                    f(c);
                }
            }
            NodePayload::ControlFlowStatement {
                condition,
                body,
                else_branch,
                catches,
                finally_block,
                children,
                ..
            } => {
                if let Some(c) = condition {
                    f(*c);
                }
                if let Some(b) = body {
                    f(*b);
                }
                if let Some(e) = else_branch {
                    f(*e);
                }
                for &c in self.children_of(*catches) {
                    f(c);
                }
                if let Some(fb) = finally_block {
                    f(*fb);
                }
                for &c in self.children_of(*children) {
                    f(c);
                }
            }
            NodePayload::CatchClause { body, .. } => {
                if let Some(b) = body {
                    f(*b);
                }
            }
            NodePayload::ReturnStatement { expression }
            | NodePayload::Argument { expression, .. }
            | NodePayload::ParenthesizedExpression { expression } => {
                if let Some(e) = expression {
                    f(*e);
                }
            }
            NodePayload::InterpolatedStringExpression { parts } => {
                for &c in self.children_of(*parts) {
                    f(c);
                }
            }
            NodePayload::MemberAccessExpression { object, .. } => {
                if let Some(o) = object {
                    f(*o);
                }
            }
            NodePayload::IndexExpression { object, index } => {
                if let Some(o) = object {
                    f(*o);
                }
                if let Some(i) = index {
                    f(*i);
                }
            }
            NodePayload::CallExpression {
                callee, arguments, ..
            } => {
                if let Some(c) = callee {
                    f(*c);
                }
                for &a in self.children_of(*arguments) {
                    f(a);
                }
            }
            NodePayload::BinaryExpression { left, right, .. }
            | NodePayload::AssignmentExpression { left, right, .. } => {
                if let Some(l) = left {
                    f(*l);
                }
                if let Some(r) = right {
                    f(*r);
                }
            }
            NodePayload::UnaryExpression { operand, .. } => {
                if let Some(o) = operand {
                    f(*o);
                }
            }
            NodePayload::ConditionalExpression {
                condition,
                consequence,
                alternative,
            } => {
                if let Some(c) = condition {
                    f(*c);
                }
                if let Some(t) = consequence {
                    f(*t);
                }
                if let Some(e) = alternative {
                    f(*e);
                }
            }
            NodePayload::CollectionExpression { elements, .. } => {
                for &e in self.children_of(*elements) {
                    f(e);
                }
            }
            NodePayload::LambdaExpression {
                parameters, body, ..
            } => {
                for &p in self.children_of(*parameters) {
                    f(p);
                }
                if let Some(b) = body {
                    f(*b);
                }
            }
            NodePayload::KeyValueExpression { value, .. } => {
                if let Some(v) = value {
                    f(*v);
                }
            }
            NodePayload::TypeCastExpression {
                expression,
                target_type,
            } => {
                if let Some(e) = expression {
                    f(*e);
                }
                if let Some(t) = target_type {
                    f(*t);
                }
            }
            NodePayload::UiElement {
                attributes,
                children,
                ..
            } => {
                for &a in self.children_of(*attributes) {
                    f(a);
                }
                for &c in self.children_of(*children) {
                    f(c);
                }
            }
            NodePayload::SyntaxList { items, .. } => {
                for &i in self.children_of(*items) {
                    f(i);
                }
            }
            NodePayload::EffectBlock { body, .. } => {
                if let Some(b) = body {
                    f(*b);
                }
            }
            NodePayload::WorkspaceDeclaration {
                members,
                dependencies,
                properties,
                ..
            } => {
                for &m in self.children_of(*members) {
                    f(m);
                }
                for &d in self.children_of(*dependencies) {
                    f(d);
                }
                for &p in self.children_of(*properties) {
                    f(p);
                }
            }
            NodePayload::ProjectDeclaration {
                dependencies,
                project_refs,
                properties,
                entries,
                ..
            } => {
                for &d in self.children_of(*dependencies) {
                    f(d);
                }
                for &r in self.children_of(*project_refs) {
                    f(r);
                }
                for &p in self.children_of(*properties) {
                    f(p);
                }
                for &e in self.children_of(*entries) {
                    f(e);
                }
            }
            NodePayload::PropertySheetDeclaration {
                dependencies,
                properties,
                ..
            } => {
                for &d in self.children_of(*dependencies) {
                    f(d);
                }
                for &p in self.children_of(*properties) {
                    f(p);
                }
            }
            NodePayload::SqlStatement { .. }
            | NodePayload::LiteralExpression { .. }
            | NodePayload::IdentifierExpression { .. }
            | NodePayload::PackageDependency { .. }
            | NodePayload::ProjectReference { .. }
            | NodePayload::BuildProperty { .. }
            | NodePayload::FileEntry { .. } => {}
        }
    }

    /// Splices a subtree rooted at `child_root` from `child` into `self`, rebasing every
    /// `TextSpan` and `SourceSlice` (including interned `string_pool` slices) by
    /// `(byte_offset, line_offset)`.
    pub fn splice_from(
        &mut self,
        child: &UastArena,
        child_root: NodeId,
        byte_offset: usize,
        line_offset: u32,
    ) -> NodeId {
        self.splice_from_window(
            child,
            child_root,
            0,
            usize::MAX,
            byte_offset,
            0,
            line_offset,
        )
    }

    /// Splices a subtree from `child` where the child buffer was wrapped with a synthetic
    /// prefix of `prefix_bytes` (spanning `prefix_lines` lines) before the original source
    /// window `[prefix_bytes .. max_child_bytes]`.
    #[allow(clippy::too_many_arguments)]
    pub fn splice_from_window(
        &mut self,
        child: &UastArena,
        child_root: NodeId,
        prefix_bytes: usize,
        max_child_bytes: usize,
        target_byte_offset: usize,
        prefix_lines: u32,
        target_line_offset: u32,
    ) -> NodeId {
        let pool_base = if child.strings.is_empty() {
            0
        } else {
            let base = self.strings.len();
            self.strings.push_str(&child.strings);
            base
        };
        for &(line, col, ref msg) in &child.syntax_errors {
            if prefix_lines > 0 && line <= prefix_lines {
                continue;
            }
            let rebased_line = line
                .saturating_sub(prefix_lines)
                .saturating_add(target_line_offset);
            let entry = (rebased_line, col, msg.clone());
            if !self.syntax_errors.contains(&entry) {
                self.syntax_errors.push(entry);
            }
        }
        let rebase = SpliceRebase {
            prefix_bytes,
            max_child_bytes,
            target_byte_offset,
            prefix_lines,
            target_line_offset,
            pool_base,
            synthetic_source_base: None,
        };
        self.splice_node_rec(child, child_root, &rebase)
    }

    /// Splices a subtree parsed from a **synthetic** buffer `child_source` that is not a contiguous
    /// byte slice of the host file (e.g. unescaped code cells inside a `.ipynb` Jupyter notebook).
    ///
    /// Copies `child_source` once into `self`'s internal string pool and rewrites every child
    /// `SourceSlice` into an O(1) pooled slice while anchoring byte spans at `target_byte_offset`
    /// and shifting 0-based line numbers by `target_line_offset`.
    pub fn splice_from_synthetic(
        &mut self,
        child: &UastArena,
        child_root: NodeId,
        child_source: &str,
        target_byte_offset: usize,
        target_line_offset: u32,
    ) -> NodeId {
        let synthetic_source_base = self.strings.len();
        self.strings.push_str(child_source);
        let pool_base = if child.strings.is_empty() {
            0
        } else {
            let base = self.strings.len();
            self.strings.push_str(&child.strings);
            base
        };
        for &(line, col, ref msg) in &child.syntax_errors {
            let rebased_line = line.saturating_add(target_line_offset);
            let entry = (rebased_line, col, msg.clone());
            if !self.syntax_errors.contains(&entry) {
                self.syntax_errors.push(entry);
            }
        }
        let rebase = SpliceRebase {
            prefix_bytes: 0,
            max_child_bytes: child_source.len(),
            target_byte_offset,
            prefix_lines: 0,
            target_line_offset,
            pool_base,
            synthetic_source_base: Some(synthetic_source_base),
        };
        self.splice_node_rec(child, child_root, &rebase)
    }

    fn splice_range(
        &mut self,
        child: &UastArena,
        range: NodeRange,
        rebase: &SpliceRebase,
    ) -> NodeRange {
        let kids = child.children_of(range);
        if kids.is_empty() {
            return NodeRange::EMPTY;
        }
        let mut cloned = Vec::with_capacity(kids.len());
        for &c in kids {
            cloned.push(self.splice_node_rec(child, c, rebase));
        }
        self.push_children(&cloned)
    }

    fn splice_opt(
        &mut self,
        child: &UastArena,
        opt: Option<NodeId>,
        rebase: &SpliceRebase,
    ) -> Option<NodeId> {
        opt.map(|id| self.splice_node_rec(child, id, rebase))
    }

    fn splice_node_rec(
        &mut self,
        child: &UastArena,
        id: NodeId,
        rebase: &SpliceRebase,
    ) -> NodeId {
        let Some(node) = child.get(id) else {
            return self.alloc(
                TextSpan::EMPTY,
                NodePayload::SyntaxList {
                    kind: SyntaxListKind::General,
                    items: NodeRange::EMPTY,
                },
            );
        };
        let sp = rebase.span(node.span);
        let payload = match &node.payload {
            NodePayload::Document { children } => NodePayload::Document {
                children: self.splice_range(child, *children, rebase),
            },
            NodePayload::NamespaceDeclaration {
                name,
                modifiers,
                is_file_scoped,
                children,
            } => NodePayload::NamespaceDeclaration {
                name: rebase.slice(*name),
                modifiers: *modifiers,
                is_file_scoped: *is_file_scoped,
                children: self.splice_range(child, *children, rebase),
            },
            NodePayload::ImportDeclaration {
                source,
                alias,
                modifiers,
                is_reexport,
                is_wildcard,
                specifiers,
            } => NodePayload::ImportDeclaration {
                source: rebase.slice(*source),
                alias: rebase.slice(*alias),
                modifiers: *modifiers,
                is_reexport: *is_reexport,
                is_wildcard: *is_wildcard,
                specifiers: self.splice_range(child, *specifiers, rebase),
            },
            NodePayload::TypeDeclaration {
                kind,
                name,
                modifiers,
                annotations,
                base_types,
                members,
            } => NodePayload::TypeDeclaration {
                kind: *kind,
                name: rebase.slice(*name),
                modifiers: *modifiers,
                annotations: self.splice_range(child, *annotations, rebase),
                base_types: self.splice_range(child, *base_types, rebase),
                members: self.splice_range(child, *members, rebase),
            },
            NodePayload::ImplDeclaration {
                target_type,
                trait_type,
                annotations,
                members,
            } => NodePayload::ImplDeclaration {
                target_type: rebase.slice(*target_type),
                trait_type: rebase.slice(*trait_type),
                annotations: self.splice_range(child, *annotations, rebase),
                members: self.splice_range(child, *members, rebase),
            },
            NodePayload::FunctionDeclaration {
                kind,
                name,
                receiver_type,
                modifiers,
                annotations,
                parameters,
                return_type,
                body,
            } => NodePayload::FunctionDeclaration {
                kind: *kind,
                name: rebase.slice(*name),
                receiver_type: rebase.slice(*receiver_type),
                modifiers: *modifiers,
                annotations: self.splice_range(child, *annotations, rebase),
                parameters: self.splice_range(child, *parameters, rebase),
                return_type: self.splice_opt(child, *return_type, rebase),
                body: self.splice_opt(child, *body, rebase),
            },
            NodePayload::ParameterDeclaration {
                name,
                modifiers,
                passing_mode,
                type_ref,
                default_value,
                pattern,
                annotations,
            } => NodePayload::ParameterDeclaration {
                name: rebase.slice(*name),
                modifiers: *modifiers,
                passing_mode: *passing_mode,
                type_ref: self.splice_opt(child, *type_ref, rebase),
                default_value: self.splice_opt(child, *default_value, rebase),
                pattern: self.splice_opt(child, *pattern, rebase),
                annotations: self.splice_range(child, *annotations, rebase),
            },
            NodePayload::MemberDeclaration {
                kind,
                name,
                modifiers,
                type_ref,
                initializer,
                annotations,
            } => NodePayload::MemberDeclaration {
                kind: *kind,
                name: rebase.slice(*name),
                modifiers: *modifiers,
                type_ref: self.splice_opt(child, *type_ref, rebase),
                initializer: self.splice_opt(child, *initializer, rebase),
                annotations: self.splice_range(child, *annotations, rebase),
            },
            NodePayload::VariableDeclaration {
                name,
                modifiers,
                is_global,
                type_ref,
                initializer,
            } => NodePayload::VariableDeclaration {
                name: rebase.slice(*name),
                modifiers: *modifiers,
                is_global: *is_global,
                type_ref: self.splice_opt(child, *type_ref, rebase),
                initializer: self.splice_opt(child, *initializer, rebase),
            },
            NodePayload::Annotation { name, arguments } => NodePayload::Annotation {
                name: rebase.slice(*name),
                arguments: self.splice_range(child, *arguments, rebase),
            },
            NodePayload::BaseTypeClause {
                type_ref,
                is_interface,
            } => NodePayload::BaseTypeClause {
                type_ref: self.splice_node_rec(child, *type_ref, rebase),
                is_interface: *is_interface,
            },
            NodePayload::TypeReference {
                kind,
                name,
                type_args,
            } => NodePayload::TypeReference {
                kind: *kind,
                name: rebase.slice(*name),
                type_args: self.splice_range(child, *type_args, rebase),
            },
            NodePayload::BlockStatement {
                statements,
                has_comment,
            } => NodePayload::BlockStatement {
                statements: self.splice_range(child, *statements, rebase),
                has_comment: *has_comment,
            },
            NodePayload::ControlFlowStatement {
                kind,
                is_async,
                condition,
                body,
                else_branch,
                catches,
                finally_block,
                children,
            } => NodePayload::ControlFlowStatement {
                kind: *kind,
                is_async: *is_async,
                condition: self.splice_opt(child, *condition, rebase),
                body: self.splice_opt(child, *body, rebase),
                else_branch: self.splice_opt(child, *else_branch, rebase),
                catches: self.splice_range(child, *catches, rebase),
                finally_block: self.splice_opt(child, *finally_block, rebase),
                children: self.splice_range(child, *children, rebase),
            },
            NodePayload::CatchClause {
                exception_type,
                binding,
                body,
            } => NodePayload::CatchClause {
                exception_type: rebase.slice(*exception_type),
                binding: rebase.slice(*binding),
                body: self.splice_opt(child, *body, rebase),
            },
            NodePayload::ReturnStatement { expression } => NodePayload::ReturnStatement {
                expression: self.splice_opt(child, *expression, rebase),
            },
            NodePayload::SqlStatement { operation, raw_sql } => NodePayload::SqlStatement {
                operation: *operation,
                raw_sql: rebase.slice(*raw_sql),
            },
            NodePayload::LiteralExpression { kind, value } => NodePayload::LiteralExpression {
                kind: *kind,
                value: rebase.slice(*value),
            },
            NodePayload::InterpolatedStringExpression { parts } => {
                NodePayload::InterpolatedStringExpression {
                    parts: self.splice_range(child, *parts, rebase),
                }
            }
            NodePayload::IdentifierExpression { name, role } => NodePayload::IdentifierExpression {
                name: rebase.slice(*name),
                role: *role,
            },
            NodePayload::MemberAccessExpression { object, member } => {
                NodePayload::MemberAccessExpression {
                    object: self.splice_opt(child, *object, rebase),
                    member: rebase.slice(*member),
                }
            }
            NodePayload::IndexExpression { object, index } => NodePayload::IndexExpression {
                object: self.splice_opt(child, *object, rebase),
                index: self.splice_opt(child, *index, rebase),
            },
            NodePayload::Argument { name, expression } => NodePayload::Argument {
                name: rebase.slice(*name),
                expression: self.splice_opt(child, *expression, rebase),
            },
            NodePayload::CallExpression {
                kind,
                semantics,
                callee,
                receiver,
                method,
                arguments,
            } => NodePayload::CallExpression {
                kind: *kind,
                semantics: *semantics,
                callee: self.splice_opt(child, *callee, rebase),
                receiver: rebase.slice(*receiver),
                method: rebase.slice(*method),
                arguments: self.splice_range(child, *arguments, rebase),
            },
            NodePayload::BinaryExpression {
                operator,
                left,
                right,
            } => NodePayload::BinaryExpression {
                operator: rebase.slice(*operator),
                left: self.splice_opt(child, *left, rebase),
                right: self.splice_opt(child, *right, rebase),
            },
            NodePayload::UnaryExpression { operator, operand } => NodePayload::UnaryExpression {
                operator: rebase.slice(*operator),
                operand: self.splice_opt(child, *operand, rebase),
            },
            NodePayload::AssignmentExpression {
                operator,
                left,
                right,
            } => NodePayload::AssignmentExpression {
                operator: rebase.slice(*operator),
                left: self.splice_opt(child, *left, rebase),
                right: self.splice_opt(child, *right, rebase),
            },
            NodePayload::ConditionalExpression {
                condition,
                consequence,
                alternative,
            } => NodePayload::ConditionalExpression {
                condition: self.splice_opt(child, *condition, rebase),
                consequence: self.splice_opt(child, *consequence, rebase),
                alternative: self.splice_opt(child, *alternative, rebase),
            },
            NodePayload::CollectionExpression { kind, elements } => {
                NodePayload::CollectionExpression {
                    kind: *kind,
                    elements: self.splice_range(child, *elements, rebase),
                }
            }
            NodePayload::LambdaExpression {
                name,
                is_async,
                parameters,
                body,
            } => NodePayload::LambdaExpression {
                name: rebase.slice(*name),
                is_async: *is_async,
                parameters: self.splice_range(child, *parameters, rebase),
                body: self.splice_opt(child, *body, rebase),
            },
            NodePayload::KeyValueExpression { key, value } => NodePayload::KeyValueExpression {
                key: rebase.slice(*key),
                value: self.splice_opt(child, *value, rebase),
            },
            NodePayload::TypeCastExpression {
                expression,
                target_type,
            } => NodePayload::TypeCastExpression {
                expression: self.splice_opt(child, *expression, rebase),
                target_type: self.splice_opt(child, *target_type, rebase),
            },
            NodePayload::UiElement {
                tag_name,
                attributes,
                children,
            } => NodePayload::UiElement {
                tag_name: rebase.slice(*tag_name),
                attributes: self.splice_range(child, *attributes, rebase),
                children: self.splice_range(child, *children, rebase),
            },
            NodePayload::Pattern {
                kind,
                name,
                children,
            } => NodePayload::Pattern {
                kind: *kind,
                name: rebase.slice(*name),
                children: self.splice_range(child, *children, rebase),
            },
            NodePayload::ParenthesizedExpression { expression } => {
                NodePayload::ParenthesizedExpression {
                    expression: self.splice_opt(child, *expression, rebase),
                }
            }
            NodePayload::SyntaxList { kind, items } => NodePayload::SyntaxList {
                kind: *kind,
                items: self.splice_range(child, *items, rebase),
            },
            NodePayload::EffectBlock {
                builder,
                is_async,
                body,
            } => NodePayload::EffectBlock {
                builder: rebase.slice(*builder),
                is_async: *is_async,
                body: self.splice_opt(child, *body, rebase),
            },
            NodePayload::WorkspaceDeclaration {
                name,
                ecosystem,
                members,
                dependencies,
                properties,
            } => NodePayload::WorkspaceDeclaration {
                name: rebase.slice(*name),
                ecosystem: rebase.slice(*ecosystem),
                members: self.splice_range(child, *members, rebase),
                dependencies: self.splice_range(child, *dependencies, rebase),
                properties: self.splice_range(child, *properties, rebase),
            },
            NodePayload::ProjectDeclaration {
                name,
                package_name,
                ecosystem,
                project_type,
                role_hint,
                is_test,
                dependencies,
                project_refs,
                properties,
                entries,
            } => NodePayload::ProjectDeclaration {
                name: rebase.slice(*name),
                package_name: rebase.slice(*package_name),
                ecosystem: rebase.slice(*ecosystem),
                project_type: rebase.slice(*project_type),
                role_hint: *role_hint,
                is_test: *is_test,
                dependencies: self.splice_range(child, *dependencies, rebase),
                project_refs: self.splice_range(child, *project_refs, rebase),
                properties: self.splice_range(child, *properties, rebase),
                entries: self.splice_range(child, *entries, rebase),
            },
            NodePayload::PropertySheetDeclaration {
                ecosystem,
                kind,
                extends,
                dependencies,
                properties,
            } => NodePayload::PropertySheetDeclaration {
                ecosystem: rebase.slice(*ecosystem),
                kind: *kind,
                extends: rebase.slice(*extends),
                dependencies: self.splice_range(child, *dependencies, rebase),
                properties: self.splice_range(child, *properties, rebase),
            },
            NodePayload::PackageDependency {
                name,
                version,
                scope,
                is_workspace_inherited,
            } => NodePayload::PackageDependency {
                name: rebase.slice(*name),
                version: rebase.slice(*version),
                scope: *scope,
                is_workspace_inherited: *is_workspace_inherited,
            },
            NodePayload::ProjectReference {
                target_path,
                alias,
                kind,
            } => NodePayload::ProjectReference {
                target_path: rebase.slice(*target_path),
                alias: rebase.slice(*alias),
                kind: *kind,
            },
            NodePayload::BuildProperty { key, value } => NodePayload::BuildProperty {
                key: rebase.slice(*key),
                value: rebase.slice(*value),
            },
            NodePayload::FileEntry { path, kind } => NodePayload::FileEntry {
                path: rebase.slice(*path),
                kind: *kind,
            },
        };
        self.alloc(sp, payload)
    }

    /// Iterative preorder walk starting at `root_id`, pruning subtrees when `f(id)` returns `false`.
    pub fn walk_preorder_pruning<F: FnMut(NodeId) -> bool>(&self, root_id: NodeId, mut f: F) {
        let mut stack = vec![root_id];
        let mut scratch = Vec::new();
        while let Some(id) = stack.pop() {
            if f(id) {
                scratch.clear();
                self.visit_direct_children(id, |c| scratch.push(c));
                for &c in scratch.iter().rev() {
                    stack.push(c);
                }
            }
        }
    }
}

struct SpliceRebase {
    prefix_bytes: usize,
    max_child_bytes: usize,
    target_byte_offset: usize,
    prefix_lines: u32,
    target_line_offset: u32,
    pool_base: usize,
    synthetic_source_base: Option<usize>,
}

impl SpliceRebase {
    #[inline]
    fn slice(&self, s: SourceSlice) -> SourceSlice {
        if s.is_empty() {
            return SourceSlice::EMPTY;
        }
        if s.is_pooled() {
            return SourceSlice::new_pooled(self.pool_base + s.pool_offset(), s.len as usize);
        }
        let st = s.start as usize;
        let en = st + s.len as usize;
        if st < self.prefix_bytes || en > self.max_child_bytes || st > en {
            return SourceSlice::EMPTY;
        }
        if let Some(syn_base) = self.synthetic_source_base {
            return SourceSlice::new_pooled(syn_base + st, s.len as usize);
        }
        SourceSlice::new(
            st - self.prefix_bytes + self.target_byte_offset,
            en - self.prefix_bytes + self.target_byte_offset,
        )
    }

    #[inline]
    fn span(&self, sp: TextSpan) -> TextSpan {
        let (sb, eb) = if self.synthetic_source_base.is_some() {
            (self.target_byte_offset, self.target_byte_offset)
        } else {
            (
                (sp.start_byte as usize)
                    .clamp(self.prefix_bytes, self.max_child_bytes)
                    .saturating_sub(self.prefix_bytes)
                    + self.target_byte_offset,
                (sp.end_byte as usize)
                    .clamp(self.prefix_bytes, self.max_child_bytes)
                    .saturating_sub(self.prefix_bytes)
                    + self.target_byte_offset,
            )
        };
        TextSpan {
            start_byte: sb as u32,
            end_byte: eb as u32,
            start_line: sp
                .start_line
                .saturating_sub(self.prefix_lines)
                .saturating_add(self.target_line_offset),
            start_col: sp.start_col,
            end_line: sp
                .end_line
                .saturating_sub(self.prefix_lines)
                .saturating_add(self.target_line_offset),
            end_col: sp.end_col,
        }
    }
}

#[cfg(test)]
mod synthetic_splice_tests {
    use super::*;
    use crate::{FunctionSyntaxKind, SyntaxModifiers};

    #[test]
    fn splice_from_synthetic_pools_source_slices_and_rebases_lines() {
        let host_src = "{\"cells\": []}";
        let child_src = "def load_orders():\n    pass\n";

        let mut child = UastArena::with_capacity(4);
        let name_slice = SourceSlice::new(4, 15); // "load_orders"
        let fn_span = TextSpan {
            start_byte: 0,
            end_byte: 18,
            start_line: 0,
            start_col: 0,
            end_line: 1,
            end_col: 8,
        };
        let child_fn = child.alloc(
            fn_span,
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Function,
                name: name_slice,
                receiver_type: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations: NodeRange::EMPTY,
                parameters: NodeRange::EMPTY,
                return_type: None,
                body: None,
            },
        );
        let pooled_arg = child.intern_str("synthetic_tag");
        let child_ann = child.alloc(
            fn_span,
            NodePayload::LiteralExpression {
                kind: crate::LiteralSyntaxKind::String,
                value: pooled_arg,
            },
        );
        let kids = child.push_children(&[child_fn, child_ann]);
        let child_root = child.alloc(fn_span, NodePayload::Document { children: kids });

        let mut parent = UastArena::with_capacity(8);
        let spliced_root = parent.splice_from_synthetic(&child, child_root, child_src, 10, 5);
        let doc = parent.get(spliced_root).expect("spliced doc");
        let NodePayload::Document { children } = doc.payload else {
            panic!("expected Document");
        };
        let spliced_kids = parent.children_of(children);
        assert_eq!(spliced_kids.len(), 2);

        let fn_node = parent.get(spliced_kids[0]).expect("fn node");
        assert_eq!(fn_node.span.start_line, 5);
        assert_eq!(fn_node.span.end_line, 6);
        assert_eq!(fn_node.span.start_byte, 10);
        if let NodePayload::FunctionDeclaration { name, .. } = fn_node.payload {
            assert_eq!(parent.slice_trimmed(name, host_src), "load_orders");
        } else {
            panic!("expected FunctionDeclaration");
        }

        let lit_node = parent.get(spliced_kids[1]).expect("lit node");
        if let NodePayload::LiteralExpression { value, .. } = lit_node.payload {
            assert_eq!(parent.slice_trimmed(value, host_src), "synthetic_tag");
        } else {
            panic!("expected LiteralExpression");
        }
    }
}
