//! Wave 4 comprehensive unit/integration test suite covering ALL 14 Layer 5 passes:
//! 5.1 RoutePrefixesPass, 5.2 ConstantsPass, 5.3 SymbolResolutionPass, 5.4 ArgPropagationPass,
//! 5.5 LateBindingPass, 5.6a CqrsPass, 5.6b TransactionsPass, 5.6c CachesPass,
//! 5.6d JobsPoliciesPass, 5.6e OrmSensitivityPass, 5.6f DatabasesPass,
//! 5.7 ComplexityPass, 5.8 AttributionPass, 5.9 DerivedEdgesPass.

use ce_indexing::graph::scratch::{
    AnalysisScratch, CallSliceSignal, ConfigEntry, ConstEntry, FnParamSignal, FunctionScratchHints,
    RouteMount, ScratchUnresolvedRef, TypeScratchHints, VarBinding,
};
use ce_indexing::ids;
use ce_indexing::passes::{
    arg_propagation::ArgPropagationPass, attribution::AttributionPass, caches::CachesPass,
    complexity::ComplexityPass, constants::ConstantsPass, cqrs::CqrsPass,
    databases::DatabasesPass, derived_edges::DerivedEdgesPass, jobs_policies::JobsPoliciesPass,
    late_binding::LateBindingPass, orm_sensitivity::OrmSensitivityPass,
    route_prefixes::RoutePrefixesPass, symbol_resolution::SymbolResolutionPass,
    transactions::TransactionsPass,
};
use ce_indexing::{GraphPass, IndexOptions, NodeIdx, PassContext, SemanticsRegistry, WorkGraph};
use ce_ontology::{
    CallLiteralRole, DataSensitivity, DatabaseEngineKind, DatabaseProps, EdgeData, EndpointProps,
    EndpointProtocol, EndpointVerb, EntryPointProps, ExternalServiceProps, FileProps, FunctionKind,
    FunctionProps, GitSettingsProps, GraphNode, JobProps, MemberKind, MemberProps, NodeData,
    NodeKind, PackageProps, ParameterNature, ParameterProps, ProjectLayer, ProjectProps,
    QueryProps, RelationshipKind, TableProps, TargetRefKind, TopicProps, TypeKind, TypeProps,
    UsesDbEdgeProps, Visibility,
};
use ce_parser_sdk::ParserRegistry;

fn run_pass<P: GraphPass>(
    pass: &P,
    g: &mut WorkGraph,
    scratch: &mut AnalysisScratch,
) -> ce_indexing::PassStats {
    let parsers = ParserRegistry::new();
    let semantics = SemanticsRegistry::with_all_platforms();
    let opts = IndexOptions::new(".", ".ce/graph.db");
    let mut ctx = PassContext {
        graph: g,
        scratch,
        parsers: &parsers,
        semantics: &semantics,
        options: &opts,
    };
    pass.run(&mut ctx)
}

fn add_semantic_struct(g: &mut WorkGraph) -> NodeIdx {
    g.add_node_or_get(GraphNode::new(
        ids::SEMANTIC_STRUCT_ID,
        "Semantics",
        NodeData::SemanticStructure,
    ))
    .0
}

fn add_project(g: &mut WorkGraph, id: &str, name: &str, eco: &str, path: &str) -> NodeIdx {
    g.add_node_or_get(
        GraphNode::new(
            id,
            name,
            NodeData::Project(ProjectProps {
                ecosystem: eco.to_owned(),
                ..Default::default()
            }),
        )
        .with_path(path),
    )
    .0
}

fn add_file(g: &mut WorkGraph, rel: &str, lang: &str, proj: Option<NodeIdx>, fam: u8) -> NodeIdx {
    let (idx, _) = g.add_node_or_get(
        GraphNode::new(
            ids::file_id(rel),
            rel.rsplit('/').next().unwrap_or(rel),
            NodeData::File(FileProps {
                language: Some(lang.to_owned()),
                ..Default::default()
            }),
        )
        .with_path(rel)
        .with_file_path(rel),
    );
    g.set_owner(idx, None, proj, fam);
    idx
}

#[allow(clippy::too_many_arguments)]
fn add_fn(
    g: &mut WorkGraph,
    id: &str,
    name: &str,
    lang: &str,
    vis: Visibility,
    file: Option<NodeIdx>,
    proj: Option<NodeIdx>,
    fam: u8,
) -> NodeIdx {
    let fp = file.and_then(|f| g.node(f).path.clone());
    let mut node = GraphNode::new(
        id,
        name,
        NodeData::Function(FunctionProps {
            kind: FunctionKind::Method,
            language: Some(lang.to_owned()),
            visibility: vis,
            is_exported: vis == Visibility::Public,
            start_line: 10,
            ..Default::default()
        }),
    );
    if let Some(p) = fp {
        node = node.with_file_path(p);
    }
    let (idx, _) = g.add_node_or_get(node);
    g.set_owner(idx, file, proj, fam);
    idx
}

// ============================================================================
// 5.1 RoutePrefixesPass
// ============================================================================

#[test]
fn route_prefixes_resolves_api_version_and_skips_non_rest_and_spec_contracts() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let p = add_project(&mut g, "proj:api", "Api", "dotnet", "Api");
    let f = add_file(&mut g, "Api/Orders.cs", "csharp", Some(p), 4);

    let (rest_ep, _) = g.add_node_or_get(GraphNode::new(
        "ep:Api:GET:/orders",
        "GET:/orders",
        NodeData::Endpoint(EndpointProps {
            protocol: EndpointProtocol::Rest,
            http_method: EndpointVerb::Get,
            route: "/orders".to_owned(),
            project_name: Some("Api".to_owned()),
            ..Default::default()
        }),
    ));
    g.set_owner(rest_ep, Some(f), Some(p), 4);

    let (grpc_ep, _) = g.add_node_or_get(GraphNode::new(
        "ep:Api:RPC:/OrdersService/Get",
        "RPC:/OrdersService/Get",
        NodeData::Endpoint(EndpointProps {
            protocol: EndpointProtocol::Grpc,
            http_method: EndpointVerb::Rpc,
            route: "/OrdersService/Get".to_owned(),
            project_name: Some("Api".to_owned()),
            ..Default::default()
        }),
    ));
    g.set_owner(grpc_ep, Some(f), Some(p), 4);

    let (spec_ep, _) = g.add_node_or_get(GraphNode::new(
        "ep:Api:GET:/spec-orders",
        "GET:/spec-orders",
        NodeData::Endpoint(EndpointProps {
            protocol: EndpointProtocol::Rest,
            http_method: EndpointVerb::Get,
            route: "/spec-orders".to_owned(),
            project_name: Some("Api".to_owned()),
            is_spec_contract: true,
            ..Default::default()
        }),
    ));
    g.set_owner(spec_ep, Some(f), Some(p), 4);

    scratch
        .global_route_prefixes
        .insert(p, "/api/{ApiVersion}".to_owned());

    run_pass(&RoutePrefixesPass, &mut g, &mut scratch);

    match g.data(rest_ep) {
        NodeData::Endpoint(ep) => assert_eq!(ep.route, "/api/v1/orders"),
        other => panic!("unexpected: {other:?}"),
    }
    assert_eq!(g.get_by_id("ep:Api:GET:/api/v1/orders"), Some(rest_ep));

    match g.data(grpc_ep) {
        NodeData::Endpoint(ep) => assert_eq!(ep.route, "/OrdersService/Get", "gRPC must stay untouched"),
        other => panic!("unexpected: {other:?}"),
    }
    match g.data(spec_ep) {
        NodeData::Endpoint(ep) => assert_eq!(ep.route, "/spec-orders", "spec contract must stay untouched"),
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn route_prefixes_avoids_double_prefix_and_merges_colliding_endpoints() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let p = add_project(&mut g, "proj:api", "Api", "js", "api");
    let app_f = add_file(&mut g, "api/app.ts", "typescript", Some(p), 1);
    let users_f = add_file(&mut g, "api/users.ts", "typescript", Some(p), 1);

    let (ep1, _) = g.add_node_or_get(GraphNode::new(
        "ep:Api:GET:/list",
        "GET:/list",
        NodeData::Endpoint(EndpointProps {
            protocol: EndpointProtocol::Rest,
            http_method: EndpointVerb::Get,
            route: "/list".to_owned(),
            project_name: Some("Api".to_owned()),
            ..Default::default()
        }),
    ));
    g.set_owner(ep1, Some(users_f), Some(p), 1);

    // Already has the full composed route -> collision must tombstone-merge instead of panicking.
    let (ep2, _) = g.add_node_or_get(GraphNode::new(
        "ep:Api:GET:/api/users/list",
        "GET:/api/users/list",
        NodeData::Endpoint(EndpointProps {
            protocol: EndpointProtocol::Rest,
            http_method: EndpointVerb::Get,
            route: "/api/users/list".to_owned(),
            project_name: Some("Api".to_owned()),
            ..Default::default()
        }),
    ));
    g.set_owner(ep2, Some(users_f), Some(p), 1);

    scratch.route_mounts.push(RouteMount {
        source_file: app_f,
        target_hint: "usersRouter".to_owned(),
        prefix: "/users".to_owned(),
    });
    scratch.global_route_prefixes.insert(p, "/api".to_owned());

    let stats = run_pass(&RoutePrefixesPass, &mut g, &mut scratch);
    assert_eq!(stats.nodes_pruned, 1, "duplicate normalized endpoint must be merged");
    assert_eq!(g.collect_kind(NodeKind::Endpoint).len(), 1);
    let surviving = g.collect_kind(NodeKind::Endpoint)[0];
    match g.data(surviving) {
        NodeData::Endpoint(ep) => assert_eq!(ep.route, "/api/users/list"),
        other => panic!("unexpected: {other:?}"),
    }
}

// ============================================================================
// 5.2 ConstantsPass
// ============================================================================

#[test]
fn constants_pass_performs_multi_hop_fixed_point_folding_and_config_interpolation() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let p = add_project(&mut g, "proj:web", "Web", "js", "web");
    let cfg_f = add_file(&mut g, "web/config.ts", "typescript", Some(p), 1);
    let client_f = add_file(&mut g, "web/client.ts", "typescript", Some(p), 1);
    let caller = add_fn(
        &mut g,
        "sym:web/client.ts:Function:loadOrders",
        "loadOrders",
        "typescript",
        Visibility::Public,
        Some(client_f),
        Some(p),
        1,
    );

    // 3-hop chain: ROOT -> V1 -> ORDERS
    scratch.const_tables.entry(cfg_f).or_default().extend([
        ConstEntry {
            name: "ROOT".to_owned(),
            value: "/api".to_owned(),
            is_exported: true,
            is_call_derived: false,
        },
        ConstEntry {
            name: "V1".to_owned(),
            value: "ROOT + '/v1'".to_owned(),
            is_exported: true,
            is_call_derived: false,
        },
        ConstEntry {
            name: "ORDERS_PATH".to_owned(),
            value: "V1 + '/orders'".to_owned(),
            is_exported: true,
            is_call_derived: false,
        },
    ]);
    scratch.config_kv.entry(cfg_f).or_default().push(ConfigEntry {
        key: "SERVICES__BILLING_HOST".to_owned(),
        value: "https://billing.internal".to_owned(),
        line: 1,
    });

    scratch.call_slices.push(CallSliceSignal {
        caller,
        callee_name: "get".to_owned(),
        receiver: Some("axios".to_owned()),
        arg_index: 0,
        raw_expr: "`${SERVICES__BILLING_HOST}${ORDERS_PATH}`".to_owned(),
        resolved_value: None,
        role: CallLiteralRole::Business,
        line: 12,
    });

    let (ext_idx, _) = g.add_node_or_get(GraphNode::new(
        "ext:web:billing:12",
        "billing",
        NodeData::ExternalService(ExternalServiceProps {
            target: "{SERVICES__BILLING_HOST}{ORDERS_PATH}".to_owned(),
            target_kind: TargetRefKind::TemplateExpr,
            ..Default::default()
        }),
    ));
    g.set_owner(ext_idx, Some(client_f), Some(p), 1);

    run_pass(&ConstantsPass, &mut g, &mut scratch);

    assert_eq!(
        scratch.call_slices[0].resolved_value.as_deref(),
        Some("https://billing.internal/api/v1/orders")
    );
    match g.data(ext_idx) {
        NodeData::ExternalService(es) => {
            assert_eq!(es.target, "https://billing.internal/api/v1/orders");
            assert_eq!(es.target_kind, TargetRefKind::Concrete);
        }
        other => panic!("unexpected: {other:?}"),
    }
}

// ============================================================================
// 5.3 SymbolResolutionPass
// ============================================================================

#[test]
fn symbol_resolution_resolves_relative_barrel_include_and_external_package_imports() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let p = add_project(&mut g, "proj:web", "web", "js", "web");

    let app_f = add_file(&mut g, "web/src/app.ts", "typescript", Some(p), 1);
    let util_f = add_file(&mut g, "web/src/utils.ts", "typescript", Some(p), 1);
    let barrel_f = add_file(&mut g, "web/src/shared/index.ts", "typescript", Some(p), 1);
    let hdr_f = add_file(&mut g, "web/include/net/socket.h", "c", Some(p), 3);

    let (pkg_lodash, _) = g.add_node_or_get(GraphNode::new(
        ids::package_id("js", "lodash"),
        "lodash",
        NodeData::Package(PackageProps {
            ecosystem: "js".to_owned(),
            ..Default::default()
        }),
    ));
    let (pkg_scoped, _) = g.add_node_or_get(GraphNode::new(
        ids::package_id("js", "@acme/sdk"),
        "@acme/sdk",
        NodeData::Package(PackageProps {
            ecosystem: "js".to_owned(),
            ..Default::default()
        }),
    ));
    g.add_edge(p, pkg_lodash, RelationshipKind::DependsOn, EdgeData::None);
    g.add_edge(p, pkg_scoped, RelationshipKind::DependsOn, EdgeData::None);

    for spec in ["./utils", "./shared", "net/socket.h", "lodash/fp", "@acme/sdk/client"] {
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: app_f,
            target_name: spec.to_owned(),
            receiver: None,
            kind: RelationshipKind::DependsOn,
            line: Some(1),
            col: None,
            runtime_family: 1,
        });
    }

    run_pass(&SymbolResolutionPass, &mut g, &mut scratch);

    assert!(g.has_edge(app_f, RelationshipKind::DependsOn, util_f), "relative ./utils import");
    assert!(g.has_edge(app_f, RelationshipKind::DependsOn, barrel_f), "barrel ./shared -> index.ts");
    assert!(g.has_edge(app_f, RelationshipKind::DependsOn, hdr_f), "suffix include net/socket.h");
    assert!(
        g.has_edge(app_f, RelationshipKind::DependsOn, pkg_lodash),
        "subpath package lodash/fp -> lodash"
    );
    assert!(
        g.has_edge(app_f, RelationshipKind::DependsOn, pkg_scoped),
        "scoped package @acme/sdk/client -> @acme/sdk"
    );
}

#[test]
fn symbol_resolution_skips_bare_angle_system_headers_but_resolves_namespaced_and_quoted() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let p_core = add_project(&mut g, "proj:llvm", "llvm", "cpp", "llvm");
    let p_clang = add_project(&mut g, "proj:clang", "clang", "cpp", "clang");

    let reader_f = add_file(&mut g, "llvm/lib/DebugInfo/Reader.cpp", "cpp", Some(p_core), 3);
    let local_h = add_file(&mut g, "llvm/lib/DebugInfo/Local.h", "cpp", Some(p_core), 3);
    let module_h = add_file(&mut g, "llvm/include/llvm/IR/Module.h", "cpp", Some(p_core), 3);
    let clang_inttypes = add_file(&mut g, "clang/lib/Headers/inttypes.h", "c", Some(p_clang), 3);
    let lldb_win = add_file(&mut g, "lldb/include/lldb/Host/windows/windows.h", "c", Some(p_clang), 3);

    for spec in ["<inttypes.h>", "<windows.h>", "<llvm/IR/Module.h>", "Local.h"] {
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: reader_f,
            target_name: spec.to_owned(),
            receiver: None,
            kind: RelationshipKind::DependsOn,
            line: Some(1),
            col: None,
            runtime_family: 3,
        });
    }

    run_pass(&SymbolResolutionPass, &mut g, &mut scratch);

    assert!(
        !g.has_edge(reader_f, RelationshipKind::DependsOn, clang_inttypes),
        "bare <inttypes.h> must not collide with sibling subproject clang/lib/Headers/inttypes.h"
    );
    assert!(
        !g.has_edge(reader_f, RelationshipKind::DependsOn, lldb_win),
        "bare <windows.h> must not collide with sibling subproject windows.h"
    );
    assert!(
        g.has_edge(reader_f, RelationshipKind::DependsOn, module_h),
        "namespaced <llvm/IR/Module.h> must still resolve"
    );
    assert!(
        g.has_edge(reader_f, RelationshipKind::DependsOn, local_h),
        "quoted Local.h must still resolve"
    );
}

#[test]
fn symbol_resolution_handles_receiver_dispatch_go_receiver_javabean_and_family_isolation() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let p_cs = add_project(&mut g, "proj:cs", "CsApp", "dotnet", "cs");
    let p_js = add_project(&mut g, "proj:js", "JsApp", "js", "js");
    let p_go = add_project(&mut g, "proj:go", "GoApp", "go", "go");
    let p_java = add_project(&mut g, "proj:java", "JavaApp", "jvm", "java");

    let f_cs = add_file(&mut g, "cs/Svc.cs", "csharp", Some(p_cs), 4);
    let f_js = add_file(&mut g, "js/svc.ts", "typescript", Some(p_js), 1);
    let f_go = add_file(&mut g, "go/repo.go", "go", Some(p_go), 5);
    let f_java = add_file(&mut g, "java/Order.java", "java", Some(p_java), 3);

    // C# two classes with identical method name `Save`, disambiguated by `var_bindings`.
    let (ty_order, _) = g.add_node_or_get(GraphNode::new(
        "sym:cs/Svc.cs:Type:OrderSvc",
        "OrderSvc",
        NodeData::Type(TypeProps {
            kind: TypeKind::Class,
            language: Some("csharp".to_owned()),
            visibility: Visibility::Public,
            ..Default::default()
        }),
    ));
    let (ty_other, _) = g.add_node_or_get(GraphNode::new(
        "sym:cs/Svc.cs:Type:OtherSvc",
        "OtherSvc",
        NodeData::Type(TypeProps {
            kind: TypeKind::Class,
            language: Some("csharp".to_owned()),
            visibility: Visibility::Public,
            ..Default::default()
        }),
    ));
    g.set_owner(ty_order, Some(f_cs), Some(p_cs), 4);
    g.set_owner(ty_other, Some(f_cs), Some(p_cs), 4);

    let save_order = add_fn(&mut g, "fn:cs:order:save", "Save", "csharp", Visibility::Public, Some(f_cs), Some(p_cs), 4);
    let save_other = add_fn(&mut g, "fn:cs:other:save", "Save", "csharp", Visibility::Public, Some(f_cs), Some(p_cs), 4);
    let caller_cs = add_fn(&mut g, "fn:cs:caller", "Handle", "csharp", Visibility::Public, Some(f_cs), Some(p_cs), 4);
    g.add_edge(ty_order, save_order, RelationshipKind::HasMethod, EdgeData::None);
    g.add_edge(ty_other, save_other, RelationshipKind::HasMethod, EdgeData::None);

    // JS function with same name `JsOnlyHelper` (family 1) — C# (family 4) must NEVER call it.
    let js_only = add_fn(&mut g, "fn:js:helper", "JsOnlyHelper", "typescript", Visibility::Public, Some(f_js), Some(p_js), 1);

    // Go struct + receiver method.
    let (go_struct, _) = g.add_node_or_get(GraphNode::new(
        "sym:go/repo.go:Type:OrderRepo",
        "OrderRepo",
        NodeData::Type(TypeProps {
            kind: TypeKind::Struct,
            language: Some("go".to_owned()),
            ..Default::default()
        }),
    ));
    g.set_owner(go_struct, Some(f_go), Some(p_go), 5);
    let go_meth = add_fn(&mut g, "fn:go:find", "Find", "go", Visibility::Public, Some(f_go), Some(p_go), 5);
    scratch.fn_hints.insert(
        go_meth,
        FunctionScratchHints {
            receiver_type: Some("*OrderRepo".to_owned()),
            ..Default::default()
        },
    );

    // JavaBean getter fallback from template/view Type (`order.total` -> `getTotal`).
    let (java_order, _) = g.add_node_or_get(GraphNode::new(
        "sym:java/Order.java:Type:Order",
        "Order",
        NodeData::Type(TypeProps {
            kind: TypeKind::Class,
            language: Some("java".to_owned()),
            ..Default::default()
        }),
    ));
    let (java_view, _) = g.add_node_or_get(GraphNode::new(
        "sym:java/Order.java:Type:OrderView",
        "OrderView",
        NodeData::Type(TypeProps {
            kind: TypeKind::Component,
            language: Some("java".to_owned()),
            ..Default::default()
        }),
    ));
    g.set_owner(java_order, Some(f_java), Some(p_java), 3);
    g.set_owner(java_view, Some(f_java), Some(p_java), 3);
    let java_getter = add_fn(&mut g, "fn:java:getTotal", "getTotal", "java", Visibility::Public, Some(f_java), Some(p_java), 3);
    g.add_edge(java_order, java_getter, RelationshipKind::HasMethod, EdgeData::None);

    scratch.var_bindings.push(VarBinding {
        scope: caller_cs,
        var_name: "svc".to_owned(),
        type_name: "OrderSvc".to_owned(),
    });
    scratch.unresolved_refs.push(ScratchUnresolvedRef {
        source: caller_cs,
        target_name: "Save".to_owned(),
        receiver: Some("svc".to_owned()),
        kind: RelationshipKind::Calls,
        line: Some(15),
        col: None,
        runtime_family: 4,
    });
    scratch.unresolved_refs.push(ScratchUnresolvedRef {
        source: caller_cs,
        target_name: "JsOnlyHelper".to_owned(),
        receiver: None,
        kind: RelationshipKind::Calls,
        line: Some(16),
        col: None,
        runtime_family: 4,
    });
    scratch.unresolved_refs.push(ScratchUnresolvedRef {
        source: java_view,
        target_name: "total".to_owned(),
        receiver: Some("order".to_owned()),
        kind: RelationshipKind::Calls,
        line: Some(20),
        col: None,
        runtime_family: 3,
    });

    run_pass(&SymbolResolutionPass, &mut g, &mut scratch);

    assert!(g.has_edge(caller_cs, RelationshipKind::Calls, save_order), "var_bindings must pick OrderSvc.Save");
    assert!(!g.has_edge(caller_cs, RelationshipKind::Calls, save_other), "must not pick OtherSvc.Save");
    assert!(!g.has_edge(caller_cs, RelationshipKind::Calls, js_only), "C# family 4 must not link to JS family 1");
    assert!(g.has_edge(go_struct, RelationshipKind::HasMethod, go_meth), "Go receiver must attach HasMethod");
    assert!(g.has_edge(java_view, RelationshipKind::Calls, java_getter), "JavaBean getter fallback");
}

#[test]
fn symbol_resolution_blocks_unexported_js_fn_without_import_and_allows_when_imported() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let p = add_project(&mut g, "proj:web", "web", "js", "web");
    let def_f = add_file(&mut g, "web/internal.ts", "typescript", Some(p), 1);
    let imp_f = add_file(&mut g, "web/importer.ts", "typescript", Some(p), 1);
    let unimp_f = add_file(&mut g, "web/stranger.ts", "typescript", Some(p), 1);

    // Unexported top-level function (`visibility: Unknown, is_exported: false`).
    let secret_fn = add_fn(
        &mut g,
        "fn:web/internal.ts:secretHelper",
        "secretHelper",
        "typescript",
        Visibility::Unknown,
        Some(def_f),
        Some(p),
        1,
    );
    let imp_caller = add_fn(&mut g, "fn:web/importer.ts:run", "run", "typescript", Visibility::Public, Some(imp_f), Some(p), 1);
    let unimp_caller = add_fn(&mut g, "fn:web/stranger.ts:run", "run", "typescript", Visibility::Public, Some(unimp_f), Some(p), 1);

    // `imp_f` imports `./internal`, `unimp_f` does NOT.
    scratch.unresolved_refs.push(ScratchUnresolvedRef {
        source: imp_f,
        target_name: "./internal".to_owned(),
        receiver: None,
        kind: RelationshipKind::DependsOn,
        line: Some(1),
        col: None,
        runtime_family: 1,
    });
    scratch.unresolved_refs.push(ScratchUnresolvedRef {
        source: imp_caller,
        target_name: "secretHelper".to_owned(),
        receiver: None,
        kind: RelationshipKind::Calls,
        line: Some(5),
        col: None,
        runtime_family: 1,
    });
    scratch.unresolved_refs.push(ScratchUnresolvedRef {
        source: unimp_caller,
        target_name: "secretHelper".to_owned(),
        receiver: None,
        kind: RelationshipKind::Calls,
        line: Some(5),
        col: None,
        runtime_family: 1,
    });

    run_pass(&SymbolResolutionPass, &mut g, &mut scratch);

    assert!(g.has_edge(imp_caller, RelationshipKind::Calls, secret_fn), "imported file can resolve");
    assert!(
        !g.has_edge(unimp_caller, RelationshipKind::Calls, secret_fn),
        "unexported top-level TS fn must not leak to non-importing file"
    );
}

// ============================================================================
// 5.4 ArgPropagationPass
// ============================================================================

#[test]
fn arg_propagation_flows_nature_through_interface_and_suppresses_logging_noise() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let p = add_project(&mut g, "proj:api", "Api", "dotnet", "api");
    let f = add_file(&mut g, "api/Repo.cs", "csharp", Some(p), 4);

    let (iface, _) = g.add_node_or_get(GraphNode::new(
        "sym:api/Repo.cs:Type:IOrderRepo",
        "IOrderRepo",
        NodeData::Type(TypeProps {
            kind: TypeKind::Interface,
            language: Some("csharp".to_owned()),
            ..Default::default()
        }),
    ));
    let (impl_t, _) = g.add_node_or_get(GraphNode::new(
        "sym:api/Repo.cs:Type:SqlOrderRepo",
        "SqlOrderRepo",
        NodeData::Type(TypeProps {
            kind: TypeKind::Class,
            language: Some("csharp".to_owned()),
            ..Default::default()
        }),
    ));
    g.add_edge(impl_t, iface, RelationshipKind::Implements, EdgeData::None);

    let iface_fn = add_fn(&mut g, "fn:iface:run", "RunSql", "csharp", Visibility::Public, Some(f), Some(p), 4);
    let impl_fn = add_fn(&mut g, "fn:impl:run", "RunSql", "csharp", Visibility::Public, Some(f), Some(p), 4);
    let caller_fn = add_fn(&mut g, "fn:caller", "Execute", "csharp", Visibility::Public, Some(f), Some(p), 4);
    g.add_edge(iface, iface_fn, RelationshipKind::HasMethod, EdgeData::None);
    g.add_edge(impl_t, impl_fn, RelationshipKind::HasMethod, EdgeData::None);
    g.add_edge(caller_fn, iface_fn, RelationshipKind::Calls, EdgeData::None);

    let (iface_p, _) = g.add_node_or_get(GraphNode::new(
        "param:iface:sql",
        "sql",
        NodeData::Parameter(ParameterProps {
            position: 0,
            ..Default::default()
        }),
    ));
    let (impl_p, _) = g.add_node_or_get(GraphNode::new(
        "param:impl:sql",
        "sql",
        NodeData::Parameter(ParameterProps {
            position: 0,
            ..Default::default()
        }),
    ));
    g.add_edge(iface_fn, iface_p, RelationshipKind::HasParameter, EdgeData::None);
    g.add_edge(impl_fn, impl_p, RelationshipKind::HasParameter, EdgeData::None);
    scratch.fn_params.push(FnParamSignal {
        function: iface_fn,
        position: 0,
        name: "sql".to_owned(),
        data_type: Some("string".to_owned()),
        nature: None,
    });
    scratch.fn_params.push(FnParamSignal {
        function: impl_fn,
        position: 0,
        name: "sql".to_owned(),
        data_type: Some("string".to_owned()),
        nature: None,
    });

    // `impl_fn` passes its `sql` param into `db.Query(sql)` -> infers `SqlQuery` on `impl_p` -> flows up to `iface_p`!
    scratch.call_slices.push(CallSliceSignal {
        caller: impl_fn,
        callee_name: "Query".to_owned(),
        receiver: Some("db".to_owned()),
        arg_index: 0,
        raw_expr: "sql".to_owned(),
        resolved_value: None,
        role: CallLiteralRole::Business,
        line: 20,
    });
    // `caller_fn` calls `iface.RunSql("SELECT * FROM invoices")` + logs noise `logger.info("running")`.
    scratch.call_slices.push(CallSliceSignal {
        caller: caller_fn,
        callee_name: "RunSql".to_owned(),
        receiver: Some("repo".to_owned()),
        arg_index: 0,
        raw_expr: "\"SELECT * FROM invoices\"".to_owned(),
        resolved_value: Some("SELECT * FROM invoices".to_owned()),
        role: CallLiteralRole::Business,
        line: 30,
    });
    scratch.call_slices.push(CallSliceSignal {
        caller: caller_fn,
        callee_name: "LogInformation".to_owned(),
        receiver: Some("logger".to_owned()),
        arg_index: 0,
        raw_expr: "\"starting query\"".to_owned(),
        resolved_value: Some("starting query".to_owned()),
        role: CallLiteralRole::Logging,
        line: 29,
    });

    run_pass(&ArgPropagationPass, &mut g, &mut scratch);

    match g.data(impl_p) {
        NodeData::Parameter(pp) => assert_eq!(pp.nature, Some(ParameterNature::SqlQuery)),
        other => panic!("unexpected: {other:?}"),
    }
    match g.data(iface_p) {
        NodeData::Parameter(pp) => assert_eq!(
            pp.nature,
            Some(ParameterNature::SqlQuery),
            "SqlQuery nature must propagate from implementation up to interface parameter"
        ),
        other => panic!("unexpected: {other:?}"),
    }
    let caller_args: Vec<String> = g
        .out_edges(caller_fn)
        .filter(|e| e.kind == RelationshipKind::PassesArgument)
        .map(|e| g.node(e.to).name.clone())
        .collect();
    assert_eq!(caller_args.len(), 1, "logging slice must be suppressed: {caller_args:?}");
    assert!(caller_args[0].contains("SELECT * FROM invoices"));
}

// ============================================================================
// 5.5 LateBindingPass
// ============================================================================

#[test]
fn late_binding_matches_params_rejects_third_party_and_disambiguates_ambiguous_routes() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let p_orders = add_project(&mut g, "proj:orders", "orders", "dotnet", "orders");
    let p_billing = add_project(&mut g, "proj:billing", "billing", "dotnet", "billing");
    let p_caller = add_project(&mut g, "proj:web", "web", "js", "web");

    let f_orders = add_file(&mut g, "orders/Ctrl.cs", "csharp", Some(p_orders), 4);
    let f_billing = add_file(&mut g, "billing/Ctrl.cs", "csharp", Some(p_billing), 4);
    let f_web = add_file(&mut g, "web/client.ts", "typescript", Some(p_caller), 1);

    let (ep_orders_get, _) = g.add_node_or_get(GraphNode::new(
        "ep:orders:GET:/api/v1/orders/{id}",
        "GET:/api/v1/orders/{id}",
        NodeData::Endpoint(EndpointProps {
            protocol: EndpointProtocol::Rest,
            http_method: EndpointVerb::Get,
            route: "/api/v1/orders/{id}".to_owned(),
            project_name: Some("orders".to_owned()),
            ..Default::default()
        }),
    ));
    g.set_owner(ep_orders_get, Some(f_orders), Some(p_orders), 4);

    // Same route `/items` exposed by BOTH `orders` and `billing` (ambiguous without host!).
    let (ep_items_a, _) = g.add_node_or_get(GraphNode::new(
        "ep:orders:GET:/items",
        "GET:/items",
        NodeData::Endpoint(EndpointProps {
            protocol: EndpointProtocol::Rest,
            http_method: EndpointVerb::Get,
            route: "/items".to_owned(),
            project_name: Some("orders".to_owned()),
            ..Default::default()
        }),
    ));
    let (ep_items_b, _) = g.add_node_or_get(GraphNode::new(
        "ep:billing:GET:/items",
        "GET:/items",
        NodeData::Endpoint(EndpointProps {
            protocol: EndpointProtocol::Rest,
            http_method: EndpointVerb::Get,
            route: "/items".to_owned(),
            project_name: Some("billing".to_owned()),
            ..Default::default()
        }),
    ));
    g.set_owner(ep_items_a, Some(f_orders), Some(p_orders), 4);
    g.set_owner(ep_items_b, Some(f_billing), Some(p_billing), 4);

    let caller = add_fn(&mut g, "fn:web:go", "go", "typescript", Visibility::Public, Some(f_web), Some(p_caller), 1);

    // 1. Concrete internal call matching parameterized route -> MUST bind!
    let (ext_ok, _) = g.add_node_or_get(GraphNode::new(
        "ext:web:1",
        "orders.internal",
        NodeData::ExternalService(ExternalServiceProps {
            target: "http://orders.internal/api/v1/orders/42".to_owned(),
            target_kind: TargetRefKind::Concrete,
            http_method: Some(EndpointVerb::Get),
            ..Default::default()
        }),
    ));
    g.set_owner(ext_ok, Some(f_web), Some(p_caller), 1);
    g.add_edge(caller, ext_ok, RelationshipKind::ServiceCall, EdgeData::None);

    // 2. Public third-party domain (`api.stripe.com`) with matching path -> MUST NOT bind!
    let (ext_stripe, _) = g.add_node_or_get(GraphNode::new(
        "ext:web:2",
        "api.stripe.com",
        NodeData::ExternalService(ExternalServiceProps {
            target: "https://api.stripe.com/api/v1/orders/42".to_owned(),
            target_kind: TargetRefKind::Concrete,
            http_method: Some(EndpointVerb::Get),
            ..Default::default()
        }),
    ));
    g.set_owner(ext_stripe, Some(f_web), Some(p_caller), 1);
    g.add_edge(caller, ext_stripe, RelationshipKind::ServiceCall, EdgeData::None);

    // 3. Ambiguous relative `/items` across 2 projects -> MUST NOT bind to either!
    let (ext_ambig, _) = g.add_node_or_get(GraphNode::new(
        "ext:web:3",
        "/items",
        NodeData::ExternalService(ExternalServiceProps {
            target: "/items".to_owned(),
            target_kind: TargetRefKind::RelativeRoute,
            http_method: Some(EndpointVerb::Get),
            ..Default::default()
        }),
    ));
    g.set_owner(ext_ambig, Some(f_web), Some(p_caller), 1);
    g.add_edge(caller, ext_ambig, RelationshipKind::ServiceCall, EdgeData::None);

    // 4. Unresolved SymbolExpr -> MUST be pruned!
    let (ext_sym, _) = g.add_node_or_get(GraphNode::new(
        "ext:web:4",
        "unknownVar",
        NodeData::ExternalService(ExternalServiceProps {
            target: "unknownVar".to_owned(),
            target_kind: TargetRefKind::SymbolExpr,
            ..Default::default()
        }),
    ));
    g.set_owner(ext_sym, Some(f_web), Some(p_caller), 1);

    run_pass(&LateBindingPass, &mut g, &mut scratch);

    assert!(g.has_edge(caller, RelationshipKind::CallsEndpoint, ep_orders_get));
    assert!(!g.has_edge(ext_stripe, RelationshipKind::CallsEndpoint, ep_orders_get), "third-party domain must never bind");
    assert!(!g.has_edge(caller, RelationshipKind::CallsEndpoint, ep_items_a), "ambiguous multi-project route must clear");
    assert!(!g.has_edge(caller, RelationshipKind::CallsEndpoint, ep_items_b), "ambiguous multi-project route must clear");
    assert!(!g.is_alive(ext_sym), "unresolved SymbolExpr must be tombstoned");
}

// ============================================================================
// 5.6a CqrsPass, 5.6b TransactionsPass, 5.6c CachesPass, 5.6d JobsPoliciesPass, 5.6e OrmSensitivityPass
// ============================================================================

#[test]
fn cqrs_pass_links_command_handler_and_typed_mediator_dispatch() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let _ss = add_semantic_struct(&mut g);
    let p = add_project(&mut g, "proj:api", "Api", "dotnet", "api");
    let f = add_file(&mut g, "api/Orders.cs", "csharp", Some(p), 4);

    let (handler_ty, _) = g.add_node_or_get(GraphNode::new(
        "sym:api/Orders.cs:Type:CreateOrderHandler",
        "CreateOrderHandler",
        NodeData::Type(TypeProps {
            kind: TypeKind::Class,
            language: Some("csharp".to_owned()),
            ..Default::default()
        }),
    ));
    g.set_owner(handler_ty, Some(f), Some(p), 4);
    let handle_fn = add_fn(&mut g, "fn:handler:Handle", "Handle", "csharp", Visibility::Public, Some(f), Some(p), 4);
    g.add_edge(handler_ty, handle_fn, RelationshipKind::HasMethod, EdgeData::None);
    scratch.type_hints.insert(
        handler_ty,
        TypeScratchHints {
            base_types: vec!["IRequestHandler<CreateOrderCommand, OrderDto>".to_owned()],
            ..Default::default()
        },
    );

    let ctrl_fn = add_fn(&mut g, "fn:ctrl:Create", "Create", "csharp", Visibility::Public, Some(f), Some(p), 4);
    scratch.var_bindings.push(VarBinding {
        scope: ctrl_fn,
        var_name: "cmd".to_owned(),
        type_name: "CreateOrderCommand".to_owned(),
    });
    scratch.call_slices.push(CallSliceSignal {
        caller: ctrl_fn,
        callee_name: "Send".to_owned(),
        receiver: Some("_mediator".to_owned()),
        arg_index: 0,
        raw_expr: "cmd".to_owned(),
        resolved_value: None,
        role: CallLiteralRole::Business,
        line: 25,
    });

    run_pass(&CqrsPass, &mut g, &mut scratch);

    let msgs = g.collect_kind(NodeKind::Message);
    let cmd_msg = msgs
        .iter()
        .copied()
        .find(|&m| g.node(m).name == "CreateOrderCommand")
        .expect("CreateOrderCommand Message node");
    assert!(
        g.out_edges(handle_fn)
            .any(|e| matches!(e.kind, RelationshipKind::Handles | RelationshipKind::HandlesCommand) && e.to == cmd_msg),
        "handler must handle CreateOrderCommand"
    );
    assert!(
        g.out_edges(ctrl_fn)
            .any(|e| matches!(e.kind, RelationshipKind::Publishes | RelationshipKind::Produces | RelationshipKind::PublishesTo) && e.to == cmd_msg),
        "controller Send(cmd) must dispatch CreateOrderCommand"
    );
}

#[test]
fn transactions_pass_detects_annotation_and_programmatic_transactions() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let _ss = add_semantic_struct(&mut g);
    let p = add_project(&mut g, "proj:api", "Api", "jvm", "api");
    let f = add_file(&mut g, "api/Svc.java", "java", Some(p), 3);

    let (ann_fn, _) = g.add_node_or_get(GraphNode::new(
        "fn:ann",
        "transfer",
        NodeData::Function(FunctionProps {
            kind: FunctionKind::Method,
            language: Some("java".to_owned()),
            attributes: vec!["Transactional".to_owned()],
            start_line: 14,
            ..Default::default()
        }),
    ));
    g.set_owner(ann_fn, Some(f), Some(p), 3);

    let prog_fn = add_fn(&mut g, "fn:prog", "batchWrite", "csharp", Visibility::Public, Some(f), Some(p), 4);
    scratch.unresolved_refs.push(ScratchUnresolvedRef {
        source: prog_fn,
        target_name: "BeginTransactionAsync".to_owned(),
        receiver: Some("_db".to_owned()),
        kind: RelationshipKind::Calls,
        line: Some(40),
        col: None,
        runtime_family: 4,
    });

    run_pass(&TransactionsPass, &mut g, &mut scratch);

    assert_eq!(g.collect_kind(NodeKind::Transaction).len(), 2);
    assert!(g.out_edges(ann_fn).any(|e| e.kind == RelationshipKind::ExecutesInTx));
    assert!(g.out_edges(prog_fn).any(|e| e.kind == RelationshipKind::ExecutesInTx));
}

#[test]
fn caches_pass_classifies_read_write_invalidate_and_ignores_non_cache_receivers() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let _ss = add_semantic_struct(&mut g);
    let p = add_project(&mut g, "proj:api", "Api", "dotnet", "api");
    let f = add_file(&mut g, "api/CacheSvc.cs", "csharp", Some(p), 4);

    let fn_idx = add_fn(&mut g, "fn:cache", "Manage", "csharp", Visibility::Public, Some(f), Some(p), 4);
    for (recv, method) in [
        ("redisCache", "GetStringAsync"),
        ("redisCache", "SetStringAsync"),
        ("redisCache", "RemoveAsync"),
        ("dictionary", "GetStringAsync"), // NOT a cache receiver!
    ] {
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: fn_idx,
            target_name: method.to_owned(),
            receiver: Some(recv.to_owned()),
            kind: RelationshipKind::Calls,
            line: Some(12),
            col: None,
            runtime_family: 4,
        });
    }

    run_pass(&CachesPass, &mut g, &mut scratch);

    let caches = g.collect_kind(NodeKind::Cache);
    assert_eq!(caches.len(), 1, "only redisCache should materialize a Cache node");
    let cidx = caches[0];
    assert!(g.has_edge(fn_idx, RelationshipKind::ReadsCache, cidx));
    assert!(g.has_edge(fn_idx, RelationshipKind::WritesCache, cidx));
    assert!(g.has_edge(fn_idx, RelationshipKind::InvalidatesCache, cidx));
    assert!(g.has_edge(cidx, RelationshipKind::AccessedBy, fn_idx));
}

#[test]
fn jobs_policies_pass_sets_anonymous_roles_and_extracts_scheduled_jobs() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let _ss = add_semantic_struct(&mut g);
    let p = add_project(&mut g, "proj:api", "Api", "dotnet", "api");
    let f = add_file(&mut g, "api/Ctrl.cs", "csharp", Some(p), 4);

    let (anon_fn, _) = g.add_node_or_get(GraphNode::new(
        "fn:public",
        "Health",
        NodeData::Function(FunctionProps {
            kind: FunctionKind::Method,
            language: Some("csharp".to_owned()),
            attributes: vec!["AllowAnonymous".to_owned()],
            ..Default::default()
        }),
    ));
    let (ep_pub, _) = g.add_node_or_get(GraphNode::new(
        "ep:api:GET:/health",
        "GET:/health",
        NodeData::Endpoint(EndpointProps {
            http_method: EndpointVerb::Get,
            route: "/health".to_owned(),
            ..Default::default()
        }),
    ));
    g.set_owner(anon_fn, Some(f), Some(p), 4);
    g.set_owner(ep_pub, Some(f), Some(p), 4);
    g.add_edge(ep_pub, anon_fn, RelationshipKind::ExposedBy, EdgeData::None);

    let (job_fn, _) = g.add_node_or_get(GraphNode::new(
        "fn:cron",
        "CleanupExpired",
        NodeData::Function(FunctionProps {
            kind: FunctionKind::Method,
            language: Some("java".to_owned()),
            attributes: vec!["Scheduled(\"0 0 * * *\")".to_owned()],
            ..Default::default()
        }),
    ));
    g.set_owner(job_fn, Some(f), Some(p), 3);

    run_pass(&JobsPoliciesPass, &mut g, &mut scratch);

    match g.data(ep_pub) {
        NodeData::Endpoint(ep) => assert!(ep.is_anonymous, "[AllowAnonymous] must set is_anonymous=true"),
        other => panic!("unexpected: {other:?}"),
    }
    assert!(
        !g.collect_kind(NodeKind::Job).is_empty(),
        "@Scheduled function must materialize a Job node"
    );
}

#[test]
fn orm_sensitivity_pass_escalates_pii_to_secret_without_downgrading() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();

    let (tbl_users, _) = g.add_node_or_get(GraphNode::new(
        "tbl:users",
        "users",
        NodeData::Table(TableProps::default()),
    ));
    let (entity_user, _) = g.add_node_or_get(GraphNode::new(
        "sym:User",
        "User",
        NodeData::Type(TypeProps {
            kind: TypeKind::Class,
            ..Default::default()
        }),
    ));
    let (m_email, _) = g.add_node_or_get(GraphNode::new(
        "mem:email",
        "Email",
        NodeData::Member(MemberProps {
            kind: MemberKind::Property,
            ..Default::default()
        }),
    ));
    let (m_pwd, _) = g.add_node_or_get(GraphNode::new(
        "mem:pwd",
        "PasswordHash",
        NodeData::Member(MemberProps {
            kind: MemberKind::Property,
            ..Default::default()
        }),
    ));
    g.add_edge(entity_user, m_email, RelationshipKind::HasMember, EdgeData::None);

    // First pass with only Email -> Pii.
    run_pass(&OrmSensitivityPass, &mut g, &mut scratch);
    assert!(g.has_edge(entity_user, RelationshipKind::PersistedIn, tbl_users));
    match g.data(tbl_users) {
        NodeData::Table(tp) => assert_eq!(tp.sensitivity, DataSensitivity::Pii),
        other => panic!("unexpected: {other:?}"),
    }

    // Add PasswordHash -> escalates to Secret.
    g.add_edge(entity_user, m_pwd, RelationshipKind::HasMember, EdgeData::None);
    run_pass(&OrmSensitivityPass, &mut g, &mut scratch);
    match g.data(tbl_users) {
        NodeData::Table(tp) => assert_eq!(tp.sensitivity, DataSensitivity::Secret),
        other => panic!("unexpected: {other:?}"),
    }
}

// ============================================================================
// 5.6f DatabasesPass
// ============================================================================

#[test]
fn databases_pass_deduplicates_queries_normalizes_default_conn_and_materializes_dbcontext_and_dataset() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let _ss = add_semantic_struct(&mut g);
    let p_api = add_project(&mut g, "proj:api", "Api", "dotnet", "api");
    let p_ctx = add_project(&mut g, "proj:ctx", "CtxOnly", "dotnet", "ctx");
    let f_api = add_file(&mut g, "api/appsettings.json", "json", Some(p_api), 0);
    let f_ctx = add_file(&mut g, "ctx/AppDbContext.cs", "csharp", Some(p_ctx), 4);

    // 1. Two Queries with identical `sql_hash` -> tombstone merge into 1.
    let fn_a = add_fn(&mut g, "fn:a", "A", "csharp", Visibility::Public, Some(f_api), Some(p_api), 4);
    let fn_b = add_fn(&mut g, "fn:b", "B", "csharp", Visibility::Public, Some(f_api), Some(p_api), 4);
    let (q1, _) = g.add_node_or_get(GraphNode::new(
        "q:1",
        "SELECT * FROM orders",
        NodeData::Query(QueryProps {
            sql_hash: "deadbeef".to_owned(),
            ..Default::default()
        }),
    ));
    let (q2, _) = g.add_node_or_get(GraphNode::new(
        "q:2",
        "SELECT * FROM orders",
        NodeData::Query(QueryProps {
            sql_hash: "deadbeef".to_owned(),
            ..Default::default()
        }),
    ));
    g.add_edge(fn_a, q1, RelationshipKind::QueriesDb, EdgeData::None);
    g.add_edge(fn_b, q2, RelationshipKind::QueriesDb, EdgeData::None);

    // 2. Generic `DefaultConnection` Database + `config_kv` mapping to `orders_db`.
    let (db_generic, _) = g.add_node_or_get(GraphNode::new(
        ids::database_id("DefaultConnection"),
        "DefaultConnection",
        NodeData::Database(DatabaseProps {
            engine: Some(DatabaseEngineKind::PostgreSql),
            connection_name: Some("DefaultConnection".to_owned()),
            ..Default::default()
        }),
    ));
    g.set_owner(db_generic, Some(f_api), Some(p_api), 0);
    g.add_edge(p_api, db_generic, RelationshipKind::UsesDb, EdgeData::UsesDb(UsesDbEdgeProps::default()));
    scratch.config_kv.entry(f_api).or_default().push(ConfigEntry {
        key: "ConnectionStrings:DefaultConnection".to_owned(),
        value: "Host=localhost;Database=orders_db;Username=app".to_owned(),
        line: 3,
    });

    // 3. Non-default schema `analytics` on Table -> materializes `DataSet(analytics)`.
    let (tbl_an, _) = g.add_node_or_get(GraphNode::new(
        ids::table_id(Some("analytics"), "events"),
        "events",
        NodeData::Table(TableProps {
            schema: Some("analytics".to_owned()),
            ..Default::default()
        }),
    ));
    g.set_owner(tbl_an, Some(f_api), Some(p_api), 0);

    // 4. Non-test `DbContext` in `p_ctx` -> materializes concrete DB for `p_ctx`.
    let (dbctx, _) = g.add_node_or_get(GraphNode::new(
        "sym:ctx/AppDbContext.cs:Type:ReportingDbContext",
        "ReportingDbContext",
        NodeData::Type(TypeProps {
            kind: TypeKind::Class,
            language: Some("csharp".to_owned()),
            ..Default::default()
        }),
    ));
    g.set_owner(dbctx, Some(f_ctx), Some(p_ctx), 4);
    scratch.type_hints.insert(
        dbctx,
        TypeScratchHints {
            is_db_context: true,
            ..Default::default()
        },
    );

    run_pass(&DatabasesPass, &mut g, &mut scratch);

    assert_eq!(g.collect_kind(NodeKind::Query).len(), 1, "identical sql_hash queries must deduplicate");
    let surviving_q = g.collect_kind(NodeKind::Query)[0];
    assert!(g.has_edge(fn_a, RelationshipKind::QueriesDb, surviving_q));
    assert!(g.has_edge(fn_b, RelationshipKind::QueriesDb, surviving_q));

    let db_names: Vec<String> = g
        .collect_kind(NodeKind::Database)
        .into_iter()
        .map(|d| g.node(d).name.clone())
        .collect();
    assert!(
        db_names.iter().any(|n| n == "orders_db"),
        "DefaultConnection must normalize to orders_db: {db_names:?}"
    );
    assert!(
        g.out_edges(dbctx).any(|e| e.kind == RelationshipKind::UsesDb),
        "DbContext type must materialize a Database + UsesDb"
    );
    assert!(
        g.collect_kind(NodeKind::DataSet)
            .iter()
            .any(|&ds| g.node(ds).name == "analytics"),
        "non-default schema `analytics` must emit DataSet"
    );
}

// ============================================================================
// 5.7 ComplexityPass
// ============================================================================

#[test]
fn complexity_pass_propagates_loop_depth_and_caps_recursive_cycles() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();

    // Acyclic chain: A (loop=1) -> B (loop=1) -> C (loop=0)
    let a = add_fn(&mut g, "fn:a", "A", "csharp", Visibility::Public, None, None, 4);
    let b = add_fn(&mut g, "fn:b", "B", "csharp", Visibility::Public, None, None, 4);
    let c = add_fn(&mut g, "fn:c", "C", "csharp", Visibility::Public, None, None, 4);
    g.add_edge(a, b, RelationshipKind::Calls, EdgeData::None);
    g.add_edge(b, c, RelationshipKind::Calls, EdgeData::None);
    scratch.fn_hints.insert(a, FunctionScratchHints { local_max_loop_depth: 1, ..Default::default() });
    scratch.fn_hints.insert(b, FunctionScratchHints { local_max_loop_depth: 1, ..Default::default() });

    // Mutual cycle: X (loop=1) <-> Y (loop=1)
    let x = add_fn(&mut g, "fn:x", "X", "csharp", Visibility::Public, None, None, 4);
    let y = add_fn(&mut g, "fn:y", "Y", "csharp", Visibility::Public, None, None, 4);
    g.add_edge(x, y, RelationshipKind::Calls, EdgeData::None);
    g.add_edge(y, x, RelationshipKind::Calls, EdgeData::None);
    scratch.fn_hints.insert(x, FunctionScratchHints { local_max_loop_depth: 1, ..Default::default() });
    scratch.fn_hints.insert(y, FunctionScratchHints { local_max_loop_depth: 1, ..Default::default() });

    run_pass(&ComplexityPass, &mut g, &mut scratch);

    let depths = |idx: NodeIdx| match g.data(idx) {
        NodeData::Function(fp) => (fp.caller_loop_depth, fp.effective_loop_depth),
        other => panic!("unexpected: {other:?}"),
    };
    assert_eq!(depths(a), (0, 1));
    assert_eq!(depths(b), (1, 2));
    assert_eq!(depths(c), (2, 2));
    let (x_caller, x_eff) = depths(x);
    assert!(
        x_caller <= 8 && (2..=8).contains(&x_eff),
        "cycle must terminate & cap at 8: ({x_caller}, {x_eff})"
    );
}

// ============================================================================
// 5.8 AttributionPass & 5.9 DerivedEdgesPass
// ============================================================================

#[test]
fn attribution_pass_classifies_all_layers_roles_subscribes_to_worker_and_meta_aggregator() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let _ss = add_semantic_struct(&mut g);

    let (git_root, _) = g.add_node_or_get(
        GraphNode::new(
            ids::GIT_SETTINGS_ID,
            "git",
            NodeData::GitSettings(GitSettingsProps::default()),
        )
        .with_path(""),
    );

    // 1. Test project -> Tests / TestSuite
    let (p_test, _) = g.add_node_or_get(
        GraphNode::new(
            "proj:tests",
            "Api.Tests",
            NodeData::Project(ProjectProps {
                ecosystem: "dotnet".to_owned(),
                is_test: true,
                ..Default::default()
            }),
        )
        .with_path("tests/Api.Tests"),
    );

    // 2. Backend Service with Endpoint + Job -> ServicesBackend, Service (+ secondary Worker)
    let p_svc = add_project(&mut g, "proj:svc", "OrdersApi", "dotnet", "src/OrdersApi");
    let f_svc = add_file(&mut g, "src/OrdersApi/Api.cs", "csharp", Some(p_svc), 4);
    let (ep, _) = g.add_node_or_get(GraphNode::new(
        "ep:OrdersApi:GET:/orders",
        "GET:/orders",
        NodeData::Endpoint(EndpointProps {
            http_method: EndpointVerb::Get,
            route: "/orders".to_owned(),
            ..Default::default()
        }),
    ));
    g.set_owner(ep, Some(f_svc), Some(p_svc), 4);
    let (job, _) = g.add_node_or_get(GraphNode::new(
        "job:cleanup",
        "cleanup",
        NodeData::Job(JobProps::default()),
    ));
    g.set_owner(job, Some(f_svc), Some(p_svc), 4);

    // 3. Worker via `SubscribesTo` topic consumer -> ServicesBackend, Worker
    let p_worker = add_project(&mut g, "proj:worker", "EventsWorker", "dotnet", "src/EventsWorker");
    let f_worker = add_file(&mut g, "src/EventsWorker/Consumer.cs", "csharp", Some(p_worker), 4);
    let worker_fn = add_fn(&mut g, "fn:w:on", "OnEvent", "csharp", Visibility::Public, Some(f_worker), Some(p_worker), 4);
    let (topic, _) = g.add_node_or_get(GraphNode::new(
        ids::topic_id("orders.created"),
        "orders.created",
        NodeData::Topic(TopicProps::default()),
    ));
    g.add_edge(worker_fn, topic, RelationshipKind::SubscribesTo, EdgeData::None);

    // 4. Frontend App via `Renders` edge -> UiPresentation, App
    let p_ui = add_project(&mut g, "proj:ui", "AdminUi", "js", "src/AdminUi");
    let f_ui = add_file(&mut g, "src/AdminUi/App.tsx", "typescript", Some(p_ui), 1);
    let (comp_a, _) = g.add_node_or_get(GraphNode::new(
        "sym:ui:App",
        "App",
        NodeData::Type(TypeProps {
            kind: TypeKind::Component,
            ..Default::default()
        }),
    ));
    let (comp_b, _) = g.add_node_or_get(GraphNode::new(
        "sym:ui:Nav",
        "Nav",
        NodeData::Type(TypeProps {
            kind: TypeKind::Component,
            ..Default::default()
        }),
    ));
    g.set_owner(comp_a, Some(f_ui), Some(p_ui), 1);
    g.set_owner(comp_b, Some(f_ui), Some(p_ui), 1);
    g.add_edge(comp_a, comp_b, RelationshipKind::Renders, EdgeData::None);

    // 5. InfrastructureData via `UsesDb` -> InfrastructureData, Library
    let p_data = add_project(&mut g, "proj:data", "Persistence", "dotnet", "src/Persistence");
    let _f_data = add_file(&mut g, "src/Persistence/Repo.cs", "csharp", Some(p_data), 4);
    let (db, _) = g.add_node_or_get(GraphNode::new("db:main", "main", NodeData::Database(DatabaseProps::default())));
    g.add_edge(p_data, db, RelationshipKind::UsesDb, EdgeData::None);

    // 6. CoreDomain library depended on by `OrdersApi` -> CoreDomain, Library
    let p_core = add_project(&mut g, "proj:core", "Domain", "dotnet", "src/Domain");
    let _f_core = add_file(&mut g, "src/Domain/Order.cs", "csharp", Some(p_core), 4);
    g.add_edge(p_svc, p_core, RelationshipKind::DependsOn, EdgeData::None);

    // 7. CliTool via CLI EntryPoint
    let p_cli = add_project(&mut g, "proj:cli", "MyCli", "rust", "src/MyCli");
    let _f_cli = add_file(&mut g, "src/MyCli/main.rs", "rust", Some(p_cli), 6);
    let (cli_ep, _) = g.add_node_or_get(GraphNode::new(
        "entry:cli",
        "main",
        NodeData::EntryPoint(EntryPointProps {
            kind: "cli".to_owned(),
            ..Default::default()
        }),
    ));
    g.add_edge(p_cli, cli_ep, RelationshipKind::HasEntrypoint, EdgeData::None);

    // 8. Sourceless meta-project (no owned source files, only project dep) -> `is_aggregator = true`, NO role!
    let p_meta = add_project(&mut g, "proj:meta", "MetaRoot", "js", "");
    g.add_edge(p_meta, p_core, RelationshipKind::DependsOn, EdgeData::None);

    run_pass(&AttributionPass, &mut g, &mut scratch);

    let proj_props = |idx: NodeIdx| match g.data(idx) {
        NodeData::Project(pp) => pp.clone(),
        other => panic!("unexpected: {other:?}"),
    };

    assert_eq!(proj_props(p_test).layer, Some(ProjectLayer::Tests));
    assert_eq!(proj_props(p_svc).layer, Some(ProjectLayer::ServicesBackend));
    assert_eq!(proj_props(p_svc).role, "Service");
    assert!(proj_props(p_svc).secondary_roles.contains(&"Worker".to_owned()));

    assert_eq!(proj_props(p_worker).layer, Some(ProjectLayer::ServicesBackend));
    assert_eq!(proj_props(p_worker).role, "Worker", "SubscribesTo must classify project as Worker");

    assert_eq!(proj_props(p_ui).layer, Some(ProjectLayer::UiPresentation));
    assert_eq!(proj_props(p_ui).role, "App");

    assert_eq!(proj_props(p_data).layer, Some(ProjectLayer::InfrastructureData));
    assert_eq!(proj_props(p_core).layer, Some(ProjectLayer::CoreDomain));
    assert_eq!(proj_props(p_cli).role, "CliTool");

    assert!(proj_props(p_meta).is_aggregator, "sourceless meta project must become aggregator");
    assert!(g.has_edge(p_svc, RelationshipKind::UsesGit, git_root));
}

#[test]
fn derived_edges_pass_rolls_up_role_implemented_by_exposes_and_cross_service_calls() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let _ss = add_semantic_struct(&mut g);

    let p_web = add_project(&mut g, "proj:web", "WebUi", "js", "web");
    let f_web = add_file(&mut g, "web/App.tsx", "typescript", Some(p_web), 1);
    let web_fn = add_fn(&mut g, "fn:web:fetch", "fetchOrders", "typescript", Visibility::Public, Some(f_web), Some(p_web), 1);
    let (role_app, _) = g.add_node_or_get(GraphNode::new(
        "ws:app:webui",
        "WebUi",
        NodeData::ProjectRole {
            role_kind: NodeKind::App,
            props: ProjectProps::default(),
        },
    ));
    g.add_edge(role_app, p_web, RelationshipKind::BelongsTo, EdgeData::None);

    let p_api = add_project(&mut g, "proj:api", "OrdersApi", "dotnet", "api");
    let f_api = add_file(&mut g, "api/Orders.cs", "csharp", Some(p_api), 4);
    let (role_svc, _) = g.add_node_or_get(GraphNode::new(
        "ws:s:ordersapi",
        "OrdersApi",
        NodeData::ProjectRole {
            role_kind: NodeKind::Service,
            props: ProjectProps::default(),
        },
    ));
    g.add_edge(role_svc, p_api, RelationshipKind::BelongsTo, EdgeData::None);

    let (ep, _) = g.add_node_or_get(GraphNode::new(
        "ep:OrdersApi:GET:/orders",
        "GET:/orders",
        NodeData::Endpoint(EndpointProps {
            http_method: EndpointVerb::Get,
            route: "/orders".to_owned(),
            ..Default::default()
        }),
    ));
    g.set_owner(ep, Some(f_api), Some(p_api), 4);
    g.add_edge(web_fn, ep, RelationshipKind::CallsEndpoint, EdgeData::None);

    run_pass(&DerivedEdgesPass, &mut g, &mut scratch);

    assert!(g.has_edge(role_app, RelationshipKind::ImplementedBy, p_web));
    assert!(g.has_edge(role_svc, RelationshipKind::ImplementedBy, p_api));
    assert!(g.has_edge(role_svc, RelationshipKind::Exposes, ep));
    assert!(
        g.has_edge(p_web, RelationshipKind::CallsEndpoint, ep)
            || g.has_edge(role_app, RelationshipKind::ServiceCall, role_svc)
            || g.has_edge(p_web, RelationshipKind::ServiceCall, p_api),
        "cross-project CallsEndpoint must roll up to project/role architectural edges"
    );
}

#[test]
fn constants_pass_unquotes_multiline_and_raw_strings_and_folds_endpoint_preserving_params() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let p = add_project(&mut g, "proj:api", "Api", "rust", "api");
    let f = add_file(&mut g, "api/routes.rs", "rust", Some(p), 6);

    let (m_raw, _) = g.add_node_or_get(GraphNode::new(
        "mem:raw",
        "API_SEG",
        NodeData::Member(MemberProps {
            kind: MemberKind::Constant,
            is_constant: true,
            initializer_preview: Some("r#\"v2/catalog\"#".to_owned()),
            ..Default::default()
        }),
    ));
    let (m_py, _) = g.add_node_or_get(GraphNode::new(
        "mem:py",
        "PY_HOST",
        NodeData::Member(MemberProps {
            kind: MemberKind::Constant,
            is_constant: true,
            initializer_preview: Some("\"\"\"https://catalog.internal\"\"\"".to_owned()),
            ..Default::default()
        }),
    ));
    g.set_owner(m_raw, Some(f), Some(p), 6);
    g.set_owner(m_py, Some(f), Some(p), 2);

    let (ep, _) = g.add_node_or_get(GraphNode::new(
        "ep:Api:GET:/{API_SEG}/items/{id}",
        "GET:/{API_SEG}/items/{id}",
        NodeData::Endpoint(EndpointProps {
            protocol: EndpointProtocol::Rest,
            http_method: EndpointVerb::Get,
            route: "/{API_SEG}/items/{id}".to_owned(),
            project_name: Some("Api".to_owned()),
            ..Default::default()
        }),
    ));
    g.set_owner(ep, Some(f), Some(p), 6);

    let (ext, _) = g.add_node_or_get(GraphNode::new(
        "ext:Api:1",
        "catalog",
        NodeData::ExternalService(ExternalServiceProps {
            target: "{PY_HOST}/{API_SEG}/items".to_owned(),
            target_kind: TargetRefKind::TemplateExpr,
            ..Default::default()
        }),
    ));
    g.set_owner(ext, Some(f), Some(p), 6);

    run_pass(&ConstantsPass, &mut g, &mut scratch);

    match g.data(ep) {
        NodeData::Endpoint(e) => assert_eq!(
            e.route, "/v2/catalog/items/{id}",
            "constant folded while preserving dynamic {{id}} path param"
        ),
        other => panic!("unexpected: {other:?}"),
    }
    match g.data(ext) {
        NodeData::ExternalService(es) => {
            assert_eq!(es.target, "https://catalog.internal/v2/catalog/items");
            assert_eq!(es.target_kind, TargetRefKind::Concrete);
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn symbol_resolution_projects_interface_implements_ctors_detached_rust_impl_and_member_access() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let p = add_project(&mut g, "proj:app", "App", "rust", "app");
    let f = add_file(&mut g, "app/lib.rs", "rust", Some(p), 6);

    // 1. Class inheriting Interface -> emits BOTH InheritsFrom AND Implements.
    let (iface, _) = g.add_node_or_get(GraphNode::new(
        "sym:IStore",
        "IStore",
        NodeData::Type(TypeProps {
            kind: TypeKind::Interface,
            language: Some("rust".to_owned()),
            visibility: Visibility::Public,
            ..Default::default()
        }),
    ));
    let (cls, _) = g.add_node_or_get(GraphNode::new(
        "sym:SqlStore",
        "SqlStore",
        NodeData::Type(TypeProps {
            kind: TypeKind::Class,
            language: Some("rust".to_owned()),
            visibility: Visibility::Public,
            ..Default::default()
        }),
    ));
    let (ctor, _) = g.add_node_or_get(GraphNode::new(
        "fn:SqlStore:ctor",
        "SqlStore",
        NodeData::Function(FunctionProps {
            kind: FunctionKind::Constructor,
            language: Some("rust".to_owned()),
            visibility: Visibility::Public,
            ..Default::default()
        }),
    ));
    g.set_owner(iface, Some(f), Some(p), 6);
    g.set_owner(cls, Some(f), Some(p), 6);
    g.set_owner(ctor, Some(f), Some(p), 6);
    g.add_edge(cls, ctor, RelationshipKind::HasMethod, EdgeData::None);

    // 2. Detached Rust `impl Trait for Struct` (`source = File`, `receiver = Some("MyStruct")`).
    let (trait_t, _) = g.add_node_or_get(GraphNode::new(
        "sym:Runner",
        "Runner",
        NodeData::Type(TypeProps {
            kind: TypeKind::Trait,
            language: Some("rust".to_owned()),
            visibility: Visibility::Public,
            ..Default::default()
        }),
    ));
    let (struct_t, _) = g.add_node_or_get(GraphNode::new(
        "sym:JobRunner",
        "JobRunner",
        NodeData::Type(TypeProps {
            kind: TypeKind::Struct,
            language: Some("rust".to_owned()),
            visibility: Visibility::Public,
            ..Default::default()
        }),
    ));
    let (repo_field, _) = g.add_node_or_get(GraphNode::new(
        "mem:JobRunner:_repo",
        "_repo",
        NodeData::Member(MemberProps {
            kind: MemberKind::Field,
            ..Default::default()
        }),
    ));
    let runner_fn = add_fn(&mut g, "fn:JobRunner:run", "run", "rust", Visibility::Public, Some(f), Some(p), 6);
    g.set_owner(trait_t, Some(f), Some(p), 6);
    g.set_owner(struct_t, Some(f), Some(p), 6);
    g.set_owner(repo_field, Some(f), Some(p), 6);
    g.add_edge(struct_t, repo_field, RelationshipKind::HasMember, EdgeData::None);
    g.add_edge(struct_t, runner_fn, RelationshipKind::HasMethod, EdgeData::None);

    scratch.unresolved_refs.push(ScratchUnresolvedRef {
        source: cls,
        target_name: "IStore".to_owned(),
        receiver: None,
        kind: RelationshipKind::InheritsFrom,
        line: Some(1),
        col: None,
        runtime_family: 6,
    });
    scratch.unresolved_refs.push(ScratchUnresolvedRef {
        source: runner_fn,
        target_name: "SqlStore".to_owned(),
        receiver: None,
        kind: RelationshipKind::Instantiates,
        line: Some(10),
        col: None,
        runtime_family: 6,
    });
    scratch.unresolved_refs.push(ScratchUnresolvedRef {
        source: f,
        target_name: "Runner".to_owned(),
        receiver: Some("JobRunner".to_owned()),
        kind: RelationshipKind::Implements,
        line: Some(20),
        col: None,
        runtime_family: 6,
    });
    scratch.unresolved_refs.push(ScratchUnresolvedRef {
        source: runner_fn,
        target_name: "save".to_owned(),
        receiver: Some("self._repo".to_owned()),
        kind: RelationshipKind::Calls,
        line: Some(25),
        col: None,
        runtime_family: 6,
    });

    run_pass(&SymbolResolutionPass, &mut g, &mut scratch);

    assert!(g.has_edge(cls, RelationshipKind::InheritsFrom, iface));
    assert!(g.has_edge(cls, RelationshipKind::Implements, iface), "class->interface must project Implements");
    assert!(g.has_edge(runner_fn, RelationshipKind::Instantiates, cls));
    assert!(g.has_edge(runner_fn, RelationshipKind::Calls, cls));
    assert!(g.has_edge(runner_fn, RelationshipKind::Instantiates, ctor), "Instantiates must link constructor");
    assert!(g.has_edge(struct_t, RelationshipKind::Implements, trait_t), "detached impl Trait for Struct");
    assert!(g.has_edge(repo_field, RelationshipKind::AccessedBy, runner_fn), "self._repo.save must emit AccessedBy");
}

#[test]
fn symbol_resolution_enforces_strict_ecosystem_project_reachability() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let p_a = add_project(&mut g, "proj:a", "ProjA", "dotnet", "a");
    let p_b = add_project(&mut g, "proj:b", "ProjB", "dotnet", "b");
    let p_c = add_project(&mut g, "proj:c", "ProjC", "dotnet", "c");
    // Declaring a Project -> Project dependency activates strict reachability for `dotnet`.
    g.add_edge(p_a, p_c, RelationshipKind::DependsOn, EdgeData::None);

    let f_a = add_file(&mut g, "a/Caller.cs", "csharp", Some(p_a), 4);
    let f_b = add_file(&mut g, "b/Secret.cs", "csharp", Some(p_b), 4);
    let f_c = add_file(&mut g, "c/Shared.cs", "csharp", Some(p_c), 4);

    let caller = add_fn(&mut g, "fn:a:go", "Go", "csharp", Visibility::Public, Some(f_a), Some(p_a), 4);
    let unreachable = add_fn(&mut g, "fn:b:only", "OnlyInB", "csharp", Visibility::Public, Some(f_b), Some(p_b), 4);
    let reachable = add_fn(&mut g, "fn:c:ok", "SharedHelper", "csharp", Visibility::Public, Some(f_c), Some(p_c), 4);

    scratch.unresolved_refs.push(ScratchUnresolvedRef {
        source: caller,
        target_name: "OnlyInB".to_owned(),
        receiver: None,
        kind: RelationshipKind::Calls,
        line: Some(5),
        col: None,
        runtime_family: 4,
    });
    scratch.unresolved_refs.push(ScratchUnresolvedRef {
        source: caller,
        target_name: "SharedHelper".to_owned(),
        receiver: None,
        kind: RelationshipKind::Calls,
        line: Some(6),
        col: None,
        runtime_family: 4,
    });

    run_pass(&SymbolResolutionPass, &mut g, &mut scratch);
    assert!(
        g.has_edge(caller, RelationshipKind::Calls, reachable),
        "reachable ProjA -> ProjC call must resolve"
    );
    assert!(
        !g.has_edge(caller, RelationshipKind::Calls, unreachable),
        "strict dotnet ecosystem must block unreachable call to ProjB"
    );

    // Once `ProjA -[:DEPENDS_ON]-> ProjB` exists, the exact same call resolves cleanly!
    g.add_edge(p_a, p_b, RelationshipKind::DependsOn, EdgeData::None);
    run_pass(&SymbolResolutionPass, &mut g, &mut scratch);
    assert!(
        g.has_edge(caller, RelationshipKind::Calls, unreachable),
        "adding ProjA -> ProjB DependsOn must unlock resolution"
    );
}

#[test]
fn arg_propagation_emits_flows_to_and_targeted_by_for_table_and_endpoint() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let p = add_project(&mut g, "proj:api", "Api", "typescript", "api");
    let f = add_file(&mut g, "api/service.ts", "typescript", Some(p), 1);

    let caller = add_fn(&mut g, "fn:caller", "fetchUserOrders", "typescript", Visibility::Public, Some(f), Some(p), 1);
    let callee = add_fn(&mut g, "fn:callee", "runQuery", "typescript", Visibility::Public, Some(f), Some(p), 1);
    g.add_edge(caller, callee, RelationshipKind::Calls, EdgeData::None);

    let (caller_param, _) = g.add_node_or_get(GraphNode::new(
        "param:caller:tbl",
        "tableName",
        NodeData::Parameter(ParameterProps {
            position: 0,
            ..Default::default()
        }),
    ));
    let (callee_param, _) = g.add_node_or_get(GraphNode::new(
        "param:callee:sql",
        "sql",
        NodeData::Parameter(ParameterProps {
            position: 0,
            nature: Some(ParameterNature::SqlQuery),
            ..Default::default()
        }),
    ));
    g.add_edge(caller, caller_param, RelationshipKind::HasParameter, EdgeData::None);
    g.add_edge(callee, callee_param, RelationshipKind::HasParameter, EdgeData::None);
    scratch.fn_params.push(FnParamSignal {
        function: caller,
        position: 0,
        name: "tableName".to_owned(),
        data_type: Some("string".to_owned()),
        nature: None,
    });
    scratch.fn_params.push(FnParamSignal {
        function: callee,
        position: 0,
        name: "sql".to_owned(),
        data_type: Some("string".to_owned()),
        nature: Some(ParameterNature::SqlQuery),
    });

    let (tbl, _) = g.add_node_or_get(GraphNode::new(
        "tbl:orders",
        "orders",
        NodeData::Table(TableProps::default()),
    ));
    g.add_edge(caller, tbl, RelationshipKind::ReadsFrom, EdgeData::None);

    let (arg_node, _) = g.add_node_or_get(GraphNode::new(
        ids::call_argument_id("api/service.ts", 15, 0, 0),
        "tableName",
        NodeData::CallArgument(ce_ontology::CallArgumentProps {
            position: 0,
            expression: "tableName".to_owned(),
            line: 15,
            callee: Some("runQuery".to_owned()),
            resolved_value: Some("SELECT * FROM orders".to_owned()),
            ..Default::default()
        }),
    ));
    g.set_owner(arg_node, Some(f), Some(p), 1);
    g.add_edge(caller, arg_node, RelationshipKind::PassesArgument, EdgeData::None);

    scratch.call_slices.push(CallSliceSignal {
        caller,
        callee_name: "runQuery".to_owned(),
        receiver: None,
        arg_index: 0,
        raw_expr: "tableName".to_owned(),
        resolved_value: Some("SELECT * FROM orders".to_owned()),
        role: CallLiteralRole::Business,
        line: 15,
    });

    run_pass(&ArgPropagationPass, &mut g, &mut scratch);

    assert!(g.has_edge(caller_param, RelationshipKind::FlowsTo, arg_node), "caller param -> CallArgument FlowsTo");
    assert!(g.has_edge(arg_node, RelationshipKind::FlowsTo, callee_param), "CallArgument -> callee param FlowsTo");
    assert!(g.has_edge(tbl, RelationshipKind::TargetedBy, arg_node), "Table -[:TARGETED_BY]-> CallArgument");
}

#[test]
fn late_binding_checks_http_verbs_workers_dev_host_and_rejects_wildcards() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let p_worker = add_project(&mut g, "proj:worker", "edge-billing", "js", "edge-billing");
    let p_web = add_project(&mut g, "proj:web", "web", "js", "web");
    let f_w = add_file(&mut g, "edge-billing/index.ts", "typescript", Some(p_worker), 1);
    let f_web = add_file(&mut g, "web/client.ts", "typescript", Some(p_web), 1);

    let (ep_get, _) = g.add_node_or_get(GraphNode::new(
        "ep:edge-billing:GET:/charge",
        "GET:/charge",
        NodeData::Endpoint(EndpointProps {
            protocol: EndpointProtocol::Rest,
            http_method: EndpointVerb::Get,
            route: "/charge".to_owned(),
            project_name: Some("edge-billing".to_owned()),
            ..Default::default()
        }),
    ));
    g.set_owner(ep_get, Some(f_w), Some(p_worker), 1);

    let caller = add_fn(&mut g, "fn:web:pay", "pay", "typescript", Visibility::Public, Some(f_web), Some(p_web), 1);

    // POST to a GET-only endpoint must NOT bind CallsEndpoint, while workers.dev host binds Project -> Project ServiceCall!
    let (ext_post, _) = g.add_node_or_get(GraphNode::new(
        "ext:web:workers",
        "edge-billing.myacct.workers.dev",
        NodeData::ExternalService(ExternalServiceProps {
            target: "https://edge-billing.myacct.workers.dev/charge".to_owned(),
            target_kind: TargetRefKind::Concrete,
            http_method: Some(EndpointVerb::Post),
            ..Default::default()
        }),
    ));
    g.set_owner(ext_post, Some(f_web), Some(p_web), 1);
    g.add_edge(caller, ext_post, RelationshipKind::ServiceCall, EdgeData::None);

    // Wildcard garbage target must be tombstoned.
    let (ext_wild, _) = g.add_node_or_get(GraphNode::new(
        "ext:web:wild",
        "*",
        NodeData::ExternalService(ExternalServiceProps {
            target: "/*".to_owned(),
            target_kind: TargetRefKind::RelativeRoute,
            ..Default::default()
        }),
    ));
    g.set_owner(ext_wild, Some(f_web), Some(p_web), 1);

    run_pass(&LateBindingPass, &mut g, &mut scratch);

    assert!(!g.has_edge(caller, RelationshipKind::CallsEndpoint, ep_get), "POST must not bind to GET endpoint");
    assert!(
        g.has_edge(p_web, RelationshipKind::ServiceCall, p_worker),
        "*.workers.dev subdomain must link caller project -> worker project via ServiceCall"
    );
    assert!(!g.is_alive(ext_wild), "wildcard garbage ExternalService must be pruned");
}

#[test]
fn databases_pass_emits_standalone_schema_without_db_and_skips_default_datasets_and_consolidates_orm() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let _ss = add_semantic_struct(&mut g);

    // Project with NO concrete database, only a `pg` package + generic `TypeORM` DB placeholder.
    let p_orm = add_project(&mut g, "proj:orm", "OrdersSvc", "js", "orders");
    let f_orm = add_file(&mut g, "orders/repo.ts", "typescript", Some(p_orm), 1);
    let (pg_pkg, _) = g.add_node_or_get(GraphNode::new(
        ids::package_id("js", "pg"),
        "pg",
        NodeData::Package(PackageProps {
            ecosystem: "js".to_owned(),
            ..Default::default()
        }),
    ));
    g.add_edge(p_orm, pg_pkg, RelationshipKind::DependsOn, EdgeData::None);
    let (orm_db, _) = g.add_node_or_get(GraphNode::new(
        ids::database_id("TypeORM"),
        "TypeORM",
        NodeData::Database(DatabaseProps::default()),
    ));
    g.set_owner(orm_db, Some(f_orm), Some(p_orm), 1);
    g.add_edge(p_orm, orm_db, RelationshipKind::UsesDb, EdgeData::None);

    // Table with `public` schema -> must NOT emit DataSet("public")!
    let (tbl_pub, _) = g.add_node_or_get(GraphNode::new(
        ids::table_id(Some("public"), "orders"),
        "orders",
        NodeData::Table(TableProps {
            schema: Some("public".to_owned()),
            ..Default::default()
        }),
    ));
    g.set_owner(tbl_pub, Some(f_orm), Some(p_orm), 1);

    run_pass(&DatabasesPass, &mut g, &mut scratch);

    let db_names: Vec<String> = g
        .collect_kind(NodeKind::Database)
        .into_iter()
        .map(|d| g.node(d).name.clone())
        .collect();
    assert!(
        db_names.iter().any(|n| n.eq_ignore_ascii_case("PostgreSQL.OrdersSvc")),
        "generic TypeORM placeholder should consolidate into PostgreSQL.OrdersSvc: {db_names:?}"
    );
    assert!(
        !g.collect_kind(NodeKind::DataSet)
            .iter()
            .any(|&ds| g.node(ds).name.eq_ignore_ascii_case("public")),
        "default schema `public` must not emit a DataSet node"
    );

    // Separate graph with NO Database at all -> schema-qualified Table gets standalone DbSchema!
    let mut g2 = WorkGraph::new();
    let mut scratch2 = AnalysisScratch::default();
    let (tbl_iso, _) = g2.add_node_or_get(GraphNode::new(
        ids::table_id(Some("ledger"), "entries"),
        "entries",
        NodeData::Table(TableProps {
            schema: Some("ledger".to_owned()),
            ..Default::default()
        }),
    ));
    run_pass(&DatabasesPass, &mut g2, &mut scratch2);
    let schemas = g2.collect_kind(NodeKind::DbSchema);
    assert_eq!(schemas.len(), 1, "unattached table with schema must materialize 1 standalone DbSchema");
    assert!(g2.has_edge(schemas[0], RelationshipKind::Contains, tbl_iso));
}

#[test]
fn attribution_pass_disambiguates_duplicate_project_names_and_picks_nearest_git_submodule() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let _ss = add_semantic_struct(&mut g);

    let (git_root, _) = g.add_node_or_get(
        GraphNode::new(ids::GIT_SETTINGS_ID, "git", NodeData::GitSettings(GitSettingsProps::default()))
            .with_path(""),
    );
    let (git_sub, _) = g.add_node_or_get(
        GraphNode::new("git:sub", "git:sub", NodeData::GitSettings(GitSettingsProps::default()))
            .with_path("subrepo"),
    );

    let p1 = add_project(&mut g, "proj:a:shared", "shared", "js", "packages/a/shared");
    let _f1 = add_file(&mut g, "packages/a/shared/index.ts", "typescript", Some(p1), 1);
    let p2 = add_project(&mut g, "proj:b:shared", "shared", "js", "subrepo/shared");
    let _f2 = add_file(&mut g, "subrepo/shared/index.ts", "typescript", Some(p2), 1);

    run_pass(&AttributionPass, &mut g, &mut scratch);

    let libs = g.collect_kind(NodeKind::Library);
    assert_eq!(libs.len(), 2, "duplicate project names must produce 2 distinct Library role nodes");
    let lib_ids: Vec<&str> = libs.iter().map(|&l| g.node(l).id.as_str()).collect();
    assert_ne!(lib_ids[0], lib_ids[1]);
    assert!(lib_ids.iter().all(|id| id.contains('@')), "duplicate role IDs must include @path: {lib_ids:?}");

    assert!(g.has_edge(p1, RelationshipKind::UsesGit, git_root), "root project uses root git");
    assert!(g.has_edge(p2, RelationshipKind::UsesGit, git_sub), "nested submodule project uses nearest git");
    assert!(!g.has_edge(p2, RelationshipKind::UsesGit, git_root));
}

#[test]
fn derived_edges_pass_rolls_up_db_tables_topics_and_links_entrypoint_to_module_init() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let _ss = add_semantic_struct(&mut g);

    let p = add_project(&mut g, "proj:svc", "BillingSvc", "python", "billing");
    let f = add_file(&mut g, "billing/main.py", "python", Some(p), 2);
    let (role_svc, _) = g.add_node_or_get(GraphNode::new(
        "ws:s:billingsvc",
        "BillingSvc",
        NodeData::ProjectRole {
            role_kind: NodeKind::Service,
            props: ProjectProps::default(),
        },
    ));
    g.add_edge(role_svc, p, RelationshipKind::BelongsTo, EdgeData::None);

    let (repo_ty, _) = g.add_node_or_get(GraphNode::new(
        "sym:billing:InvoiceRepo",
        "InvoiceRepo",
        NodeData::Type(TypeProps {
            kind: TypeKind::Class,
            language: Some("python".to_owned()),
            ..Default::default()
        }),
    ));
    g.set_owner(repo_ty, Some(f), Some(p), 2);
    let mod_init = add_fn(&mut g, "fn:billing:init", "<module_init>", "python", Visibility::Public, Some(f), Some(p), 2);
    let main_fn = add_fn(&mut g, "fn:billing:main", "main", "python", Visibility::Public, Some(f), Some(p), 2);
    g.add_edge(repo_ty, main_fn, RelationshipKind::HasMethod, EdgeData::None);
    let (entry, _) = g.add_node_or_get(GraphNode::new(
        "entry:billing:main",
        "main.py",
        NodeData::EntryPoint(EntryPointProps {
            kind: "script".to_owned(),
            ..Default::default()
        }),
    ));
    g.set_owner(entry, Some(f), Some(p), 2);
    g.add_edge(entry, f, RelationshipKind::DeclaredIn, EdgeData::None);

    let (tbl, _) = g.add_node_or_get(GraphNode::new("tbl:invoices", "invoices", NodeData::Table(TableProps::default())));
    let (topic, _) = g.add_node_or_get(GraphNode::new(ids::topic_id("invoices.paid"), "invoices.paid", NodeData::Topic(TopicProps::default())));
    g.add_edge(main_fn, tbl, RelationshipKind::WritesTo, EdgeData::None);
    g.add_edge(main_fn, topic, RelationshipKind::PublishesTo, EdgeData::None);

    run_pass(&DerivedEdgesPass, &mut g, &mut scratch);

    assert!(g.has_edge(tbl, RelationshipKind::AccessedBy, main_fn), "Table -[:ACCESSED_BY]-> Function");
    assert!(g.has_edge(repo_ty, RelationshipKind::WritesTo, tbl), "Owner Type rolls up WritesTo Table");
    assert!(g.has_edge(tbl, RelationshipKind::AccessedBy, repo_ty), "Table -[:ACCESSED_BY]-> Owner Type");
    assert!(g.has_edge(role_svc, RelationshipKind::PublishesTo, topic), "Service role rolls up PublishesTo Topic");
    assert!(
        g.has_edge(entry, RelationshipKind::Triggers, mod_init),
        "file-scoped EntryPoint prefers <module_init> over main"
    );
}

#[test]
fn constants_pass_never_corrupts_literal_rest_routes_with_member_expressions() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();

    let p_fe = add_project(&mut g, "proj:fe", "fe", "js", "src/services/fe");
    let f_fe = add_file(&mut g, "src/services/fe/grid.ts", "typescript", Some(p_fe), 1);
    let (m_api, _) = g.add_node_or_get(GraphNode::new(
        "mem:fe:api",
        "api",
        NodeData::Member(MemberProps {
            kind: MemberKind::Constant,
            is_constant: true,
            initializer_preview: Some("event.api".to_owned()),
            ..Default::default()
        }),
    ));
    g.set_owner(m_api, Some(f_fe), Some(p_fe), 1);

    let p_svc = add_project(&mut g, "proj:adhub", "ad-hub", "js", "src/services/ad-hub");
    let f_svc = add_file(&mut g, "src/services/ad-hub/ctrl.ts", "typescript", Some(p_svc), 1);
    let (ep, _) = g.add_node_or_get(GraphNode::new(
        "ep:ad-hub:GET:/api/v1/ad-formats",
        "GET:/api/v1/ad-formats",
        NodeData::Endpoint(EndpointProps {
            protocol: EndpointProtocol::Rest,
            http_method: EndpointVerb::Get,
            route: "/api/v1/ad-formats".to_owned(),
            project_name: Some("ad-hub".to_owned()),
            ..Default::default()
        }),
    ));
    g.set_owner(ep, Some(f_svc), Some(p_svc), 1);

    run_pass(&ConstantsPass, &mut g, &mut scratch);

    match g.data(ep) {
        NodeData::Endpoint(e) => assert_eq!(
            e.route, "/api/v1/ad-formats",
            "literal REST segment `api` must never be rewritten by unrelated `api = event.api` member"
        ),
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn constants_and_late_binding_resolve_multi_env_spa_and_factory_template_calls() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();

    let p_fe = add_project(&mut g, "proj:fe", "fe", "js", "src/services/fe");
    let f_env_base = add_file(&mut g, "src/services/fe/src/environments/environment.ts", "typescript", Some(p_fe), 1);
    let f_env_prod = add_file(&mut g, "src/services/fe/src/environments/environment.prod.ts", "typescript", Some(p_fe), 1);
    let f_fe_client = add_file(&mut g, "src/services/fe/src/app/client.ts", "typescript", Some(p_fe), 1);

    let p_sched = add_project(&mut g, "proj:sched", "action-scheduler", "js", "src/services/action-scheduler");
    let f_sched = add_file(&mut g, "src/services/action-scheduler/ctrl.ts", "typescript", Some(p_sched), 1);

    let p_bff = add_project(&mut g, "proj:bff", "bff", "js", "src/services/bff");
    let f_bff = add_file(&mut g, "src/services/bff/ctrl.ts", "typescript", Some(p_bff), 1);

    let p_bundle = add_project(&mut g, "proj:bundle", "bundle", "js", "src/services/bundle");
    let f_bundle_consts = add_file(&mut g, "src/services/bundle/src/consts.ts", "typescript", Some(p_bundle), 1);
    let f_bundle_svc = add_file(&mut g, "src/services/bundle/src/domains.ts", "typescript", Some(p_bundle), 1);

    let p_dom2 = add_project(&mut g, "proj:dom2", "domain-v2", "js", "src/services/domain-v2");
    let f_dom2 = add_file(&mut g, "src/services/domain-v2/ctrl.ts", "typescript", Some(p_dom2), 1);

    let p_notif = add_project(&mut g, "proj:notif", "notifier", "js", "src/services/notifier");
    let f_notif = add_file(&mut g, "src/services/notifier/ctrl.ts", "typescript", Some(p_notif), 1);

    // Multi-env sibling files: `environment.ts` has paths, `environment.prod.ts` has empty string + prod URL.
    scratch.const_tables.entry(f_env_base).or_default().extend([
        ConstEntry {
            name: "environment.action_scheduler_service".into(),
            value: "/action_scheduler_service".into(),
            is_exported: true,
            is_call_derived: false,
        },
        ConstEntry {
            name: "environment.bff_service".into(),
            value: "/bff_service".into(),
            is_exported: true,
            is_call_derived: false,
        },
    ]);
    scratch.const_tables.entry(f_env_prod).or_default().extend([
        ConstEntry {
            name: "environment.action_scheduler_service".into(),
            value: String::new(),
            is_exported: true,
            is_call_derived: false,
        },
        ConstEntry {
            name: "environment.bff_service".into(),
            value: "https://bff.example.biz".into(),
            is_exported: true,
            is_call_derived: false,
        },
    ]);
    // Factory call-derived const in backend `bundle`: `export const DOMAIN_V2_HOST = LINK_GENERATOR('domain-v2')`.
    scratch.const_tables.entry(f_bundle_consts).or_default().push(ConstEntry {
        name: "DOMAIN_V2_HOST".into(),
        value: "domain-v2".into(),
        is_exported: true,
        is_call_derived: true,
    });

    let (ep_sched, _) = g.add_node_or_get(GraphNode::new(
        "ep:action-scheduler:POST:/scheduled-action/execute/:id",
        "POST:/scheduled-action/execute/:id",
        NodeData::Endpoint(EndpointProps {
            protocol: EndpointProtocol::Rest,
            http_method: EndpointVerb::Post,
            route: "/scheduled-action/execute/:id".into(),
            project_name: Some("action-scheduler".into()),
            ..Default::default()
        }),
    ));
    g.set_owner(ep_sched, Some(f_sched), Some(p_sched), 1);

    let (ep_bff, _) = g.add_node_or_get(GraphNode::new(
        "ep:bff:GET:/ad-formats",
        "GET:/ad-formats",
        NodeData::Endpoint(EndpointProps {
            protocol: EndpointProtocol::Rest,
            http_method: EndpointVerb::Get,
            route: "/ad-formats".into(),
            project_name: Some("bff".into()),
            ..Default::default()
        }),
    ));
    g.set_owner(ep_bff, Some(f_bff), Some(p_bff), 1);

    let (ep_dom2, _) = g.add_node_or_get(GraphNode::new(
        "ep:domain-v2:PATCH:/api/v1/network-domains/:network_name/:domain",
        "PATCH:/api/v1/network-domains/:network_name/:domain",
        NodeData::Endpoint(EndpointProps {
            protocol: EndpointProtocol::Rest,
            http_method: EndpointVerb::Patch,
            route: "/api/v1/network-domains/:network_name/:domain".into(),
            project_name: Some("domain-v2".into()),
            ..Default::default()
        }),
    ));
    g.set_owner(ep_dom2, Some(f_dom2), Some(p_dom2), 1);

    let (ep_notif, _) = g.add_node_or_get(GraphNode::new(
        "ep:notifier:POST:/api/v1/alerts",
        "POST:/api/v1/alerts",
        NodeData::Endpoint(EndpointProps {
            protocol: EndpointProtocol::Rest,
            http_method: EndpointVerb::Post,
            route: "/api/v1/alerts".into(),
            project_name: Some("notifier".into()),
            ..Default::default()
        }),
    ));
    g.set_owner(ep_notif, Some(f_notif), Some(p_notif), 1);

    let fn_fe = add_fn(&mut g, "fn:fe:run", "run", "typescript", Visibility::Public, Some(f_fe_client), Some(p_fe), 1);
    let fn_bundle = add_fn(&mut g, "fn:bundle:sync", "sync", "typescript", Visibility::Public, Some(f_bundle_svc), Some(p_bundle), 1);

    let (ext_sched, _) = g.add_node_or_get(GraphNode::new(
        "ext:fe:sched",
        "${environment.action_scheduler_service}/scheduled-action/execute/${id}",
        NodeData::ExternalService(ExternalServiceProps {
            target: "${environment.action_scheduler_service}/scheduled-action/execute/${id}".into(),
            target_kind: TargetRefKind::TemplateExpr,
            http_method: Some(EndpointVerb::Post),
            ..Default::default()
        }),
    ));
    g.set_owner(ext_sched, Some(f_fe_client), Some(p_fe), 1);
    g.add_edge(fn_fe, ext_sched, RelationshipKind::ServiceCall, EdgeData::None);

    let (ext_bff, _) = g.add_node_or_get(GraphNode::new(
        "ext:fe:bff",
        "${environment.bff_service}/ad-formats",
        NodeData::ExternalService(ExternalServiceProps {
            target: "${environment.bff_service}/ad-formats".into(),
            target_kind: TargetRefKind::TemplateExpr,
            http_method: Some(EndpointVerb::Get),
            ..Default::default()
        }),
    ));
    g.set_owner(ext_bff, Some(f_fe_client), Some(p_fe), 1);
    g.add_edge(fn_fe, ext_bff, RelationshipKind::ServiceCall, EdgeData::None);

    let (ext_dom2, _) = g.add_node_or_get(GraphNode::new(
        "ext:bundle:dom2",
        "${DOMAIN_V2_HOST}/api/v1/network-domains/${network}/${domain}",
        NodeData::ExternalService(ExternalServiceProps {
            target: "${DOMAIN_V2_HOST}/api/v1/network-domains/${network}/${domain}".into(),
            target_kind: TargetRefKind::TemplateExpr,
            http_method: Some(EndpointVerb::Patch),
            ..Default::default()
        }),
    ));
    g.set_owner(ext_dom2, Some(f_bundle_svc), Some(p_bundle), 1);
    g.add_edge(fn_bundle, ext_dom2, RelationshipKind::ServiceCall, EdgeData::None);

    // Unresolved env template in backend service: must still bind via template prefix hint before pruning.
    let (ext_notif, _) = g.add_node_or_get(GraphNode::new(
        "ext:bundle:notif",
        "${process.env.NOTIFIER_URL}/api/v1/alerts",
        NodeData::ExternalService(ExternalServiceProps {
            target: "${process.env.NOTIFIER_URL}/api/v1/alerts".into(),
            target_kind: TargetRefKind::TemplateExpr,
            http_method: Some(EndpointVerb::Post),
            ..Default::default()
        }),
    ));
    g.set_owner(ext_notif, Some(f_bundle_svc), Some(p_bundle), 1);
    g.add_edge(fn_bundle, ext_notif, RelationshipKind::ServiceCall, EdgeData::None);

    run_pass(&ConstantsPass, &mut g, &mut scratch);
    run_pass(&LateBindingPass, &mut g, &mut scratch);

    assert!(g.has_edge(fn_fe, RelationshipKind::CallsEndpoint, ep_sched), "SPA template with dynamic param must bind action-scheduler endpoint");
    assert!(g.has_edge(fn_fe, RelationshipKind::CallsEndpoint, ep_bff), "multi-env sibling files must bind bff endpoint");
    assert!(g.has_edge(fn_bundle, RelationshipKind::CallsEndpoint, ep_dom2), "factory-derived DOMAIN_V2_HOST must bind domain-v2 endpoint");
    assert!(g.has_edge(fn_bundle, RelationshipKind::CallsEndpoint, ep_notif), "backend env template must bind notifier endpoint");
    assert!(!g.is_alive(ext_sched), "bound internal template ExternalService must be tombstoned");
    assert!(!g.is_alive(ext_dom2), "bound factory-slug ExternalService must be tombstoned");
    assert!(!g.is_alive(ext_notif), "bound env-template ExternalService must be tombstoned");
}

#[test]
fn derived_edges_keeps_pubsub_topics_separate_from_direct_service_calls() {
    let mut g = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();

    let p_pub = add_project(&mut g, "proj:pub", "kv", "js", "src/services/kv");
    let f_pub = add_file(&mut g, "src/services/kv/pub.ts", "typescript", Some(p_pub), 1);
    let (role_pub, _) = g.add_node_or_get(GraphNode::new(
        "ws:s:kv",
        "kv",
        NodeData::ProjectRole {
            role_kind: NodeKind::Service,
            props: ProjectProps::default(),
        },
    ));
    g.add_edge(role_pub, p_pub, RelationshipKind::BelongsTo, EdgeData::None);

    let p_sub = add_project(&mut g, "proj:sub", "tracker", "js", "src/services/tracker");
    let f_sub = add_file(&mut g, "src/services/tracker/sub.ts", "typescript", Some(p_sub), 1);
    let (role_sub, _) = g.add_node_or_get(GraphNode::new(
        "ws:s:tracker",
        "tracker",
        NodeData::ProjectRole {
            role_kind: NodeKind::Service,
            props: ProjectProps::default(),
        },
    ));
    g.add_edge(role_sub, p_sub, RelationshipKind::BelongsTo, EdgeData::None);

    let fn_pub = add_fn(&mut g, "fn:pub:send", "send", "typescript", Visibility::Public, Some(f_pub), Some(p_pub), 1);
    let fn_sub = add_fn(&mut g, "fn:sub:onMsg", "onMsg", "typescript", Visibility::Public, Some(f_sub), Some(p_sub), 1);
    let (topic, _) = g.add_node_or_get(GraphNode::new(
        ids::topic_id("process-KV"),
        "process-KV",
        NodeData::Topic(TopicProps::default()),
    ));
    g.add_edge(fn_pub, topic, RelationshipKind::PublishesTo, EdgeData::None);
    g.add_edge(fn_sub, topic, RelationshipKind::SubscribesTo, EdgeData::None);

    run_pass(&DerivedEdgesPass, &mut g, &mut scratch);

    assert!(g.has_edge(role_pub, RelationshipKind::PublishesTo, topic));
    assert!(g.has_edge(role_sub, RelationshipKind::SubscribesTo, topic));
    assert!(
        !g.has_edge(role_pub, RelationshipKind::ServiceCall, role_sub)
            && !g.has_edge(p_pub, RelationshipKind::ServiceCall, p_sub),
        "async pub/sub through a Topic must NOT be flattened into a direct ServiceCall edge"
    );
}

