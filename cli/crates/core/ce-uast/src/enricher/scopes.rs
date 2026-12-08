//! Language-agnostic `Scope` tree, cyclomatic/cognitive complexity, empty-catch, magic-number,
//! and linear-scan-in-loop (`SIG-M-R-003`) analyzer over [`crate::UastArena`].
//!
//! Mirrors C# `Layer3ScopeTreeEnricher.cs` + `Layer3LambdaScopeEnricher.cs`.

use crate::arena::UastArena;
use crate::kinds::{ControlFlowKind, LiteralSyntaxKind, ScopeKind, SyntaxModifiers};
use crate::node::NodePayload;
use crate::span::NodeId;

/// A single extracted control-flow `Scope` node ready to be materialized into `ParsedFile`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedScope {
    pub scope_kind: ScopeKind,
    pub scope_name: &'static str,
    pub start_line: u32,
    pub end_line: u32,
    pub start_col: u32,
    pub is_empty: bool,
    pub has_comment: bool,
    pub statement_count: u32,
    pub depth: u32,
    pub loop_depth: u32,
    pub effective_loop_depth: u32,
    pub loop_source: Option<&'static str>,
    pub await_count: u32,
    pub branch_count: u32,
    pub linear_scan_count: u32,
    pub is_async: bool,
    pub exception_type: Option<String>,
}

/// Aggregated function-level structural metrics computed in the same single pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FunctionScopeMetrics {
    pub cyclomatic_complexity: u32,
    pub cognitive_complexity: u32,
    pub max_nesting_depth: u32,
    pub max_loop_depth: u32,
    pub effective_loop_depth: u32,
    pub has_unpartitioned_loop: bool,
    pub loop_linear_scan_count: u32,
    pub loop_await_count: u32,
    pub has_empty_catch: bool,
    pub magic_number_count: u32,
    pub string_literal_count: u32,
    pub string_match_arms: u32,
}

/// Complete result of analyzing a function/method/lambda body UAST subtree.
#[derive(Debug, Clone, Default)]
pub struct UastScopeResult {
    pub scopes: Vec<ExtractedScope>,
    pub metrics: FunctionScopeMetrics,
    total_awaits: u32,
}

/// Language-specific method-name sets supplied by callers so `ce-uast` remains 100%
/// language-agnostic (`SIG-RS-B-007`).
#[derive(Debug, Clone, Copy, Default)]
pub struct ScopeAnalysisProfile<'a> {
    pub linear_scan_methods: &'a [&'a str],
    pub functional_loop_methods: &'a [&'a str],
}

/// Analyzes a function/method/lambda body subtree in a single pass with an empty language profile.
pub fn analyze_function_body_scopes(
    arena: &UastArena,
    body_id: NodeId,
    source: &str,
) -> UastScopeResult {
    analyze_function_body_scopes_with_profile(
        arena,
        body_id,
        source,
        ScopeAnalysisProfile::default(),
    )
}

/// Analyzes a function/method/lambda body subtree in a single pass, emitting all `Scope` nodes
/// and computing cyclomatic complexity, cognitive complexity, nesting/loop depth, empty catches,
/// magic numbers, string literal counts, and linear scans inside loops.
pub fn analyze_function_body_scopes_with_profile(
    arena: &UastArena,
    body_id: NodeId,
    source: &str,
    profile: ScopeAnalysisProfile<'_>,
) -> UastScopeResult {
    let mut out = UastScopeResult {
        scopes: Vec::new(),
        metrics: FunctionScopeMetrics {
            cyclomatic_complexity: 1,
            ..Default::default()
        },
        total_awaits: 0,
    };
    walk_scope_node(arena, body_id, source, profile, 0, 0, 0, None, false, true, &mut out);
    out
}

#[allow(clippy::too_many_arguments)]
fn walk_scope_node(
    arena: &UastArena,
    node_id: NodeId,
    source: &str,
    profile: ScopeAnalysisProfile<'_>,
    depth: u32,
    loop_depth: u32,
    effective_loop_depth: u32,
    current_scope: Option<usize>,
    in_const_decl: bool,
    is_root: bool,
    out: &mut UastScopeResult,
) {
    let Some(node) = arena.get(node_id) else {
        return;
    };

    // Prune nested named declarations (they get their own Function/Type scope pass).
    if !is_root
        && matches!(
            node.payload,
            NodePayload::FunctionDeclaration { .. } | NodePayload::TypeDeclaration { .. }
        )
    {
        return;
    }

    match &node.payload {
        NodePayload::VariableDeclaration { modifiers, .. } => {
            let next_const = in_const_decl || modifiers.contains(SyntaxModifiers::CONST);
            let mut kids = Vec::new();
            arena.visit_direct_children(node_id, |c| kids.push(c));
            for c in kids {
                walk_scope_node(
                    arena,
                    c,
                    source,
                    profile,
                    depth,
                    loop_depth,
                    effective_loop_depth,
                    current_scope,
                    next_const,
                    false,
                    out,
                );
            }
            return;
        }
        NodePayload::ControlFlowStatement {
            kind,
            is_async,
            body,
            condition,
            else_branch,
            catches,
            finally_block,
            children,
            ..
        } => {
            let (scope_pair, is_loop, adds_branch) = classify_control_flow_scope(*kind);

            if adds_branch {
                out.metrics.cyclomatic_complexity =
                    out.metrics.cyclomatic_complexity.saturating_add(1);
                out.metrics.cognitive_complexity = out
                    .metrics
                    .cognitive_complexity
                    .saturating_add(1 + depth);
            }

            let next_depth = if scope_pair.is_some() {
                depth.saturating_add(1)
            } else {
                depth
            };
            let loop_source = if is_loop {
                classify_loop_source(node.span.slice().as_str(source))
            } else {
                None
            };
            let next_loop_depth = if is_loop {
                loop_depth.saturating_add(1)
            } else {
                loop_depth
            };
            let next_effective_loop_depth = if is_loop {
                if loop_source == Some("Bounded") {
                    effective_loop_depth
                } else {
                    effective_loop_depth.saturating_add(1)
                }
            } else {
                effective_loop_depth
            };
            if loop_source == Some("Unpartitioned") {
                out.metrics.has_unpartitioned_loop = true;
            }
            out.metrics.max_nesting_depth = out.metrics.max_nesting_depth.max(next_depth);
            out.metrics.max_loop_depth = out.metrics.max_loop_depth.max(next_loop_depth);
            out.metrics.effective_loop_depth = out
                .metrics
                .effective_loop_depth
                .max(next_effective_loop_depth);
            if is_loop && *is_async {
                out.metrics.loop_await_count = out.metrics.loop_await_count.saturating_add(1);
            }

            let pushed_scope = if let Some((scope_kind, scope_name)) = scope_pair {
                let (start_line, end_line) = node.span.line_range_1based();
                let (_, start_col) = node.span.start_pos_1based();
                let (stmt_count, has_comment) = inspect_uast_block(arena, *body, source);
                let idx = out.scopes.len();
                out.scopes.push(ExtractedScope {
                    scope_kind,
                    scope_name,
                    start_line,
                    end_line,
                    start_col,
                    is_empty: stmt_count == 0,
                    has_comment,
                    statement_count: stmt_count,
                    depth: next_depth,
                    loop_depth: next_loop_depth,
                    effective_loop_depth: next_effective_loop_depth,
                    loop_source,
                    await_count: u32::from(is_loop && *is_async),
                    branch_count: u32::from(adds_branch),
                    linear_scan_count: 0,
                    is_async: *is_async,
                    exception_type: None,
                });
                Some(idx)
            } else {
                current_scope
            };

            if *kind == ControlFlowKind::Branch
                && let Some(c) = condition
            {
                let str_patterns = count_string_literals(arena, *c);
                if str_patterns > 0 {
                    out.metrics.string_match_arms =
                        out.metrics.string_match_arms.saturating_add(str_patterns);
                }
            }

            if let Some(cond) = condition {
                walk_scope_node(
                    arena,
                    *cond,
                    source,
                    profile,
                    next_depth,
                    next_loop_depth,
                    next_effective_loop_depth,
                    pushed_scope,
                    in_const_decl,
                    false,
                    out,
                );
            }
            if let Some(b) = body {
                walk_scope_node(
                    arena,
                    *b,
                    source,
                    profile,
                    next_depth,
                    next_loop_depth,
                    next_effective_loop_depth,
                    pushed_scope,
                    in_const_decl,
                    false,
                    out,
                );
            }
            if let Some(el) = else_branch {
                walk_scope_node(
                    arena,
                    *el,
                    source,
                    profile,
                    next_depth,
                    next_loop_depth,
                    next_effective_loop_depth,
                    pushed_scope,
                    in_const_decl,
                    false,
                    out,
                );
            }
            let catch_parent_depth = if finally_block.is_some() {
                next_depth.saturating_sub(1)
            } else {
                next_depth
            };
            for &c in arena.children_of(*catches) {
                walk_scope_node(
                    arena,
                    c,
                    source,
                    profile,
                    catch_parent_depth,
                    next_loop_depth,
                    next_effective_loop_depth,
                    pushed_scope,
                    in_const_decl,
                    false,
                    out,
                );
            }
            if let Some(fb) = finally_block {
                let fb_depth = next_depth;
                let fb_pushed = if let Some(fb_node) = arena.get(*fb) {
                    let (start_line, end_line) = fb_node.span.line_range_1based();
                    let (_, start_col) = fb_node.span.start_pos_1based();
                    let (stmt_count, has_comment) = inspect_uast_block(arena, Some(*fb), source);
                    let idx = out.scopes.len();
                    out.scopes.push(ExtractedScope {
                        scope_kind: ScopeKind::Finally,
                        scope_name: "finally",
                        start_line,
                        end_line,
                        start_col,
                        is_empty: stmt_count == 0,
                        has_comment,
                        statement_count: stmt_count,
                        depth: fb_depth,
                        loop_depth: next_loop_depth,
                        effective_loop_depth: next_effective_loop_depth,
                        loop_source: None,
                        await_count: 0,
                        branch_count: 0,
                        linear_scan_count: 0,
                        is_async: false,
                        exception_type: None,
                    });
                    Some(idx)
                } else {
                    current_scope
                };
                walk_scope_node(
                    arena,
                    *fb,
                    source,
                    profile,
                    fb_depth,
                    next_loop_depth,
                    next_effective_loop_depth,
                    fb_pushed,
                    in_const_decl,
                    false,
                    out,
                );
            }
            for &c in arena.children_of(*children) {
                walk_scope_node(
                    arena,
                    c,
                    source,
                    profile,
                    next_depth,
                    next_loop_depth,
                    next_effective_loop_depth,
                    pushed_scope,
                    in_const_decl,
                    false,
                    out,
                );
            }
            return;
        }
        NodePayload::EffectBlock { is_async, body, .. } => {
            let next_depth = depth.saturating_add(1);
            if next_depth > out.metrics.max_nesting_depth {
                out.metrics.max_nesting_depth = next_depth;
            }
            let (start_line, end_line) = node.span.line_range_1based();
            let (_, start_col) = node.span.start_pos_1based();
            let (stmt_count, has_comment) = inspect_uast_block(arena, *body, source);
            let idx = out.scopes.len();
            out.scopes.push(ExtractedScope {
                scope_kind: ScopeKind::Effect,
                scope_name: if *is_async { "async_effect" } else { "effect" },
                start_line,
                end_line,
                start_col,
                is_empty: stmt_count == 0,
                has_comment,
                statement_count: stmt_count,
                depth: next_depth,
                loop_depth,
                effective_loop_depth: 0,
                loop_source: None,
                await_count: 0,
                branch_count: 0,
                linear_scan_count: 0,
                is_async: *is_async,
                exception_type: None,
            });
            if let Some(b) = body {
                walk_scope_node(
                    arena,
                    *b,
                    source,
                    profile,
                    next_depth,
                    loop_depth,
                    effective_loop_depth,
                    Some(idx),
                    in_const_decl,
                    false,
                    out,
                );
            }
            return;
        }
        NodePayload::CatchClause {
            exception_type,
            binding,
            body,
            ..
        } => {
            out.metrics.cyclomatic_complexity =
                out.metrics.cyclomatic_complexity.saturating_add(1);
            out.metrics.cognitive_complexity = out
                .metrics
                .cognitive_complexity
                .saturating_add(1 + depth);
            let next_depth = depth.saturating_add(1);
            out.metrics.max_nesting_depth = out.metrics.max_nesting_depth.max(next_depth);

            let (start_line, end_line) = node.span.line_range_1based();
            let (_, start_col) = node.span.start_pos_1based();
            let (stmt_count, has_comment) = inspect_uast_block(arena, *body, source);
            let is_empty = stmt_count == 0;
            if is_empty {
                out.metrics.has_empty_catch = true;
            }
            let ex_str = {
                let ty = exception_type.as_trimmed(source);
                if ty.is_empty() {
                    binding.as_trimmed(source)
                } else {
                    ty
                }
            };
            let idx = out.scopes.len();
            out.scopes.push(ExtractedScope {
                scope_kind: ScopeKind::Catch,
                scope_name: "catch",
                start_line,
                end_line,
                start_col,
                is_empty,
                has_comment,
                statement_count: stmt_count,
                depth: next_depth,
                loop_depth,
                effective_loop_depth: 0,
                loop_source: None,
                await_count: 0,
                branch_count: 1,
                linear_scan_count: 0,
                is_async: false,
                exception_type: if ex_str.is_empty() {
                    None
                } else {
                    Some(ex_str.to_owned())
                },
            });
            if let Some(b) = body {
                walk_scope_node(
                    arena,
                    *b,
                    source,
                    profile,
                    next_depth,
                    loop_depth,
                    effective_loop_depth,
                    Some(idx),
                    in_const_decl,
                    false,
                    out,
                );
            }
            return;
        }
        NodePayload::UnaryExpression { operator, .. } => {
            if is_await_operator(operator.as_trimmed(source)) {
                out.total_awaits = out.total_awaits.saturating_add(1);
                if let Some(sc_idx) = current_scope {
                    out.scopes[sc_idx].await_count =
                        out.scopes[sc_idx].await_count.saturating_add(1);
                }
                if loop_depth > 0 {
                    out.metrics.loop_await_count = out.metrics.loop_await_count.saturating_add(1);
                }
            }
        }
        NodePayload::ConditionalExpression { .. } => {
            out.metrics.cyclomatic_complexity =
                out.metrics.cyclomatic_complexity.saturating_add(1);
            out.metrics.cognitive_complexity = out
                .metrics
                .cognitive_complexity
                .saturating_add(1 + depth);
            if let Some(sc_idx) = current_scope {
                out.scopes[sc_idx].branch_count =
                    out.scopes[sc_idx].branch_count.saturating_add(1);
            }
        }
        NodePayload::BinaryExpression { operator, .. } => {
            if is_short_circuit_operator(operator.as_trimmed(source)) {
                out.metrics.cyclomatic_complexity =
                    out.metrics.cyclomatic_complexity.saturating_add(1);
                if let Some(sc_idx) = current_scope {
                    out.scopes[sc_idx].branch_count =
                        out.scopes[sc_idx].branch_count.saturating_add(1);
                }
            }
        }
        NodePayload::LiteralExpression { kind, value } => {
            if matches!(kind, LiteralSyntaxKind::String | LiteralSyntaxKind::RawString) {
                out.metrics.string_literal_count =
                    out.metrics.string_literal_count.saturating_add(1);
            } else if !in_const_decl
                && matches!(kind, LiteralSyntaxKind::Integer | LiteralSyntaxKind::Float)
            {
                let raw = value.as_trimmed(source);
                if !is_benign_numeric(raw) {
                    out.metrics.magic_number_count =
                        out.metrics.magic_number_count.saturating_add(1);
                }
            }
            return;
        }
        NodePayload::CallExpression {
            kind,
            receiver,
            method,
            arguments,
            ..
        } => {
            let m = method.as_trimmed(source);
            let recv_trimmed = receiver.as_trimmed(source);
            let is_disguised_linear_scan = (*kind == crate::kinds::CallSyntaxKind::Method
                || !recv_trimmed.is_empty())
                && !arguments.is_empty()
                && !SMALL_ARITY_RECEIVER_SUFFIXES
                    .iter()
                    .any(|s| recv_trimmed.ends_with(s))
                && (PREDICATE_LINEAR_SCAN_METHODS.contains(&m)
                    || profile.linear_scan_methods.contains(&m));
            if is_disguised_linear_scan {
                if let Some(sc_idx) = current_scope {
                    out.scopes[sc_idx].linear_scan_count =
                        out.scopes[sc_idx].linear_scan_count.saturating_add(1);
                }
                if effective_loop_depth > 0 {
                    out.metrics.loop_linear_scan_count =
                        out.metrics.loop_linear_scan_count.saturating_add(1);
                    let boosted = effective_loop_depth.saturating_add(1);
                    if boosted > out.metrics.effective_loop_depth {
                        out.metrics.effective_loop_depth = boosted;
                    }
                    if let Some(sc_idx) = current_scope
                        && boosted > out.scopes[sc_idx].effective_loop_depth
                    {
                        out.scopes[sc_idx].effective_loop_depth = boosted;
                    }
                }
            }
            let next_loop_depth = if profile.functional_loop_methods.contains(&m) {
                loop_depth.saturating_add(1)
            } else {
                loop_depth
            };
            let mut kids = Vec::new();
            arena.visit_direct_children(node_id, |c| kids.push(c));
            for c in kids {
                walk_scope_node(
                    arena,
                    c,
                    source,
                    profile,
                    depth,
                    next_loop_depth,
                    effective_loop_depth,
                    current_scope,
                    in_const_decl,
                    false,
                    out,
                );
            }
            return;
        }
        _ => {}
    }

    let mut kids = Vec::new();
    arena.visit_direct_children(node_id, |c| kids.push(c));
    for c in kids {
        walk_scope_node(
            arena,
            c,
            source,
            profile,
            depth,
            loop_depth,
            effective_loop_depth,
            current_scope,
            in_const_decl,
            false,
            out,
        );
    }
}

fn count_string_literals(arena: &UastArena, node_id: NodeId) -> u32 {
    let Some(node) = arena.get(node_id) else {
        return 0;
    };
    if matches!(
        node.payload,
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String,
            ..
        }
    ) {
        return 1;
    }
    let mut total = 0u32;
    let mut kids = Vec::new();
    arena.visit_direct_children(node_id, |c| kids.push(c));
    for c in kids {
        total = total.saturating_add(count_string_literals(arena, c));
    }
    total
}

fn inspect_uast_block(arena: &UastArena, body: Option<NodeId>, source: &str) -> (u32, bool) {
    let Some(bid) = body else {
        return (0, false);
    };
    let Some(node) = arena.get(bid) else {
        return (0, false);
    };
    match &node.payload {
        NodePayload::BlockStatement {
            statements,
            has_comment,
        } => {
            let count = statements.len() as u32;
            let comment = *has_comment || {
                let raw = node.span.slice().as_str(source);
                raw.contains("//") || raw.contains("/*") || raw.contains('#')
            };
            (count, comment)
        }
        _ => (1, false),
    }
}

fn classify_control_flow_scope(
    kind: ControlFlowKind,
) -> (Option<(ScopeKind, &'static str)>, bool, bool) {
    match kind {
        ControlFlowKind::If => (Some((ScopeKind::Branch, "if")), false, true),
        ControlFlowKind::Loop => (Some((ScopeKind::Loop, "loop")), true, true),
        ControlFlowKind::Switch => (Some((ScopeKind::Branch, "switch")), false, true),
        ControlFlowKind::Try => (Some((ScopeKind::Try, "try")), false, false),
        ControlFlowKind::Using => (Some((ScopeKind::Resource, "using")), false, false),
        ControlFlowKind::Defer => (Some((ScopeKind::Resource, "defer")), false, false),
        ControlFlowKind::Lock => (Some((ScopeKind::Lock, "lock")), false, false),
        ControlFlowKind::Goroutine => (Some((ScopeKind::TaskSpawn, "goroutine")), false, false),
        ControlFlowKind::Branch => (None, false, true),
        _ => (None, false, false),
    }
}

#[inline]
fn is_await_operator(op: &str) -> bool {
    op == "await" || op == ".await"
}

#[inline]
fn is_short_circuit_operator(op: &str) -> bool {
    const OPS: &[&str] = &["&&", "||", "??", "and", "or"];
    OPS.contains(&op)
}

const BENIGN_NUMERIC_INTS: &[&str] = &["0", "1", "2", "-1", "10", "100"];
const BENIGN_NUMERIC_OTHER: &[&str] = &["0.0", "1.0", "0x0", "0x1"];

#[inline]
fn is_benign_numeric(raw: &str) -> bool {
    let trimmed = raw.trim_end_matches(['u', 'U', 'l', 'L', 'f', 'F', 'd', 'D', 'm', 'M']);
    BENIGN_NUMERIC_INTS.contains(&trimmed) || BENIGN_NUMERIC_OTHER.contains(&trimmed)
}

const PREDICATE_LINEAR_SCAN_METHODS: &[&str] = &[
    "FirstOrDefault", "First", "SingleOrDefault", "Single", "LastOrDefault", "Last",
    "Find", "FindAll", "FindIndex", "FindLast", "RemoveAll", "Where", "Any", "All", "Count",
    "find", "findIndex", "filter", "some", "every",
];
const SMALL_ARITY_RECEIVER_SUFFIXES: &[&str] = &[
    ".Arguments", ".Parameters", ".Attributes", ".Labels", ".Modifiers", ".TypeArguments",
];
const MAX_SMALL_CONSTANT_LOOP_BOUND: u32 = 64;
const BOUNDED_SOURCE_SUFFIXES: &[&str] = &[
    "Suffixes", "Prefixes", "Extensions", "Attributes", "Tokens",
    "Keywords", "Markers", "Headers", "Chars", "Delimiters", "Patterns",
];
const UNPARTITIONED_LOOKUP_SUFFIXES: &[&str] = &[
    "Lookup", "ById", "ByName", "ByFile", "ByFileName", "ByType", "ByPath",
    "ByKey", "ByProject", "ByProjectId", "ByCanonical", "BySymbol", "ByShape",
    "ByScope", "Dictionary", "Registry",
];
const UNPARTITIONED_GLOBAL_TOKENS: &[&str] = &[
    "AllFiles", "AllProjects", "AllTrees", "AllRelationships", "AllResources",
    "GlobalReferences", "GlobalSymbols", "GlobalBindingsLookup",
    "GlobalProjectDependencies", "KnownFiles", "FileScopedSymbols",
    "OverloadedFileScopedSymbols", "ProjectsInDepGraph", "WorkspaceFiles",
];

/// Ports C# `Layer3LoopComplexityClassifier.ClassifyLoopSource`.
fn classify_loop_source(raw_loop: &str) -> Option<&'static str> {
    let trimmed = raw_loop.trim_start();
    let header_slice = match trimmed.find('{') {
        Some(idx) if idx > 0 => &trimmed[..idx],
        _ => trimmed,
    };
    let mut end = header_slice.len().min(160);
    while end > 0 && !header_slice.is_char_boundary(end) {
        end -= 1;
    }
    let header = header_slice[..end].trim();
    if header.is_empty() {
        return None;
    }
    if has_small_numeric_upper_bound(header) {
        return Some("Bounded");
    }
    let source_expr = extract_iterated_expr(header);
    if source_expr.is_empty() {
        return Some("Collection");
    }
    if BOUNDED_SOURCE_SUFFIXES.iter().any(|s| source_expr.ends_with(s)) {
        return Some("Bounded");
    }
    if source_expr.contains('[')
        || source_expr.contains("GetValueOrDefault")
        || source_expr.contains("TryGetValue")
    {
        return Some("Partitioned");
    }
    if source_expr.ends_with(".Keys")
        || source_expr.ends_with(".Values")
        || UNPARTITIONED_LOOKUP_SUFFIXES.iter().any(|s| source_expr.ends_with(s))
        || UNPARTITIONED_GLOBAL_TOKENS.iter().any(|t| source_expr.contains(t))
    {
        return Some("Unpartitioned");
    }
    Some("Collection")
}

fn has_small_numeric_upper_bound(header: &str) -> bool {
    let Some(lt_idx) = header.find('<') else {
        return false;
    };
    let mut rhs = &header[lt_idx + 1..];
    if let Some(rest) = rhs.strip_prefix('=') {
        rhs = rest;
    }
    rhs = rhs.trim_start();
    let digit_len = rhs.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digit_len == 0 || digit_len > 3 {
        return false;
    }
    if let Some(next_ch) = rhs[digit_len..].chars().next()
        && (next_ch.is_alphanumeric() || next_ch == '.')
    {
        return false;
    }
    rhs[..digit_len]
        .parse::<u32>()
        .is_ok_and(|v| v <= MAX_SMALL_CONSTANT_LOOP_BOUND)
}

fn extract_iterated_expr(header: &str) -> &str {
    for kw in [" in ", " of ", "range "] {
        if let Some(idx) = header.find(kw) {
            let rest = &header[idx + kw.len()..];
            return rest.trim().trim_end_matches(')').trim();
        }
    }
    if let Some(lt_idx) = header.find('<') {
        let mut rhs = &header[lt_idx + 1..];
        if let Some(rest) = rhs.strip_prefix('=') {
            rhs = rest;
        }
        let rhs = rhs.split(';').next().unwrap_or(rhs);
        return rhs.trim().trim_end_matches(')').trim();
    }
    ""
}
