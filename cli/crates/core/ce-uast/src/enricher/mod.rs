//! Unified language-agnostic Layer 3 syntactic enrichers operating directly over [`crate::UastArena`].
//!
//! Eliminates per-language duplication of `Scope`, `Complexity`, `LinearScanInLoop`, `EmptyCatch`,
//! `MagicNumber`, `CallLiteral`, `CallArgument`, `Parameter`, and `Calls` extraction.

pub mod calls;
pub mod scopes;

pub use calls::{
    ExtractedCallLiteral, ExtractedCallRef, UastCallEnrichOptions, UastCallEnrichResult,
    extract_calls_and_literals_for_body,
};
pub use scopes::{
    ExtractedScope, FunctionScopeMetrics, ScopeAnalysisProfile, UastScopeResult,
    analyze_function_body_scopes, analyze_function_body_scopes_with_profile,
};
