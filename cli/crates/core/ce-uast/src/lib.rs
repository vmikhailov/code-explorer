//! Zero-copy, arena-backed Universal Abstract Syntax Tree (UAST) and language-agnostic
//! Layer 3 syntactic enrichers for CodeExplorer.
//!
//! Mirrors C# `CodeExplorer.Core.Parser.Syntax` (`SyntaxNodes.cs`) and
//! `CodeExplorer.Indexing.Analysis.Layers.Layer3_Syntactic` so every language parser only
//! implements a thin, typed `u16 kind_id -> UastArena` converter while `Scope`, `Complexity`,
//! `CallLiteral`, `CallArgument`, `Parameter`, `Member`, `Calls`, and `LambdaScope` logic
//! lives once here.

pub mod arena;
pub mod dump;
pub mod enricher;
pub mod kinds;
pub mod node;
pub mod span;

pub use arena::UastArena;
pub use kinds::{
    CallSyntaxKind, CallValueSemantics, CollectionSyntaxKind, ControlFlowKind, DependencyScope,
    FileEntryKind, FunctionSyntaxKind, IdentifierRole, LiteralSyntaxKind, MemberSyntaxKind,
    ParameterPassingMode, PatternKind, ProjectRefKind, ProjectRoleHint, PropertySheetKind,
    ScopeKind, SqlOperationKind, SyntaxKind, SyntaxListKind, SyntaxModifiers, TypeRefKind,
    TypeSyntaxKind,
};
pub use node::{NodePayload, UastNode};
pub use span::{NodeId, NodeRange, SourceSlice, TextSpan};

#[cfg(test)]
mod tests;
