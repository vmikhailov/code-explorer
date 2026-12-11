//! Pure Layer-1 tests for `uast_extractor`, `arg_collector` (`UastValueEnv`), `ast_common`,
//! and `uri` inside `ce-semantics` (zero `tree-sitter`, zero `ce-parser-*` crates).

use ce_ontology::{CallLiteralRole, NodeKind, RelationshipKind, TargetRefKind};
use ce_parser_sdk::ParserId;
use ce_semantics::ast_common::{
    classify_call_literal_role_full, emit_unresolved_external_service_call,
};
use ce_semantics::uast_extractor::arg_collector::UastValueEnv;
use ce_semantics::{
    DefaultLanguageSemantics, ExtractedEdge, ExtractedNode, ParsedFile, SemanticFileContext,
    UnresolvedRef, bounded_initializer_text, classify_call_literal_role_generic,
    classify_raw_variable, emit_external_service_call, extract_from_uast, ids, is_generic_test_dir,
    normalize_http_route, promote_file_calls_to_module_init,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, IdentifierRole, LiteralSyntaxKind,
    MemberSyntaxKind, NodeId, NodePayload, NodeRange, ParameterPassingMode, SourceSlice,
    SqlOperationKind, SyntaxModifiers, TextSpan, TypeRefKind, TypeSyntaxKind, UastArena,
};

/// Accumulates real UTF-8 text into a backing `source` buffer so `SourceSlice`s behave
/// identically to slices emitted by real frontend parsers (`sl.as_trimmed(&src)`).
struct SrcBuf {
    buf: String,
}

impl SrcBuf {
    fn new() -> Self {
        Self { buf: String::new() }
    }

    fn push(&mut self, text: &str) -> SourceSlice {
        let start = self.buf.len();
        self.buf.push_str(text);
        let end = self.buf.len();
        self.buf.push('\n');
        SourceSlice::new(start, end)
    }

    fn span(&self, sl: SourceSlice, line_0based: u32) -> TextSpan {
        TextSpan {
            start_byte: sl.start,
            end_byte: sl.start + sl.len,
            start_line: line_0based,
            start_col: 0,
            end_line: line_0based,
            end_col: sl.len,
        }
    }

    fn as_str(&self) -> &str {
        &self.buf
    }
}

fn span_line(line_0based: u32) -> TextSpan {
    TextSpan {
        start_byte: 0,
        end_byte: 0,
        start_line: line_0based,
        start_col: 0,
        end_line: line_0based,
        end_col: 10,
    }
}

fn str_lit(arena: &mut UastArena, sb: &mut SrcBuf, line: u32, raw: &str) -> NodeId {
    let val = sb.push(raw);
    arena.alloc(
        sb.span(val, line),
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String,
            value: val,
        },
    )
}

fn ident_expr(arena: &mut UastArena, sb: &mut SrcBuf, line: u32, name: &str) -> NodeId {
    let sl = sb.push(name);
    arena.alloc(
        sb.span(sl, line),
        NodePayload::IdentifierExpression {
            name: sl,
            role: IdentifierRole::Symbol,
        },
    )
}

fn arg_node(arena: &mut UastArena, line: u32, expr: NodeId) -> NodeId {
    let sp = arena.get(expr).map(|n| n.span).unwrap_or_else(|| span_line(line));
    arena.alloc(
        sp,
        NodePayload::Argument {
            name: SourceSlice::EMPTY,
            expression: Some(expr),
        },
    )
}

fn bin_add(
    arena: &mut UastArena,
    sb: &mut SrcBuf,
    line: u32,
    left: NodeId,
    right: NodeId,
) -> NodeId {
    let op = sb.push("+");
    arena.alloc(
        span_line(line),
        NodePayload::BinaryExpression {
            operator: op,
            left: Some(left),
            right: Some(right),
        },
    )
}

fn var_decl(
    arena: &mut UastArena,
    sb: &mut SrcBuf,
    line: u32,
    name: &str,
    init: NodeId,
) -> NodeId {
    let n = sb.push(name);
    arena.alloc(
        sb.span(n, line),
        NodePayload::VariableDeclaration {
            name: n,
            modifiers: SyntaxModifiers::CONST,
            is_global: false,
            type_ref: None,
            initializer: Some(init),
        },
    )
}

// ===========================================================================
// 1. UastValueEnv: Constant Folding, Binary Concat, Shadowing, Interpolation
// ===========================================================================

#[test]
fn uast_value_env_folds_module_consts_binary_concat_and_local_shadowing() {
    let mut arena = UastArena::with_capacity(32);
    let mut sb = SrcBuf::new();

    let base_lit = str_lit(&mut arena, &mut sb, 1, "\"/api/v1\"");
    let v_base = var_decl(&mut arena, &mut sb, 1, "BASE", base_lit);

    let suffix_lit = str_lit(&mut arena, &mut sb, 2, "\"/orders\"");
    let base_ref = ident_expr(&mut arena, &mut sb, 2, "BASE");
    let concat = bin_add(&mut arena, &mut sb, 2, base_ref, suffix_lit);
    let v_route = var_decl(&mut arena, &mut sb, 2, "ORDERS_ROUTE", concat);

    // Local body shadows BASE with "/api/v2"
    let local_base_lit = str_lit(&mut arena, &mut sb, 5, "\"/api/v2\"");
    let v_local_base = var_decl(&mut arena, &mut sb, 5, "BASE", local_base_lit);
    let local_ref = ident_expr(&mut arena, &mut sb, 6, "BASE");
    let local_tail = str_lit(&mut arena, &mut sb, 6, "\"/items\"");
    let local_concat = bin_add(&mut arena, &mut sb, 6, local_ref, local_tail);
    let body_stmts = arena.push_children(&[v_local_base, local_concat]);
    let body = arena.alloc(
        span_line(5),
        NodePayload::BlockStatement {
            statements: body_stmts,
            has_comment: false,
        },
    );

    let route_ref = ident_expr(&mut arena, &mut sb, 3, "ORDERS_ROUTE");
    let doc_kids = arena.push_children(&[v_base, v_route, body]);
    let root = arena.alloc(span_line(0), NodePayload::Document { children: doc_kids });
    let src = sb.as_str();

    let env = UastValueEnv::build(&arena, root, src);
    assert_eq!(
        env.resolve_string(&arena, route_ref, src).as_deref(),
        Some("/api/v1/orders")
    );

    // Inside function body, shadowed BASE resolves to "/api/v2/items".
    let scoped = env.with_function_body(&arena, body, src);
    assert_eq!(
        scoped.resolve_string(&arena, local_concat, src).as_deref(),
        Some("/api/v2/items")
    );
    // Parent env remains unaffected.
    assert_eq!(
        env.resolve_string(&arena, local_concat, src).as_deref(),
        Some("/api/v1/items")
    );
}

#[test]
fn uast_value_env_resolves_interpolated_strings_and_escaped_braces() {
    let mut arena = UastArena::with_capacity(16);
    let mut sb = SrcBuf::new();

    let tbl_lit = str_lit(&mut arena, &mut sb, 1, "\"invoices\"");
    let v_tbl = var_decl(&mut arena, &mut sb, 1, "TBL", tbl_lit);

    let p1 = str_lit(&mut arena, &mut sb, 2, "\"SELECT * FROM \"");
    let p2 = ident_expr(&mut arena, &mut sb, 2, "TBL");
    let p3 = str_lit(&mut arena, &mut sb, 2, "\" WHERE payload = '{{ok}}'\"");
    let parts = arena.push_children(&[p1, p2, p3]);
    let interp = arena.alloc(
        span_line(2),
        NodePayload::InterpolatedStringExpression { parts },
    );

    let kids = arena.push_children(&[v_tbl, interp]);
    let root = arena.alloc(span_line(0), NodePayload::Document { children: kids });
    let src = sb.as_str();
    let env = UastValueEnv::build(&arena, root, src);
    assert_eq!(
        env.resolve_string(&arena, interp, src).as_deref(),
        Some("SELECT * FROM invoices WHERE payload = '{ok}'")
    );
}

// ===========================================================================
// 2. UniversalUastExtractor: Namespaces, Test Mod Filtering, Disambiguation,
//    Primary Ctor Members, ImplDeclaration, Inline SQL + UTF-8 Preview
// ===========================================================================

#[test]
fn uast_extractor_propagates_test_namespace_and_suppresses_test_decorators_and_calls() {
    let mut arena = UastArena::with_capacity(64);
    let mut sb = SrcBuf::new();

    // Production function with #[get("/live")]
    let live_arg_lit = str_lit(&mut arena, &mut sb, 1, "\"/live\"");
    let live_arg = arg_node(&mut arena, 1, live_arg_lit);
    let live_args = arena.push_children(&[live_arg]);
    let live_ann_name = sb.push("get");
    let live_ann = arena.alloc(
        sb.span(live_ann_name, 1),
        NodePayload::Annotation {
            name: live_ann_name,
            arguments: live_args,
        },
    );
    let live_anns = arena.push_children(&[live_ann]);
    let live_fn_name = sb.push("live_handler");
    let live_fn = arena.alloc(
        sb.span(live_fn_name, 2),
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Function,
            name: live_fn_name,
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: live_anns,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body: None,
        },
    );

    // Test module: `mod tests { #[get("/leak")] fn test_handler() { http.get("/secret"); } }`
    let leak_arg_lit = str_lit(&mut arena, &mut sb, 10, "\"/leak\"");
    let leak_arg = arg_node(&mut arena, 10, leak_arg_lit);
    let leak_args = arena.push_children(&[leak_arg]);
    let leak_ann_name = sb.push("get");
    let leak_ann = arena.alloc(
        sb.span(leak_ann_name, 10),
        NodePayload::Annotation {
            name: leak_ann_name,
            arguments: leak_args,
        },
    );
    let leak_anns = arena.push_children(&[leak_ann]);

    let call_recv = sb.push("http");
    let call_meth = sb.push("get");
    let secret_lit = str_lit(&mut arena, &mut sb, 12, "\"/secret\"");
    let secret_arg = arg_node(&mut arena, 12, secret_lit);
    let secret_args = arena.push_children(&[secret_arg]);
    let test_call = arena.alloc(
        span_line(12),
        NodePayload::CallExpression {
            kind: CallSyntaxKind::Method,
            semantics: CallValueSemantics::None,
            callee: None,
            receiver: call_recv,
            method: call_meth,
            arguments: secret_args,
        },
    );
    let test_body_stmts = arena.push_children(&[test_call]);
    let test_body = arena.alloc(
        span_line(11),
        NodePayload::BlockStatement {
            statements: test_body_stmts,
            has_comment: false,
        },
    );
    let test_fn_name = sb.push("test_handler");
    let test_fn = arena.alloc(
        sb.span(test_fn_name, 11),
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Function,
            name: test_fn_name,
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::NONE,
            annotations: leak_anns,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body: Some(test_body),
        },
    );
    let ns_children = arena.push_children(&[test_fn]);
    let ns_name = sb.push("tests");
    let test_ns = arena.alloc(
        sb.span(ns_name, 9),
        NodePayload::NamespaceDeclaration {
            name: ns_name,
            modifiers: SyntaxModifiers::NONE,
            is_file_scoped: false,
            children: ns_children,
        },
    );

    let doc_kids = arena.push_children(&[live_fn, test_ns]);
    let root = arena.alloc(span_line(0), NodePayload::Document { children: doc_kids });

    let ctx = SemanticFileContext::new("src/api.rs", sb.as_str());
    let sem = DefaultLanguageSemantics(ParserId("rust"));
    let out = extract_from_uast(&arena, root, &ctx, &sem);

    // Only live_handler's #[get("/live")] should enter `semantics.decorators`.
    assert_eq!(out.semantics.decorators.len(), 1);
    assert_eq!(out.semantics.decorators[0].target_name, "live_handler");
    // Test call inside `mod tests` must NOT enter `semantics.calls` or emit CallLiteral.
    assert!(out.semantics.calls.is_empty());
    assert!(
        !out.parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::CallLiteral)
    );
    // `test_handler` function node itself must carry `is_test = true`.
    let tf = out
        .parsed
        .nodes
        .iter()
        .find(|n| n.kind == NodeKind::Function && n.name == "test_handler")
        .expect("test_handler function node");
    assert_eq!(tf.prop("is_test").and_then(|v| v.as_bool()), Some(true));
}

#[test]
fn uast_extractor_disambiguates_overloads_records_and_truncates_utf8_sql_safely() {
    let mut arena = UastArena::with_capacity(64);
    let mut sb = SrcBuf::new();

    // Record with primary constructor parameter -> promoted to Member + MemberTypeSite
    let p_type_name = sb.push("CustomerId");
    let p_type = arena.alloc(
        sb.span(p_type_name, 2),
        NodePayload::TypeReference {
            kind: TypeRefKind::Named,
            name: p_type_name,
            type_args: NodeRange::EMPTY,
        },
    );
    let p_name = sb.push("Id");
    let param = arena.alloc(
        sb.span(p_name, 2),
        NodePayload::ParameterDeclaration {
            name: p_name,
            modifiers: SyntaxModifiers::NONE,
            passing_mode: ParameterPassingMode::Value,
            type_ref: Some(p_type),
            default_value: None,
            pattern: None,
            annotations: NodeRange::EMPTY,
        },
    );
    let rec_members = arena.push_children(&[param]);
    let rec_name = sb.push("OrderRecord");
    let rec = arena.alloc(
        sb.span(rec_name, 2),
        NodePayload::TypeDeclaration {
            kind: TypeSyntaxKind::Record,
            name: rec_name,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            base_types: NodeRange::EMPTY,
            members: rec_members,
        },
    );

    // Two overloaded functions named `process` (must disambiguate second with `#2`)
    let proc_name1 = sb.push("process");
    let fn1 = arena.alloc(
        sb.span(proc_name1, 5),
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Function,
            name: proc_name1,
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body: None,
        },
    );

    // Second `process` contains a long multi-byte UTF-8 SQL statement (>200 bytes)
    let long_cyrillic_sql = format!(
        "SELECT id, '{}' FROM billing_accounts WHERE status = 'активный'",
        "ф".repeat(120)
    );
    let sql_slice = sb.push(&long_cyrillic_sql);
    let sql_stmt = arena.alloc(
        sb.span(sql_slice, 10),
        NodePayload::SqlStatement {
            operation: SqlOperationKind::Select,
            raw_sql: sql_slice,
        },
    );
    let fn2_body_stmts = arena.push_children(&[sql_stmt]);
    let fn2_body = arena.alloc(
        span_line(9),
        NodePayload::BlockStatement {
            statements: fn2_body_stmts,
            has_comment: false,
        },
    );
    let proc_name2 = sb.push("process");
    let fn2 = arena.alloc(
        sb.span(proc_name2, 9),
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Function,
            name: proc_name2,
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body: Some(fn2_body),
        },
    );

    // ImplDeclaration for trait -> emits Implements unresolved ref
    let impl_target = sb.push("OrderRecord");
    let impl_trait = sb.push("Serializable");
    let impl_decl = arena.alloc(
        span_line(14),
        NodePayload::ImplDeclaration {
            target_type: impl_target,
            trait_type: impl_trait,
            annotations: NodeRange::EMPTY,
            members: NodeRange::EMPTY,
        },
    );

    let doc_kids = arena.push_children(&[rec, fn1, fn2, impl_decl]);
    let root = arena.alloc(span_line(0), NodePayload::Document { children: doc_kids });
    let ctx = SemanticFileContext::new("src/orders.cs", sb.as_str());
    let sem = DefaultLanguageSemantics(ParserId("csharp"));
    let out = extract_from_uast(&arena, root, &ctx, &sem);

    // Primary ctor param promoted to Member + MemberTypeSite
    assert!(
        out.parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Member && n.name == "Id")
    );
    assert!(
        out.semantics
            .member_types
            .iter()
            .any(|m| m.member_name == "Id" && m.type_raw == "CustomerId")
    );

    // Overload disambiguation
    let proc_ids: Vec<&str> = out
        .parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Function && n.name == "process")
        .map(|n| n.id.as_str())
        .collect();
    assert_eq!(proc_ids.len(), 2);
    assert_ne!(proc_ids[0], proc_ids[1]);
    assert!(proc_ids[1].ends_with("#2"), "got {proc_ids:?}");

    // Inline UTF-8 SQL extracted cleanly without panicking on 200-byte preview slice
    let q = out
        .parsed
        .nodes
        .iter()
        .find(|n| n.kind == NodeKind::Query)
        .expect("SQL Query node");
    let preview = q
        .prop("sql_preview")
        .and_then(|v| v.as_str())
        .expect("sql_preview");
    assert!(preview.len() <= 200);
    assert!(
        out.parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Table && n.name == "billing_accounts")
    );

    // ImplDeclaration emits Implements unresolved ref
    assert!(out.parsed.unresolved_refs.iter().any(|r| {
        r.kind == RelationshipKind::Implements && r.target_name == "Serializable"
    }));
}

#[test]
fn uast_extractor_member_decl_and_variable_decl_skip_enum_members() {
    let mut arena = UastArena::with_capacity(32);
    let mut sb = SrcBuf::new();

    let enum_mem_name = sb.push("Active");
    let enum_mem = arena.alloc(
        sb.span(enum_mem_name, 2),
        NodePayload::MemberDeclaration {
            kind: MemberSyntaxKind::EnumMember,
            name: enum_mem_name,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            type_ref: None,
            initializer: None,
        },
    );
    let const_init = str_lit(&mut arena, &mut sb, 3, "\"postgres://prod\"");
    let const_mem_name = sb.push("DB_CONN_URL");
    let const_mem = arena.alloc(
        sb.span(const_mem_name, 3),
        NodePayload::MemberDeclaration {
            kind: MemberSyntaxKind::Constant,
            name: const_mem_name,
            modifiers: SyntaxModifiers::PUBLIC.union(SyntaxModifiers::CONST),
            annotations: NodeRange::EMPTY,
            type_ref: None,
            initializer: Some(const_init),
        },
    );
    let doc_kids = arena.push_children(&[enum_mem, const_mem]);
    let root = arena.alloc(span_line(0), NodePayload::Document { children: doc_kids });
    let ctx = SemanticFileContext::new("src/config.ts", sb.as_str());
    let sem = DefaultLanguageSemantics(ParserId("typescript"));
    let out = extract_from_uast(&arena, root, &ctx, &sem);

    assert!(
        !out.parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Member && n.name == "Active"),
        "EnumMember should not emit standalone Member node"
    );
    assert!(
        out.parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Member && n.name == "DB_CONN_URL")
    );
}

// ===========================================================================
// 3. ast_common: Classifiers, Test Paths, Normalization, Module-Init Promotion
// ===========================================================================

#[test]
fn generic_test_dir_matches_test_segments_without_false_positives() {
    assert!(is_generic_test_dir("tests/orders.rs"));
    assert!(is_generic_test_dir("src/e2e/checkout.spec.ts"));
    assert!(is_generic_test_dir("Acme.Orders.Tests/OrderServiceTests.cs"));
    assert!(is_generic_test_dir("pkg\\fixtures\\sample.json"));
    assert!(is_generic_test_dir("benchmarks/hot_path.rs"));

    assert!(!is_generic_test_dir("src/contest/rankings.ts"));
    assert!(!is_generic_test_dir("src/attestation/verify.go"));
    assert!(!is_generic_test_dir("src/latest/feed.py"));
    assert!(!is_generic_test_dir("src/orders/service.cs"));
}

#[test]
fn call_literal_role_classifiers_respect_word_boundaries_and_categories() {
    // Word boundary guard: "login", "catalog", "dialog" must NOT classify as Logging!
    assert_eq!(
        classify_call_literal_role_generic("auth.login", "alice", false),
        CallLiteralRole::Business
    );
    assert_eq!(
        classify_call_literal_role_generic("catalog.lookup", "sku-1", false),
        CallLiteralRole::Business
    );
    assert_eq!(
        classify_call_literal_role_generic("ui.dialog", "confirm", false),
        CallLiteralRole::Business
    );

    // Core categories
    assert_eq!(
        classify_call_literal_role_generic("logger.info", "started", false),
        CallLiteralRole::Logging
    );
    assert_eq!(
        classify_call_literal_role_generic("assert.equal", "ok", false),
        CallLiteralRole::Assertion
    );
    assert_eq!(
        classify_call_literal_role_generic("throw_error", "boom", false),
        CallLiteralRole::Exception
    );
    assert_eq!(
        classify_call_literal_role_generic("os.getenv", "PORT", false),
        CallLiteralRole::Config
    );
    assert_eq!(
        classify_call_literal_role_generic("router.get", "/api/v1/health", false),
        CallLiteralRole::Routing
    );
    assert_eq!(
        classify_call_literal_role_generic("db.executeRaw", "SELECT 1", false),
        CallLiteralRole::QueryBuilder
    );
    assert_eq!(
        classify_call_literal_role_generic("strings.format", "%s", false),
        CallLiteralRole::Formatting
    );
    assert_eq!(
        classify_call_literal_role_generic("reflect.getMetadata", "key", false),
        CallLiteralRole::Reflection
    );
    assert_eq!(
        classify_call_literal_role_generic("charge", "42", true),
        CallLiteralRole::Numeric
    );

    // Full classifier: decorators & runtime categories
    assert_eq!(classify_call_literal_role_full("HttpGet", "/x", false, true), "Routing");
    assert_eq!(classify_call_literal_role_full("FromBody", "", false, true), "ParamBinding");
    assert_eq!(classify_call_literal_role_full("Injectable", "", false, true), "DI");
    assert_eq!(classify_call_literal_role_full("Authorize", "admin", false, true), "Security");
    assert_eq!(classify_call_literal_role_full("Table", "orders", false, true), "OrmMapping");
    assert_eq!(classify_call_literal_role_full("MaxLength", "64", true, true), "Validation");
    assert_eq!(classify_call_literal_role_full("CustomAttr", "x", false, true), "Decorator");
    assert_eq!(classify_call_literal_role_full("bus.publish", "evt", false, false), "Event");
    assert_eq!(classify_call_literal_role_full("page.getByTestId", "btn", false, false), "TestIdentifier");
    assert_eq!(classify_call_literal_role_full("counterSignal.set", "1", true, false), "State");
    assert_eq!(classify_call_literal_role_full("app.MapGet", "/health", false, false), "Routing");
}

#[test]
fn classify_raw_variable_and_bounded_initializer_text_cover_edge_cases() {
    assert_eq!(
        classify_raw_variable("api_key", "\"abc\"", "local", false).as_deref(),
        Some("config")
    );
    assert_eq!(
        classify_raw_variable("x", "process.env.DATABASE_URL", "local", false).as_deref(),
        Some("config")
    );
    assert_eq!(
        classify_raw_variable("orders_query", "\"SELECT * FROM orders\"", "global", true).as_deref(),
        Some("etl,constant,global")
    );
    assert_eq!(
        classify_raw_variable("stmt", "@\"CREATE TABLE audit_log (id INT)\"", "local", false).as_deref(),
        Some("etl")
    );
    assert_eq!(classify_raw_variable("count", "42", "local", false), None);

    // UTF-8 safe bounding (drops when byte length exceeds limit, preserves trimmed otherwise)
    assert_eq!(bounded_initializer_text("  привет  ", 32), "привет");
    assert_eq!(bounded_initializer_text(&"я".repeat(300), 512), "");
}

#[test]
fn normalize_http_route_and_external_service_emitters() {
    assert_eq!(normalize_http_route("", ""), "/");
    assert_eq!(normalize_http_route("/api/v1/", "/orders/{id}/"), "/api/v1/orders/{id}");
    assert_eq!(normalize_http_route("api", "///users//profile"), "/api/users/profile");
    assert_eq!(normalize_http_route("/api/v1", ""), "/api/v1");

    let mut pf = ParsedFile::new("src/client.ts", "typescript");
    let fid = ids::file_id("src/client.ts");
    // Relative path is rejected by strict `emit_external_service_call`
    assert!(emit_external_service_call(&mut pf, "src/client.ts", &fid, "", "GET", "/relative", 5).is_none());
    // Valid remote URL emits ExternalService + ServiceCall edge
    let eid = emit_external_service_call(
        &mut pf,
        "src/client.ts",
        &fid,
        "payments",
        "post",
        "https://api.payments.io:8443/v1/charge",
        10,
    )
    .expect("valid https service call");
    assert!(pf.nodes.iter().any(|n| n.id == eid && n.kind == NodeKind::ExternalService));
    assert!(pf.edges.iter().any(|e| {
        e.from_id == fid
            && e.to_id == eid
            && e.kind == RelationshipKind::ServiceCall
            && e.properties
                .iter()
                .any(|(k, v)| k == "http_method" && v.as_str() == Some("POST"))
    }));

    // Unresolved typed external service preserves TargetRefKind
    let ueid = emit_unresolved_external_service_call(
        &mut pf,
        "src/client.ts",
        &fid,
        "/internal/orders",
        TargetRefKind::RelativeRoute,
        "get",
        15,
    )
    .expect("unresolved relative route");
    let unode = pf.nodes.iter().find(|n| n.id == ueid).expect("unresolved node");
    assert_eq!(
        unode.prop("target_kind").and_then(|v| v.as_str()),
        Some("relative_route")
    );
}

#[test]
fn promote_file_calls_to_module_init_rewires_top_level_calls_and_is_noop_when_empty() {
    let mut empty_pf = ParsedFile::new("src/empty.py", "python");
    let fid = ids::file_id("src/empty.py");
    empty_pf.add_node(ExtractedNode::new(&fid, NodeKind::File, "empty.py"));
    promote_file_calls_to_module_init(&mut empty_pf, "src/empty.py", &fid, "python", false, false);
    assert!(
        !empty_pf.nodes.iter().any(|n| n.name == "<module_init>"),
        "should not synthesize <module_init> when there are no top-level calls"
    );

    let mut pf = ParsedFile::new("src/script.py", "python");
    let sfid = ids::file_id("src/script.py");
    pf.add_node(ExtractedNode::new(&sfid, NodeKind::File, "script.py").with_prop("line_count", 25u64));
    pf.add_unresolved(UnresolvedRef::new(&sfid, "bootstrap_app", RelationshipKind::Calls).with_line(3));
    pf.add_edge(ExtractedEdge::new(&sfid, "ws:ext:https:api.acme.io", RelationshipKind::ServiceCall));

    promote_file_calls_to_module_init(&mut pf, "src/script.py", &sfid, "python", false, false);
    let init_id = ids::function_id("src/script.py", "<module_init>");
    assert!(pf.nodes.iter().any(|n| n.id == init_id && n.kind == NodeKind::Function));
    assert!(pf.unresolved_refs.iter().all(|r| r.from_id == init_id));
    assert!(
        pf.edges
            .iter()
            .any(|e| e.from_id == init_id && e.kind == RelationshipKind::ServiceCall)
    );
    assert!(
        pf.edges
            .iter()
            .any(|e| e.from_id == sfid && e.to_id == init_id && e.kind == RelationshipKind::Contains)
    );
}
