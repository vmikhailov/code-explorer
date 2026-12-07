//! Compact, zero-allocation UAST node payloads stored contiguously in [`crate::UastArena`].

use serde::{Deserialize, Serialize};

use crate::kinds::{
    CallSyntaxKind, CallValueSemantics, CollectionSyntaxKind, ControlFlowKind, FunctionSyntaxKind,
    IdentifierRole, LiteralSyntaxKind, MemberSyntaxKind, ParameterPassingMode, PatternKind,
    SqlOperationKind, SyntaxKind, SyntaxListKind, SyntaxModifiers, TypeRefKind, TypeSyntaxKind,
};
use crate::span::{NodeId, NodeRange, SourceSlice, TextSpan};

/// A single UAST node stored inside [`crate::UastArena`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UastNode {
    pub span: TextSpan,
    pub parent: Option<NodeId>,
    pub payload: NodePayload,
}

impl UastNode {
    #[inline]
    pub const fn syntax_kind(&self) -> SyntaxKind {
        self.payload.syntax_kind()
    }
}

/// Discriminated union of all 36 UAST syntax constructs (1-to-1 with C# `SyntaxNodes.cs`).
///
/// All strings are zero-copy [`SourceSlice`] byte ranges into the file source, and all child lists
/// are [`NodeRange`] slices into `UastArena::children`, resulting in zero per-node heap allocations.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum NodePayload {
    Document {
        children: NodeRange,
    },
    NamespaceDeclaration {
        name: SourceSlice,
        is_file_scoped: bool,
        children: NodeRange,
    },
    ImportDeclaration {
        source: SourceSlice,
        alias: SourceSlice,
        is_reexport: bool,
        is_wildcard: bool,
        specifiers: NodeRange,
    },
    TypeDeclaration {
        kind: TypeSyntaxKind,
        name: SourceSlice,
        modifiers: SyntaxModifiers,
        annotations: NodeRange,
        base_types: NodeRange,
        members: NodeRange,
    },
    ImplDeclaration {
        target_type: SourceSlice,
        trait_type: SourceSlice,
        annotations: NodeRange,
        members: NodeRange,
    },
    FunctionDeclaration {
        kind: FunctionSyntaxKind,
        name: SourceSlice,
        receiver_type: SourceSlice,
        modifiers: SyntaxModifiers,
        annotations: NodeRange,
        parameters: NodeRange,
        return_type: Option<NodeId>,
        body: Option<NodeId>,
    },
    ParameterDeclaration {
        name: SourceSlice,
        passing_mode: ParameterPassingMode,
        type_ref: Option<NodeId>,
        default_value: Option<NodeId>,
        pattern: Option<NodeId>,
        annotations: NodeRange,
    },
    MemberDeclaration {
        kind: MemberSyntaxKind,
        name: SourceSlice,
        modifiers: SyntaxModifiers,
        type_ref: Option<NodeId>,
        initializer: Option<NodeId>,
        annotations: NodeRange,
    },
    VariableDeclaration {
        name: SourceSlice,
        modifiers: SyntaxModifiers,
        is_global: bool,
        type_ref: Option<NodeId>,
        initializer: Option<NodeId>,
    },
    Annotation {
        name: SourceSlice,
        arguments: NodeRange,
    },
    BaseTypeClause {
        type_ref: NodeId,
        is_interface: bool,
    },
    TypeReference {
        kind: TypeRefKind,
        name: SourceSlice,
        type_args: NodeRange,
    },
    BlockStatement {
        statements: NodeRange,
        has_comment: bool,
    },
    ControlFlowStatement {
        kind: ControlFlowKind,
        is_async: bool,
        condition: Option<NodeId>,
        body: Option<NodeId>,
        else_branch: Option<NodeId>,
        catches: NodeRange,
        finally_block: Option<NodeId>,
        children: NodeRange,
    },
    CatchClause {
        exception_type: SourceSlice,
        binding: SourceSlice,
        body: Option<NodeId>,
    },
    ReturnStatement {
        expression: Option<NodeId>,
    },
    SqlStatement {
        operation: SqlOperationKind,
        raw_sql: SourceSlice,
    },
    LiteralExpression {
        kind: LiteralSyntaxKind,
        value: SourceSlice,
    },
    InterpolatedStringExpression {
        parts: NodeRange,
    },
    IdentifierExpression {
        name: SourceSlice,
        role: IdentifierRole,
    },
    MemberAccessExpression {
        object: Option<NodeId>,
        member: SourceSlice,
    },
    IndexExpression {
        object: Option<NodeId>,
        index: Option<NodeId>,
    },
    Argument {
        name: SourceSlice,
        expression: Option<NodeId>,
    },
    CallExpression {
        kind: CallSyntaxKind,
        semantics: CallValueSemantics,
        callee: Option<NodeId>,
        receiver: SourceSlice,
        method: SourceSlice,
        arguments: NodeRange,
    },
    BinaryExpression {
        operator: SourceSlice,
        left: Option<NodeId>,
        right: Option<NodeId>,
    },
    UnaryExpression {
        operator: SourceSlice,
        operand: Option<NodeId>,
    },
    AssignmentExpression {
        operator: SourceSlice,
        left: Option<NodeId>,
        right: Option<NodeId>,
    },
    ConditionalExpression {
        condition: Option<NodeId>,
        consequence: Option<NodeId>,
        alternative: Option<NodeId>,
    },
    CollectionExpression {
        kind: CollectionSyntaxKind,
        elements: NodeRange,
    },
    LambdaExpression {
        name: SourceSlice,
        is_async: bool,
        parameters: NodeRange,
        body: Option<NodeId>,
    },
    KeyValueExpression {
        key: SourceSlice,
        value: Option<NodeId>,
    },
    TypeCastExpression {
        expression: Option<NodeId>,
        target_type: Option<NodeId>,
    },
    UiElement {
        tag_name: SourceSlice,
        attributes: NodeRange,
        children: NodeRange,
    },
    Pattern {
        kind: PatternKind,
        name: SourceSlice,
        children: NodeRange,
    },
    ParenthesizedExpression {
        expression: Option<NodeId>,
    },
    SyntaxList {
        kind: SyntaxListKind,
        items: NodeRange,
    },
    /// Monadic / computation-expression effect block (F# `async {}`/`task {}`/`result {}`,
    /// Haskell `do`, Scala `for ... yield`, Elixir `with`, OCaml `let*`).
    EffectBlock {
        builder: SourceSlice,
        is_async: bool,
        body: Option<NodeId>,
    },
}

impl NodePayload {
    #[inline]
    pub const fn syntax_kind(&self) -> SyntaxKind {
        match self {
            Self::Document { .. } => SyntaxKind::Document,
            Self::NamespaceDeclaration { .. } => SyntaxKind::NamespaceDeclaration,
            Self::ImportDeclaration { .. } => SyntaxKind::ImportDeclaration,
            Self::TypeDeclaration { .. } => SyntaxKind::TypeDeclaration,
            Self::ImplDeclaration { .. } => SyntaxKind::ImplDeclaration,
            Self::FunctionDeclaration { .. } => SyntaxKind::FunctionDeclaration,
            Self::ParameterDeclaration { .. } => SyntaxKind::ParameterDeclaration,
            Self::MemberDeclaration { .. } => SyntaxKind::MemberDeclaration,
            Self::VariableDeclaration { .. } => SyntaxKind::VariableDeclaration,
            Self::Annotation { .. } => SyntaxKind::Annotation,
            Self::BaseTypeClause { .. } => SyntaxKind::BaseTypeClause,
            Self::TypeReference { .. } => SyntaxKind::TypeReference,
            Self::BlockStatement { .. } => SyntaxKind::BlockStatement,
            Self::ControlFlowStatement { .. } => SyntaxKind::ControlFlowStatement,
            Self::CatchClause { .. } => SyntaxKind::CatchClause,
            Self::ReturnStatement { .. } => SyntaxKind::ReturnStatement,
            Self::SqlStatement { .. } => SyntaxKind::SqlStatement,
            Self::LiteralExpression { .. } => SyntaxKind::LiteralExpression,
            Self::InterpolatedStringExpression { .. } => SyntaxKind::InterpolatedStringExpression,
            Self::IdentifierExpression { .. } => SyntaxKind::IdentifierExpression,
            Self::MemberAccessExpression { .. } => SyntaxKind::MemberAccessExpression,
            Self::IndexExpression { .. } => SyntaxKind::IndexExpression,
            Self::Argument { .. } => SyntaxKind::Argument,
            Self::CallExpression { .. } => SyntaxKind::CallExpression,
            Self::BinaryExpression { .. } => SyntaxKind::BinaryExpression,
            Self::UnaryExpression { .. } => SyntaxKind::UnaryExpression,
            Self::AssignmentExpression { .. } => SyntaxKind::AssignmentExpression,
            Self::ConditionalExpression { .. } => SyntaxKind::ConditionalExpression,
            Self::CollectionExpression { .. } => SyntaxKind::CollectionExpression,
            Self::LambdaExpression { .. } => SyntaxKind::LambdaExpression,
            Self::KeyValueExpression { .. } => SyntaxKind::KeyValueExpression,
            Self::TypeCastExpression { .. } => SyntaxKind::TypeCastExpression,
            Self::UiElement { .. } => SyntaxKind::UiElement,
            Self::Pattern { .. } => SyntaxKind::Pattern,
            Self::ParenthesizedExpression { .. } => SyntaxKind::ParenthesizedExpression,
            Self::SyntaxList { .. } => SyntaxKind::SyntaxList,
            Self::EffectBlock { .. } => SyntaxKind::EffectBlock,
        }
    }
}
