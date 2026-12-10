//! Targeted regression tests for Wave 3 (`ce-semantics`) correctness, UTF-8 safety,
//! `typed_bridge` contract integrity, and overfitting removal.

use ce_ontology::{
    EndpointProtocol, EndpointVerb, NodeData, NodeKind, RelationshipKind, TypeKind,
};
use ce_semantics::canonical::{
    DsnCanonicalParser, DsnDialect, RouteCanonicalParser, RouteDialect, TopicCanonicalParser,
    TopicDialect,
};
use ce_semantics::dotnet::CSharpSemantics;
use ce_semantics::js::hooks::apply_ts_uast_semantics;
use ce_semantics::php::hooks::apply_php_uast_semantics;
use ce_semantics::rust::libraries::{clean_aws_topic_or_queue_name, expand_use_tree};
use ce_semantics::sql::extract_sql_ddl_relations;
use ce_semantics::typed_bridge::{
    apply_uast_hook_typed, classify_config_kv_entry, convert_parsed_file_delta,
};
use ce_semantics::{
    CallArg, CallSite, ExtractedEdge, ExtractedNode, FileSemantics, ParsedFile,
    SemanticFileContext, UastExtractOutput, ids,
};
use ce_uast::{
    FunctionSyntaxKind, NodePayload, NodeRange, SourceSlice, SyntaxModifiers, TextSpan,
    TypeSyntaxKind, UastArena,
};
use serde_json::json;

#[test]
fn canonical_utf8_prefixes_do_not_panic_and_wildcard_type_compat_is_left_aligned() {
    // Multi-byte UTF-8 inputs whose char boundaries don't align with byte indices 5/8/9.
    let _ = TopicCanonicalParser::parse("日本語トピック名", TopicDialect::Auto);
    let _ = TopicCanonicalParser::parse("проверка/топик", TopicDialect::Auto);
    let _ = DsnCanonicalParser::parse("жбаза", DsnDialect::Auto, None);

    // Left-aligned wildcard route check: `42` (int) must NOT match `{id:uuid}` before wildcard.
    let caller = RouteCanonicalParser::parse("/users/42/files/a/b", RouteDialect::OutboundClient, None);
    let ep_uuid = RouteCanonicalParser::parse("/users/{id:uuid}/files/{*path}", RouteDialect::AspNet, None);
    let ep_int = RouteCanonicalParser::parse("/users/{id:int}/files/{*path}", RouteDialect::AspNet, None);
    assert!(!RouteCanonicalParser::are_routes_type_compatible(&caller, &ep_uuid));
    assert!(RouteCanonicalParser::are_routes_type_compatible(&caller, &ep_int));
}

#[test]
fn rust_libraries_handle_multibyte_utf8_without_panic_or_corruption() {
    // Prefix/suffix byte slicing must never panic on multi-byte UTF-8.
    let _ = clean_aws_topic_or_queue_name("проверка_очереди");
    let _ = clean_aws_topic_or_queue_name("тест");

    // `expand_use_tree` must preserve multi-byte UTF-8 characters (never `bytes[i] as char`).
    let expanded = expand_use_tree("crate::модуль::{альфа as a, бета}");
    assert_eq!(expanded, vec!["crate::модуль::альфа", "crate::модуль::бета"]);
}

#[test]
fn sql_ddl_end_if_and_end_case_do_not_truncate_procedure_body() {
    let sql = r#"
CREATE PROCEDURE sync_orders()
BEGIN
    IF active = 1 THEN
        SELECT * FROM staging_orders;
    END IF;
    CASE mode
        WHEN 1 THEN
            SELECT * FROM archive_orders;
    END CASE;
    INSERT INTO audit_log (msg) VALUES ('done');
END;
"#;
    let rels = extract_sql_ddl_relations(sql);
    let tables: Vec<(&str, RelationshipKind)> = rels
        .proc_table_ops
        .iter()
        .map(|(_, _, t, rel)| (t.as_str(), *rel))
        .collect();
    assert!(
        tables.contains(&("staging_orders", RelationshipKind::ReadsFrom)),
        "expected staging_orders read; got {tables:?}"
    );
    assert!(
        tables.contains(&("archive_orders", RelationshipKind::ReadsFrom)),
        "expected archive_orders read after END IF; got {tables:?}"
    );
    assert!(
        tables.contains(&("audit_log", RelationshipKind::WritesTo)),
        "expected audit_log write after END CASE; got {tables:?}"
    );
}

#[test]
fn typed_bridge_preserves_member_package_cloud_exposes_and_protocols() {
    let mut pf = ParsedFile::new("infra/main.tf", "terraform");
    let file_id = ids::file_id("infra/main.tf");
    let pkg_id = ids::package_id("terraform", "hashicorp/aws");
    let var_id = ids::member_id("infra/main.tf", "var.region");
    let cr_id = ids::symbol_id("infra/main.tf", NodeKind::CloudResource, "aws_apigw.main");
    let ep_cloud_id = ids::endpoint_id("infra", "GET", "/cloud");
    let ep_grpc_id = ids::endpoint_id("svc", "GRPC", "/orders.OrderService/Get");
    let xaml_id = ids::type_id("Views/Main.xaml", "MainView");
    let counter_id = "ws:counter:bytes".to_owned();

    pf.add_node(
        ExtractedNode::new(&pkg_id, NodeKind::Package, "hashicorp/aws")
            .with_prop("ecosystem", json!("terraform"))
            .with_prop("version", json!("~> 5.0")),
    );
    pf.add_node(
        ExtractedNode::new(&var_id, NodeKind::Member, "var.region")
            .with_prop("member_kind", json!("variable"))
            .with_prop("variable_type", json!("string")),
    );
    pf.add_node(
        ExtractedNode::new(&cr_id, NodeKind::CloudResource, "aws_apigw.main")
            .with_prop("provider", json!("aws")),
    );
    pf.add_node(
        ExtractedNode::new(&ep_cloud_id, NodeKind::Endpoint, "GET /cloud")
            .with_prop("http_method", json!("GET"))
            .with_prop("route", json!("/cloud")),
    );
    pf.add_node(
        ExtractedNode::new(&ep_grpc_id, NodeKind::Endpoint, "GRPC /orders.OrderService/Get")
            .with_prop("http_method", json!("GRPC"))
            .with_prop("route", json!("/orders.OrderService/Get")),
    );
    pf.add_node(
        ExtractedNode::new(&xaml_id, NodeKind::Type, "MainView")
            .with_prop("type_kind", json!("xaml_view")),
    );
    pf.add_node(
        ExtractedNode::new(&counter_id, NodeKind::Counter, "bytes")
            .with_prop("value", json!(5_000_000_000u64)),
    );
    pf.add_edge(ExtractedEdge::new(&file_id, &pkg_id, RelationshipKind::DependsOn));
    pf.add_edge(ExtractedEdge::new(&file_id, &var_id, RelationshipKind::Contains));
    pf.add_edge(ExtractedEdge::new(&cr_id, &ep_cloud_id, RelationshipKind::Exposes));
    pf.add_edge(ExtractedEdge::new(&file_id, &ep_grpc_id, RelationshipKind::Exposes));

    let delta = convert_parsed_file_delta(pf, 0, 0, 0);

    assert!(delta.nodes.iter().any(|n| n.id == pkg_id && matches!(n.data, NodeData::Package(_))));
    assert!(delta.nodes.iter().any(|n| n.id == var_id && matches!(n.data, NodeData::Member(_))));

    // CloudResource -[:Exposes]-> Endpoint MUST NOT be flipped to ExposedBy.
    assert!(
        delta.edges.iter().any(|e| {
            e.from_id == cr_id && e.to_id == ep_cloud_id && e.kind == RelationshipKind::Exposes
        }),
        "CloudResource -[:Exposes]-> Endpoint must remain Exposes; got {:?}",
        delta.edges
    );
    // File -[:Exposes]-> Endpoint MUST be flipped to Endpoint -[:ExposedBy]-> File.
    assert!(
        delta.edges.iter().any(|e| {
            e.from_id == ep_grpc_id && e.to_id == file_id && e.kind == RelationshipKind::ExposedBy
        }),
        "File -[:Exposes]-> Endpoint must flip to ExposedBy; got {:?}",
        delta.edges
    );

    // GRPC verb must infer EndpointProtocol::Grpc + EndpointVerb::Rpc (not REST + GET).
    let grpc_node = delta
        .nodes
        .iter()
        .find(|n| n.id == ep_grpc_id)
        .expect("grpc endpoint");
    let NodeData::Endpoint(ep) = &grpc_node.data else {
        panic!("expected Endpoint");
    };
    assert_eq!(ep.protocol, EndpointProtocol::Grpc);
    assert_eq!(ep.http_method, EndpointVerb::Rpc);

    // xaml_view -> TypeKind::View (not Class).
    let xaml_node = delta.nodes.iter().find(|n| n.id == xaml_id).expect("xaml node");
    let NodeData::Type(tp) = &xaml_node.data else {
        panic!("expected Type");
    };
    assert_eq!(tp.kind, TypeKind::View);

    // u64 counter must not truncate at u32::MAX.
    let counter_node = delta
        .nodes
        .iter()
        .find(|n| n.id == counter_id)
        .expect("counter node");
    let NodeData::Counter(cp) = &counter_node.data else {
        panic!("expected Counter");
    };
    assert_eq!(cp.value, 5_000_000_000u64);

    // Config KV: generic `url` leaf scoped by project & key; `striped` is NOT Stripe.
    let db_a = classify_config_kv_entry(
        "billing",
        "billing/application.yml",
        "spring.datasource.url",
        "jdbc:postgresql://db/billing",
        1,
    )
    .expect("db node");
    let db_b = classify_config_kv_entry(
        "orders",
        "orders/application.yml",
        "spring.datasource.url",
        "jdbc:postgresql://db/orders",
        1,
    )
    .expect("db node");
    assert_ne!(db_a.id, db_b.id, "generic .url DBs in different projects must not collide");
    assert_ne!(db_a.id, "db:url");

    assert!(
        classify_config_kv_entry("web", "app.json", "ui.table.striped", "true", 1).is_none(),
        "ui.table.striped must not be misclassified as Stripe"
    );
    assert!(
        classify_config_kv_entry("web", "app.json", "payments.stripe.publicKey", "pk_test_123", 1)
            .is_some(),
        "payments.stripe.publicKey should classify as Stripe"
    );
}

#[test]
fn csharp_static_main_emits_entrypoint_under_apply_uast_hook_typed() {
    let src = "class Program { public static void Main(string[] args) {} }";
    let mut arena = UastArena::with_capacity(8);
    let main_pos = src.find("Main").expect("Main in src");
    let prog_pos = src.find("Program").expect("Program in src");
    let main_fn = arena.alloc(
        TextSpan {
            start_byte: main_pos as u32,
            end_byte: (main_pos + 4) as u32,
            start_line: 0,
            start_col: main_pos as u32,
            end_line: 0,
            end_col: (main_pos + 4) as u32,
        },
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Method,
            name: SourceSlice::new(main_pos, main_pos + 4),
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers(SyntaxModifiers::PUBLIC.0 | SyntaxModifiers::STATIC.0),
            annotations: NodeRange::EMPTY,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body: None,
        },
    );
    let members = arena.push_children(&[main_fn]);
    let prog_type = arena.alloc(
        TextSpan {
            start_byte: 0,
            end_byte: src.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: 0,
            end_col: src.len() as u32,
        },
        NodePayload::TypeDeclaration {
            kind: TypeSyntaxKind::Class,
            name: SourceSlice::new(prog_pos, prog_pos + 7),
            modifiers: SyntaxModifiers::default(),
            annotations: NodeRange::EMPTY,
            base_types: NodeRange::EMPTY,
            members,
        },
    );
    let doc_kids = arena.push_children(&[prog_type]);
    let root = arena.alloc(TextSpan::EMPTY, NodePayload::Document { children: doc_kids });

    let mut ctx = SemanticFileContext::new("Program.cs", src);
    ctx.project_name = Some("OrdersApp");
    let delta = apply_uast_hook_typed(
        &CSharpSemantics,
        &arena,
        root,
        &ctx,
        FileSemantics::default(),
        Vec::new(),
    );

    assert!(
        delta
            .nodes
            .iter()
            .any(|n| n.kind() == NodeKind::EntryPoint && n.name == "Main"),
        "expected EntryPoint(Main) under apply_uast_hook_typed; got {:?}",
        delta.nodes
    );
    assert!(
        delta
            .edges
            .iter()
            .any(|e| e.kind == RelationshipKind::HasEntrypoint),
        "expected HasEntrypoint edge"
    );
    assert!(
        delta
            .edges
            .iter()
            .any(|e| e.kind == RelationshipKind::ImplementedBy),
        "expected ImplementedBy edge to Program.Main"
    );
}

#[test]
fn php_hook_drops_mreg_and_uses_any_for_wp_rest_route() {
    let mut arena = UastArena::with_capacity(4);
    let kids = arena.push_children(&[]);
    let root = arena.alloc(TextSpan::EMPTY, NodePayload::Document { children: kids });
    let ctx = SemanticFileContext::new("plugin.php", "");
    let mut out = UastExtractOutput {
        parsed: ParsedFile::new("plugin.php", "php"),
        imports: Vec::new(),
        semantics: FileSemantics {
            calls: vec![
                CallSite {
                    receiver: "$client",
                    method: "sendCommand",
                    full_callee: "$client->sendCommand",
                    args: vec![CallArg {
                        raw: "'PING'",
                        string_value: Some("PING".to_owned()),
                        is_numeric: false,
                    }],
                    line: 3,
                    col: 1,
                    enclosing_id: "fn:run".to_owned(),
                },
                CallSite {
                    receiver: "",
                    method: "register_rest_route",
                    full_callee: "register_rest_route",
                    args: vec![
                        CallArg {
                            raw: "'myplugin/v1'",
                            string_value: Some("myplugin/v1".to_owned()),
                            is_numeric: false,
                        },
                        CallArg {
                            raw: "'/items'",
                            string_value: Some("/items".to_owned()),
                            is_numeric: false,
                        },
                    ],
                    line: 5,
                    col: 1,
                    enclosing_id: "fn:init".to_owned(),
                },
            ],
            ..Default::default()
        },
        is_test: false,
        file_namespace: None,
        first_top_level_stmt_line: None,
    };

    apply_php_uast_semantics(&arena, root, &ctx, &mut out);

    assert!(
        !out.parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name.contains("MREG")),
        "proprietary MREG must not be emitted"
    );
    let wp_ep = out
        .parsed
        .nodes
        .iter()
        .find(|n| n.kind == NodeKind::Endpoint && n.name.contains("/myplugin/v1/items"))
        .expect("wordpress rest endpoint");
    assert_eq!(wp_ep.prop("http_method"), Some(&json!("ANY")));
}

#[test]
fn js_hook_bigquery_read_is_not_insert_and_non_svelte_mount_is_ignored() {
    let mut arena = UastArena::with_capacity(4);
    let kids = arena.push_children(&[]);
    let root = arena.alloc(TextSpan::EMPTY, NodePayload::Document { children: kids });
    let ctx = SemanticFileContext::new("analytics.ts", "");
    let mut out = UastExtractOutput {
        parsed: ParsedFile::new("analytics.ts", "typescript"),
        imports: vec!["express".to_owned(), "@google-cloud/bigquery".to_owned()],
        semantics: FileSemantics {
            calls: vec![
                CallSite {
                    receiver: "app",
                    method: "mount",
                    full_callee: "app.mount",
                    args: vec![CallArg {
                        raw: "'/admin'",
                        string_value: Some("/admin".to_owned()),
                        is_numeric: false,
                    }],
                    line: 4,
                    col: 1,
                    enclosing_id: "ws:f:analytics.ts".to_owned(),
                },
                CallSite {
                    receiver: "bigquery.dataset('prod')",
                    method: "table",
                    full_callee: "bigquery.dataset('prod').table",
                    args: vec![CallArg {
                        raw: "'events'",
                        string_value: Some("events".to_owned()),
                        is_numeric: false,
                    }],
                    line: 10,
                    col: 1,
                    enclosing_id: "fn:readEvents".to_owned(),
                },
                CallSite {
                    receiver: "tbl",
                    method: "getRows",
                    full_callee: "tbl.getRows",
                    args: vec![],
                    line: 11,
                    col: 1,
                    enclosing_id: "fn:readEvents".to_owned(),
                },
            ],
            ..Default::default()
        },
        is_test: false,
        file_namespace: None,
        first_top_level_stmt_line: None,
    };

    apply_ts_uast_semantics(&arena, root, &ctx, &mut out);

    assert!(
        !out.parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::EntryPoint && n.name == "Mount"),
        "Express app.mount must not emit Frontend::Mount EntryPoint"
    );
    assert!(
        out.parsed
            .edges
            .iter()
            .any(|e| e.from_id == "fn:readEvents" && e.kind == RelationshipKind::ReadsFrom),
        "BigQuery read must emit ReadsFrom"
    );
    assert!(
        !out.parsed
            .edges
            .iter()
            .any(|e| e.from_id == "fn:readEvents" && e.kind == RelationshipKind::WritesTo),
        "BigQuery read must not fabricate WritesTo"
    );
}
