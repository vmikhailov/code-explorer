//! Tier-5 canonical route/topic/table/DSN/RPC bijection tests ported from
//! `CodeExplorer.Tests/RouteCanonicalBijectionTests.cs` (45 test cases).

use rustc_hash::FxHashMap;

use ce_parser_sdk::ParserId;
use ce_semantics::canonical::{
    DsnCanonicalParser, DsnDialect, RouteCanonicalParser, RouteDialect, RpcCanonicalParser,
    RpcDialect, TableCanonicalParser, TableDialect, TopicCanonicalParser, TopicDialect,
};
use ce_semantics::{DefaultLanguageSemantics, SemanticFileContext, extract_from_uast};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, LiteralSyntaxKind, NodePayload,
    NodeRange, ParameterPassingMode, SourceSlice, SyntaxModifiers, TextSpan, TypeRefKind,
    UastArena,
};

fn assert_route_bijection(raw_dialect_route: &str, dialect: RouteDialect, expected_canonical: &str) {
    // 1. Parse raw dialect route -> Canonical
    let parsed = RouteCanonicalParser::parse(raw_dialect_route, dialect, None);
    assert_eq!(parsed.canonical_template, expected_canonical);

    // 2. Format CanonicalRoute struct back to source dialect == raw_dialect_route
    let restored_from_struct = RouteCanonicalParser::format(&parsed, dialect);
    assert_eq!(restored_from_struct, raw_dialect_route);

    // 3. String-to-string bijection: FromCanonical(ToCanonical(raw, dialect), dialect) == raw
    let canonical_str = RouteCanonicalParser::to_canonical(raw_dialect_route, dialect, None);
    assert_eq!(canonical_str, expected_canonical);

    let restored_from_string = RouteCanonicalParser::from_canonical(&canonical_str, dialect);
    assert_eq!(restored_from_string, raw_dialect_route);

    // 4. Reverse direction: ToCanonical(FromCanonical(canonical, dialect), dialect) == canonical
    let round_tripped_canonical = RouteCanonicalParser::to_canonical(&restored_from_string, dialect, None);
    assert_eq!(round_tripped_canonical, expected_canonical);
}

macro_rules! route_bijection_tests {
    ($( $name:ident : $raw:expr, $dialect:expr, $expected:expr ; )*) => {
        $(
            #[test]
            fn $name() {
                assert_route_bijection($raw, $dialect, $expected);
            }
        )*
    };
}

route_bijection_tests! {
    parse_and_format_aspnet_guid_int:
        "/users/{id:guid}/orders/{orderId:int}", RouteDialect::AspNet, "/users/{id:uuid}/orders/{orderId:int}";
    parse_and_format_aspnet_untyped:
        "/users/{id}/orders", RouteDialect::AspNet, "/users/{id}/orders";
    parse_and_format_aspnet_wildcard:
        "/files/{*slug}", RouteDialect::AspNet, "/files/{*slug:path}";
    parse_and_format_aspnet_bool_float:
        "/api/v1/campaigns/{id:bool}/items/{price:float}", RouteDialect::AspNet, "/api/v1/campaigns/{id:bool}/items/{price:float}";
    parse_and_format_aspnet_datetime_alpha:
        "/events/{dt:datetime}/{slug:alpha}", RouteDialect::AspNet, "/events/{dt:date}/{slug:string}";
    parse_and_format_colon_untyped:
        "/users/:id/orders/:orderId", RouteDialect::ColonParam, "/users/{id}/orders/{orderId}";
    parse_and_format_colon_typed:
        "/users/:id(int)/orders/:orderId(uuid)", RouteDialect::ColonParam, "/users/{id:int}/orders/{orderId:uuid}";
    parse_and_format_colon_wildcard:
        "/files/*filepath", RouteDialect::ColonParam, "/files/{*filepath:path}";
    parse_and_format_flask_int_uuid:
        "/users/<int:user_id>/orders/<uuid:order_id>", RouteDialect::FlaskAngle, "/users/{user_id:int}/orders/{order_id:uuid}";
    parse_and_format_flask_untyped:
        "/users/<user_id>", RouteDialect::FlaskAngle, "/users/{user_id}";
    parse_and_format_flask_path:
        "/static/<path:subpath>", RouteDialect::FlaskAngle, "/static/{*subpath:path}";
    parse_and_format_flask_float_string:
        "/metrics/<float:threshold>/<string:tag>", RouteDialect::FlaskAngle, "/metrics/{threshold:float}/{tag:string}";
    parse_and_format_next_untyped:
        "/users/[id]/orders/[orderId]", RouteDialect::NextBracket, "/users/{id}/orders/{orderId}";
    parse_and_format_next_catchall:
        "/docs/[...slug]", RouteDialect::NextBracket, "/docs/{*slug:path}";
    parse_and_format_next_typed:
        "/items/[id:int]", RouteDialect::NextBracket, "/items/{id:int}";
    parse_and_format_outbound_int:
        "/users/42/orders", RouteDialect::OutboundClient, "/users/{=42:int}/orders";
    parse_and_format_outbound_uuid:
        "/users/550e8400-e29b-41d4-a716-446655440000/orders", RouteDialect::OutboundClient, "/users/{=550e8400-e29b-41d4-a716-446655440000:uuid}/orders";
    parse_and_format_outbound_interpolated_and_int:
        "/users/${userId}/orders/42", RouteDialect::OutboundClient, "/users/{userId}/orders/{=42:int}";
    parse_and_format_outbound_date_bool_float:
        "/reports/2026-11-25/active/true/score/98.5", RouteDialect::OutboundClient, "/reports/{=2026-11-25:date}/active/{=true:bool}/score/{=98.5:float}";
    parse_and_format_canonical_identity:
        "/users/{id:uuid}/orders/{orderId:int}", RouteDialect::Canonical, "/users/{id:uuid}/orders/{orderId:int}";
}

#[test]
fn parse_static_segments_never_mutates_singular_plural_or_delimiters() {
    let plural_route = RouteCanonicalParser::parse("/users/:id/orders", RouteDialect::ColonParam, None);
    let singular_route = RouteCanonicalParser::parse("/user/:id/orders", RouteDialect::ColonParam, None);

    assert_eq!(plural_route.canonical_template, "/users/{id}/orders");
    assert_eq!(singular_route.canonical_template, "/user/{id}/orders");

    assert_eq!(plural_route.canonical_shape, "/users/{}/orders");
    assert_eq!(singular_route.canonical_shape, "/user/{}/orders");
    assert_ne!(plural_route.canonical_shape, singular_route.canonical_shape);

    let hyphen_route = RouteCanonicalParser::parse(
        "/api/v1/user-profiles/:profile_id/min-bid",
        RouteDialect::ColonParam,
        None,
    );
    assert_eq!(
        hyphen_route.canonical_template,
        "/api/v1/user-profiles/{profile_id}/min-bid"
    );
    assert_eq!(
        hyphen_route.canonical_shape,
        "/api/v1/user-profiles/{}/min-bid"
    );
    assert_eq!(
        RouteCanonicalParser::from_canonical(&hyphen_route.canonical_template, RouteDialect::ColonParam),
        "/api/v1/user-profiles/:profile_id/min-bid"
    );
}

#[test]
fn parse_cross_dialect_same_route_produces_identical_canonical_route_and_shape() {
    let asp_net = RouteCanonicalParser::parse("/users/{id:int}/orders", RouteDialect::AspNet, None);
    let express = RouteCanonicalParser::parse("/users/:id(int)/orders", RouteDialect::ColonParam, None);
    let flask = RouteCanonicalParser::parse("/users/<int:id>/orders", RouteDialect::FlaskAngle, None);
    let next_js = RouteCanonicalParser::parse("/users/[id:int]/orders", RouteDialect::NextBracket, None);
    let client_call = RouteCanonicalParser::parse("/users/42/orders", RouteDialect::OutboundClient, None);

    assert_eq!(asp_net.canonical_template, "/users/{id:int}/orders");
    assert_eq!(express.canonical_template, "/users/{id:int}/orders");
    assert_eq!(flask.canonical_template, "/users/{id:int}/orders");
    assert_eq!(next_js.canonical_template, "/users/{id:int}/orders");
    assert_eq!(client_call.canonical_template, "/users/{=42:int}/orders");

    assert_eq!(asp_net.canonical_shape, "/users/{}/orders");
    assert_eq!(express.canonical_shape, "/users/{}/orders");
    assert_eq!(flask.canonical_shape, "/users/{}/orders");
    assert_eq!(next_js.canonical_shape, "/users/{}/orders");
    assert_eq!(client_call.canonical_shape, "/users/{}/orders");

    assert_eq!(asp_net.typed_shape, "/users/{:int}/orders");
    assert_eq!(express.typed_shape, "/users/{:int}/orders");
    assert_eq!(flask.typed_shape, "/users/{:int}/orders");
    assert_eq!(next_js.typed_shape, "/users/{:int}/orders");
    assert_eq!(client_call.typed_shape, "/users/{:int}/orders");
}

#[test]
fn parse_with_handler_parameter_types_enriches_untyped_route_parameters() {
    let mut handler_types = FxHashMap::default();
    handler_types.insert(
        "id".to_owned(),
        RouteCanonicalParser::map_language_type_to_route_param_type("System.Guid", None),
    );
    handler_types.insert(
        "orderId".to_owned(),
        RouteCanonicalParser::map_language_type_to_route_param_type("int64", None),
    );

    let parsed = RouteCanonicalParser::parse(
        "/users/:id/orders/:orderId",
        RouteDialect::ColonParam,
        Some(&handler_types),
    );
    assert_eq!(
        parsed.canonical_template,
        "/users/{id:uuid}/orders/{orderId:int}"
    );
    assert_eq!(parsed.typed_shape, "/users/{:uuid}/orders/{:int}");
}

#[test]
fn type_compatibility_disambiguates_typed_endpoint_overloads() {
    let score_int_against_int =
        RouteCanonicalParser::score_endpoint_match("/users/42", Some("GET"), "/users/{id:int}", Some("GET"));
    let score_int_against_uuid =
        RouteCanonicalParser::score_endpoint_match("/users/42", Some("GET"), "/users/{id:guid}", Some("GET"));
    assert!(score_int_against_int > 75.0, "score={score_int_against_int}");
    assert_eq!(score_int_against_uuid, 0.0);

    let uuid_call = "/users/550e8400-e29b-41d4-a716-446655440000";
    let score_uuid_against_uuid =
        RouteCanonicalParser::score_endpoint_match(uuid_call, Some("GET"), "/users/{id:guid}", Some("GET"));
    let score_uuid_against_int =
        RouteCanonicalParser::score_endpoint_match(uuid_call, Some("GET"), "/users/{id:int}", Some("GET"));
    assert!(score_uuid_against_uuid > 75.0, "score={score_uuid_against_uuid}");
    assert_eq!(score_uuid_against_int, 0.0);

    let ext_int = RouteCanonicalParser::parse("/users/42", RouteDialect::OutboundClient, None);
    let ep_int = RouteCanonicalParser::parse("/users/{id:int}", RouteDialect::AspNet, None);
    let ep_uuid = RouteCanonicalParser::parse("/users/{id:guid}", RouteDialect::AspNet, None);

    assert!(RouteCanonicalParser::is_canonical_route_match(&ext_int, &ep_int));
    assert!(!RouteCanonicalParser::is_canonical_route_match(&ext_int, &ep_uuid));
}

#[test]
fn canonical_parser_and_shape_hash_join_disambiguates_2000_endpoints() {
    const ENDPOINT_COUNT: usize = 2000;
    const CALL_COUNT: usize = 1000;

    let mut endpoints_by_shape: FxHashMap<String, Vec<(usize, ce_semantics::canonical::CanonicalRoute)>> =
        FxHashMap::default();
    for i in 0..ENDPOINT_COUNT {
        let route_template = format!("/api/v1/resource-{i}/{{id:int}}/items/{{itemId:guid}}");
        let parsed = RouteCanonicalParser::parse(&route_template, RouteDialect::AspNet, None);
        endpoints_by_shape
            .entry(parsed.canonical_shape.clone())
            .or_default()
            .push((i, parsed));
    }

    let mut hash_matches = 0usize;
    for i in 0..CALL_COUNT {
        let target_idx = (i * 2) % ENDPOINT_COUNT;
        let call_path = format!(
            "/api/v1/resource-{target_idx}/{}/items/550e8400-e29b-41d4-a716-446655440000",
            i + 1
        );
        let parsed_call = RouteCanonicalParser::parse(&call_path, RouteDialect::OutboundClient, None);
        let score_direct = RouteCanonicalParser::score_endpoint_match(
            &call_path,
            Some("GET"),
            &format!("/api/v1/resource-{target_idx}/{{id:int}}/items/{{itemId:guid}}"),
            Some("GET"),
        );
        assert!(score_direct > 75.0);

        if let Some(cands) = endpoints_by_shape.get(&parsed_call.canonical_shape) {
            for (_, ep) in cands {
                if RouteCanonicalParser::are_routes_type_compatible(&parsed_call, ep) {
                    hash_matches += 1;
                }
            }
        }
    }

    assert_eq!(hash_matches, CALL_COUNT);
}

#[test]
fn phase2_multi_language_outbound_ast_preserves_variable_names_and_types_in_canonical_route() {
    fn extract_canonical_from_uast(
        parser_id: &'static str,
        file_path: &str,
        fn_name: &str,
        params: &[(&str, &str)],
        callee_expr: &str,
        route_tpl: &str,
        dialect: RouteDialect,
    ) -> ce_semantics::canonical::CanonicalRoute {
        let mut src_buf = String::new();
        let mut push_slice = |s: &str| -> SourceSlice {
            let start = src_buf.len();
            src_buf.push_str(s);
            let end = src_buf.len();
            src_buf.push(' ');
            SourceSlice::new(start, end)
        };

        let mut arena = UastArena::with_capacity(32);
        let mut param_ids = Vec::new();
        for &(pname, ptype) in params {
            let pn = push_slice(pname);
            let tn = push_slice(ptype);
            let tr = arena.alloc(
                TextSpan::EMPTY,
                NodePayload::TypeReference {
                    kind: TypeRefKind::Named,
                    name: tn,
                    type_args: NodeRange::EMPTY,
                },
            );
            let p_id = arena.alloc(
                TextSpan::EMPTY,
                NodePayload::ParameterDeclaration {
                    name: pn,
                    modifiers: SyntaxModifiers::default(),
                    passing_mode: ParameterPassingMode::Value,
                    type_ref: Some(tr),
                    default_value: None,
                    pattern: None,
                    annotations: NodeRange::EMPTY,
                },
            );
            param_ids.push(p_id);
        }
        let param_range = arena.push_children(&param_ids);

        let lit_slice = push_slice(route_tpl);
        let lit_id = arena.alloc(
            TextSpan::EMPTY,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: lit_slice,
            },
        );
        let arg_id = arena.alloc(
            TextSpan::EMPTY,
            NodePayload::Argument {
                name: SourceSlice::EMPTY,
                expression: Some(lit_id),
            },
        );
        let arg_range = arena.push_children(&[arg_id]);
        let meth = push_slice(callee_expr);
        let call_id = arena.alloc(
            TextSpan::EMPTY,
            NodePayload::CallExpression {
                kind: CallSyntaxKind::Method,
                semantics: CallValueSemantics::None,
                callee: None,
                receiver: SourceSlice::EMPTY,
                method: meth,
                arguments: arg_range,
            },
        );
        let stmts = arena.push_children(&[call_id]);
        let body_id = arena.alloc(
            TextSpan::EMPTY,
            NodePayload::BlockStatement {
                statements: stmts,
                has_comment: false,
            },
        );
        let f_slice = push_slice(fn_name);
        let fn_id = arena.alloc(
            TextSpan::EMPTY,
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Function,
                name: f_slice,
                receiver_type: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations: NodeRange::EMPTY,
                parameters: param_range,
                return_type: None,
                body: Some(body_id),
            },
        );
        let doc_kids = arena.push_children(&[fn_id]);
        let root = arena.alloc(TextSpan::EMPTY, NodePayload::Document { children: doc_kids });

        let sem = DefaultLanguageSemantics(ParserId(parser_id));
        let ctx = SemanticFileContext::new(file_path, &src_buf);
        let out = extract_from_uast(&arena, root, &ctx, &sem);

        let mut handler_types = FxHashMap::default();
        for p in &out.parsed.fn_params {
            if !p.data_type.is_empty() {
                handler_types.insert(
                    p.name.clone(),
                    RouteCanonicalParser::map_language_type_to_route_param_type(&p.data_type, None),
                );
            }
        }
        RouteCanonicalParser::parse(route_tpl, dialect, Some(&handler_types))
    }

    // 1. Python f-string with UUID parameter
    let py = extract_canonical_from_uast(
        "python",
        "client.py",
        "get_bundle",
        &[("bundle_id", "UUID")],
        "requests.get",
        "/api/v1/bundles/{bundle_id}",
        RouteDialect::OutboundClient,
    );
    assert_eq!(py.canonical_template, "/api/v1/bundles/{bundle_id:uuid}");
    assert_eq!(py.canonical_shape, "/api/v1/bundles/{}");

    // 2. Go fmt.Sprintf with string & int64 parameters
    let go = extract_canonical_from_uast(
        "go",
        "client.go",
        "GetOrder",
        &[("bundleId", "string"), ("orderId", "int64")],
        "http.Get",
        "/api/v1/bundles/${bundleId}/orders/${orderId}",
        RouteDialect::OutboundClient,
    );
    assert_eq!(
        go.canonical_template,
        "/api/v1/bundles/{bundleId:string}/orders/{orderId:int}"
    );
    assert_eq!(go.canonical_shape, "/api/v1/bundles/{}/orders/{}");

    // 3. C# interpolated string with Guid parameter
    let cs = extract_canonical_from_uast(
        "csharp",
        "BundleClient.cs",
        "GetBundleAsync",
        &[("bundleId", "Guid")],
        "client.GetAsync",
        "/api/v1/bundles/{bundleId}",
        RouteDialect::OutboundClient,
    );
    assert_eq!(cs.canonical_template, "/api/v1/bundles/{bundleId:uuid}");
    assert_eq!(cs.canonical_shape, "/api/v1/bundles/{}");

    // 4. Java RestTemplate with String parameter
    let java = extract_canonical_from_uast(
        "java",
        "OrderClient.java",
        "getOrder",
        &[("orderId", "String")],
        "restTemplate.getForObject",
        "/api/v1/orders/${orderId}",
        RouteDialect::OutboundClient,
    );
    assert_eq!(java.canonical_template, "/api/v1/orders/{orderId:string}");
    assert_eq!(java.canonical_shape, "/api/v1/orders/{}");

    // 5. TypeScript template string with number parameter
    let ts = extract_canonical_from_uast(
        "typescript",
        "client.ts",
        "fetchUserOrders",
        &[("userId", "number")],
        "axios.get",
        "/users/${userId}/orders",
        RouteDialect::OutboundClient,
    );
    assert_eq!(ts.canonical_template, "/users/{userId:int}/orders");
    assert_eq!(ts.canonical_shape, "/users/{}/orders");
}

fn assert_topic_bijection(raw_topic: &str, dialect: TopicDialect, expected_canonical: &str) {
    let canonical = TopicCanonicalParser::to_canonical(raw_topic, dialect);
    assert_eq!(canonical, expected_canonical);

    let restored = TopicCanonicalParser::from_canonical(&canonical, dialect);
    assert_eq!(restored, raw_topic);

    let re_canonical = TopicCanonicalParser::to_canonical(&restored, dialect);
    assert_eq!(re_canonical, canonical);
}

#[test]
fn phase4_topic_plain_bijection() {
    assert_topic_bijection("orders.created", TopicDialect::Plain, "topic:orders.created");
}

#[test]
fn phase4_topic_gcp_pubsub_topic_bijection() {
    assert_topic_bijection(
        "projects/acme-prod/topics/orders.created",
        TopicDialect::GcpPubSubTopic,
        "topic://gcp/acme-prod/topics/orders.created",
    );
}

#[test]
fn phase4_topic_gcp_pubsub_subscription_bijection() {
    assert_topic_bijection(
        "projects/acme-prod/subscriptions/orders-worker",
        TopicDialect::GcpPubSubSubscription,
        "topic://gcp/acme-prod/subscriptions/orders-worker",
    );
}

#[test]
fn phase4_topic_aws_arn_bijection() {
    assert_topic_bijection(
        "arn:aws:sns:us-east-1:123456789012:orders-created",
        TopicDialect::AwsArn,
        "topic://aws/sns/us-east-1/123456789012/orders-created",
    );
}

#[test]
fn phase4_topic_canonical_bijection() {
    assert_topic_bijection(
        "topic://gcp/{projectId:string}/topics/orders.created",
        TopicDialect::Canonical,
        "topic://gcp/{projectId:string}/topics/orders.created",
    );
}

fn assert_table_bijection(raw_table: &str, dialect: TableDialect, expected_canonical: &str) {
    let canonical = TableCanonicalParser::to_canonical(raw_table, dialect, None);
    assert_eq!(canonical, expected_canonical);

    let restored = TableCanonicalParser::from_canonical(&canonical, dialect);
    assert_eq!(restored, raw_table);

    let re_canonical = TableCanonicalParser::to_canonical(&restored, dialect, None);
    assert_eq!(re_canonical, canonical);
}

#[test]
fn phase4_table_tsql_schema_bijection() {
    assert_table_bijection("[dbo].[UserOrders]", TableDialect::TSqlBracket, "table:dbo.UserOrders");
}

#[test]
fn phase4_table_tsql_unqualified_bijection() {
    assert_table_bijection("[UserOrders]", TableDialect::TSqlBracket, "table:UserOrders");
}

#[test]
fn phase4_table_ansi_double_quote_bijection() {
    assert_table_bijection(
        "\"public\".\"user_orders\"",
        TableDialect::AnsiDoubleQuote,
        "table:public.user_orders",
    );
}

#[test]
fn phase4_table_mysql_backtick_bijection() {
    assert_table_bijection(
        "`shop_db`.`user_orders`",
        TableDialect::MySqlBacktick,
        "table:shop_db.user_orders",
    );
}

#[test]
fn phase4_table_plain_bijection() {
    assert_table_bijection("public.user_orders", TableDialect::Plain, "table:public.user_orders");
}

#[test]
fn phase4_table_canonical_bijection() {
    assert_table_bijection("table:dbo.UserOrders", TableDialect::Canonical, "table:dbo.UserOrders");
}

fn assert_dsn_bijection(raw_dsn: &str, dialect: DsnDialect, expected_canonical: &str) {
    let canonical = DsnCanonicalParser::to_canonical(raw_dsn, dialect, None);
    assert_eq!(canonical, expected_canonical);

    let restored = DsnCanonicalParser::from_canonical(&canonical, dialect);
    assert_eq!(restored, raw_dsn);

    let re_canonical = DsnCanonicalParser::to_canonical(&restored, dialect, None);
    assert_eq!(re_canonical, canonical);
}

#[test]
fn phase4_dsn_uri_bijection() {
    assert_dsn_bijection(
        "postgresql://app_user@db.internal:5432/orders_db",
        DsnDialect::Uri,
        "dsn://postgresql/app_user@db.internal:5432/orders_db",
    );
}

#[test]
fn phase4_dsn_jdbc_bijection() {
    assert_dsn_bijection(
        "jdbc:postgresql://db.internal:5432/orders_db",
        DsnDialect::Jdbc,
        "dsn://postgresql/db.internal:5432/orders_db",
    );
}

#[test]
fn phase4_dsn_adonet_bijection() {
    assert_dsn_bijection(
        "Host=db.internal;Port=5432;Database=orders_db;Username=app_user",
        DsnDialect::AdoNet,
        "dsn://postgresql/app_user@db.internal:5432/orders_db",
    );
}

fn assert_rpc_bijection(raw_rpc: &str, dialect: RpcDialect, expected_canonical: &str) {
    let canonical = RpcCanonicalParser::to_canonical(raw_rpc, dialect);
    assert_eq!(canonical, expected_canonical);

    let restored = RpcCanonicalParser::from_canonical(&canonical, dialect);
    assert_eq!(restored, raw_rpc);

    let re_canonical = RpcCanonicalParser::to_canonical(&restored, dialect);
    assert_eq!(re_canonical, canonical);
}

#[test]
fn phase4_rpc_grpc_path_bijection() {
    assert_rpc_bijection(
        "/orders.v1.OrderService/CreateOrder",
        RpcDialect::GrpcPath,
        "rpc://orders.v1/OrderService/CreateOrder",
    );
}

#[test]
fn phase4_rpc_dot_qualified_bijection() {
    assert_rpc_bijection(
        "orders.v1.OrderService.CreateOrder",
        RpcDialect::DotQualified,
        "rpc://orders.v1/OrderService/CreateOrder",
    );
}

#[test]
fn phase4_rpc_colon_qualified_bijection() {
    assert_rpc_bijection(
        "orders.v1.OrderService:CreateOrder",
        RpcDialect::ColonQualified,
        "rpc://orders.v1/OrderService/CreateOrder",
    );
}

#[test]
fn phase4_rpc_canonical_bijection() {
    assert_rpc_bijection(
        "rpc://orders.v1/OrderService/CreateOrder",
        RpcDialect::Canonical,
        "rpc://orders.v1/OrderService/CreateOrder",
    );
}

#[test]
fn phase5_cross_service_endpoint_slot_dataflow_pairs_caller_and_handler_parameters() {
    let caller_route = RouteCanonicalParser::parse(
        "/api/v1/bundles/{bundleId:uuid}",
        RouteDialect::Canonical,
        None,
    );
    let endpoint_route = RouteCanonicalParser::parse(
        "/api/v1/bundles/{id:guid}",
        RouteDialect::AspNet,
        None,
    );

    assert_eq!(caller_route.canonical_shape, "/api/v1/bundles/{}");
    assert_eq!(endpoint_route.canonical_shape, "/api/v1/bundles/{}");
    assert_eq!(endpoint_route.canonical_template, "/api/v1/bundles/{id:uuid}");
    assert!(RouteCanonicalParser::is_canonical_route_match(
        &caller_route,
        &endpoint_route
    ));

    let slot_pairs = RouteCanonicalParser::align_parameter_slots(&caller_route, &endpoint_route);
    assert_eq!(
        slot_pairs,
        vec![("bundleId".to_owned(), "id".to_owned())],
        "cross-service endpoint slot alignment must map caller parameter `bundleId` -> handler parameter `id`"
    );
}
