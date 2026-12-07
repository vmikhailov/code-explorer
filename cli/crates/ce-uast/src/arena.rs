//! Flat arena allocator for UAST nodes with pre-indexed declaration/call lists.

use crate::node::{NodePayload, UastNode};
use crate::span::{NodeId, NodeRange, TextSpan};

/// Contiguous arena holding an entire parsed file's UAST.
///
/// Designed for reuse across files on a worker thread via [`UastArena::clear`], keeping
/// allocations near zero and AST traversal cache-local.
#[derive(Debug, Default)]
pub struct UastArena {
    pub nodes: Vec<UastNode>,
    pub children: Vec<NodeId>,
    pub root: Option<NodeId>,
    pub all_types: Vec<NodeId>,
    pub all_functions: Vec<NodeId>,
    pub all_calls: Vec<NodeId>,
    pub all_imports: Vec<NodeId>,
    pub all_lambdas: Vec<NodeId>,
}

impl UastArena {
    pub fn with_capacity(nodes: usize) -> Self {
        Self {
            nodes: Vec::with_capacity(nodes),
            children: Vec::with_capacity(nodes),
            root: None,
            all_types: Vec::with_capacity(16),
            all_functions: Vec::with_capacity(64),
            all_calls: Vec::with_capacity(128),
            all_imports: Vec::with_capacity(32),
            all_lambdas: Vec::with_capacity(32),
        }
    }

    pub fn clear(&mut self) {
        self.nodes.clear();
        self.children.clear();
        self.root = None;
        self.all_types.clear();
        self.all_functions.clear();
        self.all_calls.clear();
        self.all_imports.clear();
        self.all_lambdas.clear();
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
            NodePayload::SqlStatement { .. }
            | NodePayload::LiteralExpression { .. }
            | NodePayload::IdentifierExpression { .. } => {}
        }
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
