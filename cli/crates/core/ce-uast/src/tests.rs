use crate::enricher::{
    ScopeAnalysisProfile, UastCallEnrichOptions, analyze_function_body_scopes_with_profile,
    extract_calls_and_literals_for_body,
};
use crate::{
    CallSyntaxKind, CallValueSemantics, ControlFlowKind, LiteralSyntaxKind, NodePayload, NodeRange,
    SourceSlice, TextSpan, UastArena,
};

fn span_for(line: u32, col: u32, start: usize, end: usize) -> TextSpan {
    TextSpan {
        start_byte: start as u32,
        end_byte: end as u32,
        start_line: line,
        start_col: col,
        end_line: line,
        end_col: col + (end.saturating_sub(start) as u32),
    }
}

#[test]
fn uast_scope_enricher_computes_complexity_empty_catch_magic_numbers_and_linear_scan() {
    let source = "items.find(x) 42 try {} catch (e) {}";
    let mut arena = UastArena::with_capacity(16);

    // `items.find(x)` inside a loop -> triggers loop_linear_scan_count
    let arg_x = arena.alloc(
        span_for(2, 15, 11, 12),
        NodePayload::IdentifierExpression {
            name: SourceSlice::new(11, 12),
            role: crate::IdentifierRole::Symbol,
        },
    );
    let call_args = arena.push_children(&[arg_x]);
    let call = arena.alloc(
        span_for(2, 4, 0, 13),
        NodePayload::CallExpression {
            kind: CallSyntaxKind::Method,
            semantics: CallValueSemantics::None,
            callee: None,
            receiver: SourceSlice::new(0, 5),
            method: SourceSlice::new(6, 10),
            arguments: call_args,
        },
    );
    // Magic number `42`
    let magic = arena.alloc(
        span_for(2, 14, 14, 16),
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::Integer,
            value: SourceSlice::new(14, 16),
        },
    );
    let loop_stmts = arena.push_children(&[call, magic]);
    let loop_block = arena.alloc(
        span_for(2, 0, 0, 16),
        NodePayload::BlockStatement {
            statements: loop_stmts,
            has_comment: false,
        },
    );
    let loop_stmt = arena.alloc(
        span_for(1, 0, 0, 16),
        NodePayload::ControlFlowStatement {
            kind: ControlFlowKind::Loop,
            is_async: false,
            condition: None,
            body: Some(loop_block),
            else_branch: None,
            catches: NodeRange::EMPTY,
            finally_block: None,
            children: NodeRange::EMPTY,
        },
    );

    // Empty catch clause
    let catch_block = arena.alloc(
        span_for(4, 10, 34, 36),
        NodePayload::BlockStatement {
            statements: NodeRange::EMPTY,
            has_comment: false,
        },
    );
    let catch_clause = arena.alloc(
        span_for(4, 0, 24, 36),
        NodePayload::CatchClause {
            exception_type: SourceSlice::EMPTY,
            binding: SourceSlice::EMPTY,
            body: Some(catch_block),
        },
    );
    let catches = arena.push_children(&[catch_clause]);
    let try_block = arena.alloc(
        span_for(3, 4, 21, 23),
        NodePayload::BlockStatement {
            statements: NodeRange::EMPTY,
            has_comment: false,
        },
    );
    let try_stmt = arena.alloc(
        span_for(3, 0, 17, 36),
        NodePayload::ControlFlowStatement {
            kind: ControlFlowKind::Try,
            is_async: false,
            condition: None,
            body: Some(try_block),
            else_branch: None,
            catches,
            finally_block: None,
            children: NodeRange::EMPTY,
        },
    );

    let root_stmts = arena.push_children(&[loop_stmt, try_stmt]);
    let fn_body = arena.alloc(
        span_for(0, 0, 0, source.len()),
        NodePayload::BlockStatement {
            statements: root_stmts,
            has_comment: false,
        },
    );

    let profile = ScopeAnalysisProfile {
        linear_scan_methods: &["find"],
        functional_loop_methods: &[],
    };
    let res = analyze_function_body_scopes_with_profile(&arena, fn_body, source, profile);
    assert_eq!(res.scopes.len(), 3, "expected loop + try + catch scopes");
    assert_eq!(res.scopes[0].scope_kind, crate::ScopeKind::Loop);
    assert_eq!(res.scopes[1].scope_kind, crate::ScopeKind::Try);
    assert_eq!(res.scopes[2].scope_kind, crate::ScopeKind::Catch);
    assert!(res.scopes[2].is_empty);
    assert!(res.metrics.has_empty_catch);
    assert_eq!(res.metrics.magic_number_count, 1);
    assert_eq!(res.metrics.loop_linear_scan_count, 1);
    assert_eq!(res.metrics.max_loop_depth, 1);
    assert_eq!(res.metrics.cyclomatic_complexity, 3); // 1 base + 1 loop + 1 catch
}

#[test]
fn uast_call_enricher_extracts_calls_literals_and_ui_elements() {
    let source = r#"db.query("SELECT * FROM users") <Header />"#;
    let mut arena = UastArena::with_capacity(8);

    let lit = arena.alloc(
        span_for(0, 9, 9, 30),
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String,
            value: SourceSlice::new(9, 30),
        },
    );
    let arg = arena.alloc(
        span_for(0, 9, 9, 30),
        NodePayload::Argument {
            name: SourceSlice::EMPTY,
            expression: Some(lit),
        },
    );
    let args = arena.push_children(&[arg]);
    let call = arena.alloc(
        span_for(0, 0, 0, 31),
        NodePayload::CallExpression {
            kind: CallSyntaxKind::Method,
            semantics: CallValueSemantics::None,
            callee: None,
            receiver: SourceSlice::new(0, 2),
            method: SourceSlice::new(3, 8),
            arguments: args,
        },
    );
    let ui = arena.alloc(
        span_for(0, 32, 32, 42),
        NodePayload::UiElement {
            tag_name: SourceSlice::new(33, 39),
            attributes: NodeRange::EMPTY,
            children: NodeRange::EMPTY,
        },
    );
    let stmts = arena.push_children(&[call, ui]);
    let body = arena.alloc(
        span_for(0, 0, 0, source.len()),
        NodePayload::BlockStatement {
            statements: stmts,
            has_comment: false,
        },
    );

    let res = extract_calls_and_literals_for_body(
        &arena,
        body,
        source,
        UastCallEnrichOptions {
            is_test: false,
            emit_numeric_literals: false,
        },
    );
    assert_eq!(res.call_refs.len(), 2);
    assert_eq!(res.call_refs[0].receiver.as_deref(), Some("db"));
    assert_eq!(res.call_refs[0].target, "query");
    assert_eq!(res.call_refs[1].target, "Header");
    assert_eq!(res.literals.len(), 1);
    assert_eq!(res.literals[0].callee, "db.query");
    assert_eq!(res.literals[0].value, "SELECT * FROM users");
}

#[test]
fn functional_uast_primitives_pipe_effect_block_sum_type_and_recursive() {
    use crate::enricher::analyze_function_body_scopes;
    use crate::{MemberSyntaxKind, ScopeKind, SyntaxModifiers, TypeSyntaxKind};

    let source = "async { order |> save }";
    let mut arena = UastArena::with_capacity(16);

    let pipe_call = arena.alloc(
        span_for(0, 8, 8, 21),
        NodePayload::CallExpression {
            kind: CallSyntaxKind::Pipe,
            semantics: CallValueSemantics::None,
            callee: None,
            receiver: SourceSlice::EMPTY,
            method: SourceSlice::new(17, 21), // "save"
            arguments: NodeRange::EMPTY,
        },
    );
    let inner_stmts = arena.push_children(&[pipe_call]);
    let inner_block = arena.alloc(
        span_for(0, 6, 6, 23),
        NodePayload::BlockStatement {
            statements: inner_stmts,
            has_comment: false,
        },
    );
    let effect = arena.alloc(
        span_for(0, 0, 0, source.len()),
        NodePayload::EffectBlock {
            builder: SourceSlice::new(0, 5), // "async"
            is_async: true,
            body: Some(inner_block),
        },
    );
    let doc_kids = arena.push_children(&[effect]);
    let doc = arena.alloc(
        span_for(0, 0, 0, source.len()),
        NodePayload::Document { children: doc_kids },
    );

    // 1. Scope enricher records Effect scope and walks its body.
    let scope_res = analyze_function_body_scopes(&arena, effect, source);
    assert_eq!(scope_res.scopes.len(), 1);
    assert_eq!(scope_res.scopes[0].scope_kind, ScopeKind::Effect);
    assert_eq!(scope_res.scopes[0].scope_name, "async_effect");
    assert_eq!(scope_res.scopes[0].statement_count, 1);

    // 2. Call enricher walks through EffectBlock and extracts Pipe call transparently.
    let call_res = extract_calls_and_literals_for_body(
        &arena,
        effect,
        source,
        UastCallEnrichOptions {
            is_test: false,
            emit_numeric_literals: false,
        },
    );
    assert_eq!(call_res.call_refs.len(), 1);
    assert_eq!(call_res.call_refs[0].target, "save");

    // 3. Canonical JSONL dump serializes EffectBlock and Pipe call.
    let jsonl = crate::dump::serialize_document_line(&arena, doc, "src/Orders.fs", "fsharp", source);
    assert!(jsonl.contains("\"k\":\"EffectBlock\""));
    assert!(jsonl.contains("\"n\":\"async\""));
    assert!(jsonl.contains("\"sub\":\"Pipe\""));

    // 4. Kind strings & modifier flag checks.
    assert_eq!(TypeSyntaxKind::SumType.as_type_kind_str(), "sum_type");
    assert_eq!(MemberSyntaxKind::Variant.as_member_kind_str(), "variant");
    assert_eq!(ScopeKind::Effect.as_str(), "effect");
    assert!(SyntaxModifiers::RECURSIVE.contains(SyntaxModifiers::RECURSIVE));
}
