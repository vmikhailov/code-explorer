use std::collections::BTreeMap;
use std::fs;

use ce_ontology::{NodeKind, RelationshipKind};
use ce_storage::GraphStore;

use crate::{
    DropRule, ExtractOptions, LayerBoundaryRule, ModuleSplitRule, NewModuleSpec, ParityIssueKind,
    ParityItemStatus, RearchitectSpec, SplitRoute, UnitStatus, blueprint_status,
    dump_blueprint_structure, extract_blueprint, load_blueprint_file, next_work_unit,
    normalize_cross_lang_ident, rearchitect_blueprint, verify_blueprint,
};

fn seed_csharp_source_graph() -> GraphStore {
    let store = GraphStore::open_in_memory().expect("in-memory store");

    let ws = NodeKind::Workspace.id();
    let proj = NodeKind::Project.id();
    let svc = NodeKind::Service.id();
    let lib = NodeKind::Library.id();
    let file = NodeKind::File.id();
    let ty = NodeKind::Type.id();
    let func = NodeKind::Function.id();
    let param = NodeKind::Parameter.id();
    let ep = NodeKind::Endpoint.id();
    let entry = NodeKind::EntryPoint.id();
    let tbl = NodeKind::Table.id();
    let topic = NodeKind::Topic.id();

    let dep = RelationshipKind::DependsOn.id();
    let exposes = RelationshipKind::ExposesEndpoint.id();
    let calls = RelationshipKind::Calls.id();
    let writes = RelationshipKind::WritesTo.id();
    let publishes = RelationshipKind::PublishesTo.id();
    let has_param = RelationshipKind::HasParameter.id();
    let uses_ty = RelationshipKind::UsesType.id();

    let sql = format!(
        "
        INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
            (1, 'ws:1', {ws}, 'LegacyOrderService', '/repo', NULL, jsonb('{{}}')),
            (10, 'proj:uast', {lib}, 'Core.Uast', 'src/Core.Uast/Core.Uast.csproj', NULL, jsonb('{{\"language\":\"csharp\"}}')),
            (11, 'proj:parsers', {lib}, 'Core.Parsers', 'src/Core.Parsers/Core.Parsers.csproj', NULL, jsonb('{{\"language\":\"csharp\"}}')),
            (12, 'proj:api', {svc}, 'Order.Api', 'src/Order.Api/Order.Api.csproj', NULL, jsonb('{{\"language\":\"csharp\"}}')),
            (13, 'proj:api_dup', {proj}, 'Order.Api', 'src/Order.Api/Order.Api.csproj', NULL, jsonb('{{\"language\":\"csharp\"}}')),

            (20, 'file:uast', {file}, 'UastDocument.cs', 'src/Core.Uast/UastDocument.cs', 'src/Core.Uast/UastDocument.cs', jsonb('{{\"language\":\"csharp\"}}')),
            (21, 'file:cs_parser', {file}, 'CSharpWalker.cs', 'src/Core.Parsers/Oop/CSharpWalker.cs', 'src/Core.Parsers/Oop/CSharpWalker.cs', jsonb('{{\"language\":\"csharp\"}}')),
            (22, 'file:c_parser', {file}, 'CWalker.cs', 'src/Core.Parsers/Procedural/CWalker.cs', 'src/Core.Parsers/Procedural/CWalker.cs', jsonb('{{\"language\":\"csharp\"}}')),
            (23, 'file:ctrl', {file}, 'OrdersController.cs', 'src/Order.Api/OrdersController.cs', 'src/Order.Api/OrdersController.cs', jsonb('{{\"language\":\"csharp\"}}')),

            -- Core.Uast spine type (fan-in >= 3 across modules)
            (30, 'ty:uast_doc', {ty}, 'UastDocument', NULL, 'src/Core.Uast/UastDocument.cs', jsonb('{{\"visibility\":\"public\"}}')),

            -- Core.Parsers symbols (Oop vs Procedural + deprecated legacy helper)
            (40, 'fn:parse_cs', {func}, 'ParseCSharpAsync', NULL, 'src/Core.Parsers/Oop/CSharpWalker.cs', jsonb('{{\"visibility\":\"public\",\"cyclomatic_complexity\":4}}')),
            (41, 'fn:parse_c', {func}, 'ParseCSource', NULL, 'src/Core.Parsers/Procedural/CWalker.cs', jsonb('{{\"visibility\":\"public\",\"cyclomatic_complexity\":3}}')),
            (42, 'fn:legacy_xml', {func}, 'ParseLegacyXmlConfig', NULL, 'src/Core.Parsers/LegacyXml.cs', jsonb('{{\"visibility\":\"public\",\"cyclomatic_complexity\":2}}')),

            -- Order.Api complex public handler with 3 parameters, endpoint, table, and topic
            (50, 'fn:create_order', {func}, 'CreateOrderAsync', NULL, 'src/Order.Api/OrdersController.cs', jsonb('{{\"visibility\":\"public\",\"cyclomatic_complexity\":9}}')),
            (51, 'p:1', {param}, 'customerId', NULL, 'src/Order.Api/OrdersController.cs', jsonb('{{}}')),
            (52, 'p:2', {param}, 'skuList', NULL, 'src/Order.Api/OrdersController.cs', jsonb('{{}}')),
            (53, 'p:3', {param}, 'idempotencyKey', NULL, 'src/Order.Api/OrdersController.cs', jsonb('{{}}')),
            (54, 'fn:validate_order', {func}, 'ValidateOrderRules', NULL, 'src/Order.Api/OrdersController.cs', jsonb('{{\"visibility\":\"private\",\"cyclomatic_complexity\":4}}')),

            (60, 'ep:post_orders', {ep}, 'POST /api/orders', NULL, 'src/Order.Api/OrdersController.cs', jsonb('{{\"http_method\":\"POST\",\"route\":\"/api/orders\"}}')),
            (61, 'entry:main', {entry}, 'Program.Main', NULL, 'src/Order.Api/OrdersController.cs', jsonb('{{\"kind\":\"main\"}}')),
            (70, 'tbl:orders', {tbl}, 'orders', NULL, NULL, jsonb('{{}}')),
            (71, 'top:order_created', {topic}, 'order.created', NULL, NULL, jsonb('{{}}'));

        INSERT INTO edges (from_id, to_id, kind, properties) VALUES
            -- Module dependencies: Order.Api -> Core.Parsers -> Core.Uast, plus Order.Api -> Core.Uast
            (11, 10, {dep}, NULL),
            (12, 11, {dep}, NULL),
            (12, 10, {dep}, NULL),

            -- High fan-in into UastDocument (3 distinct callers across modules)
            (40, 30, {uses_ty}, NULL),
            (41, 30, {uses_ty}, NULL),
            (50, 30, {uses_ty}, NULL),

            -- CreateOrderAsync parameters
            (50, 51, {has_param}, NULL),
            (50, 52, {has_param}, NULL),
            (50, 53, {has_param}, NULL),

            -- CreateOrderAsync calls (call_out_count >= 2) + endpoint + downstream table & topic
            (50, 60, {exposes}, NULL),
            (50, 40, {calls}, NULL),
            (50, 54, {calls}, NULL),
            (54, 70, {writes}, NULL),
            (50, 71, {publishes}, NULL);
        "
    );

    store.seed_test_sql(&sql).expect("seed source graph");
    store
}

#[test]
fn cross_language_identifier_normalization_matches_csharp_and_rust() {
    assert_eq!(
        normalize_cross_lang_ident("OrdersController::CreateOrderAsync"),
        "createorderasync"
    );
    assert_eq!(
        normalize_cross_lang_ident("create_order_async"),
        "createorderasync"
    );
    assert_eq!(normalize_cross_lang_ident("Core.Uast"), "uast");
}

#[test]
fn stage1_extract_captures_spine_contracts_lineage_and_topological_units() {
    let store = seed_csharp_source_graph();
    let bp = extract_blueprint(
        &store,
        &ExtractOptions {
            target_language: Some("rust".to_owned()),
            max_symbols_per_unit: 10,
            spine_min_fan_in: 3,
        },
    )
    .expect("extract blueprint");

    assert_eq!(bp.source.workspace_name, "LegacyOrderService");
    assert_eq!(bp.target.language, "rust");
    assert_eq!(bp.modules.len(), 3);

    // Core.Uast must be detected in the Conceptual Spine (both as Module hub with 2 upstream modules and UastDocument Type with fan-in 3)
    assert!(
        bp.spine.iter().any(|s| s.name == "Core.Uast" && s.kind == "Module"),
        "Core.Uast module hub missing from spine: {:?}",
        bp.spine
    );
    assert!(
        bp.spine.iter().any(|s| s.name == "UastDocument" && s.kind == "Type"),
        "UastDocument type hub missing from spine: {:?}",
        bp.spine
    );

    // Endpoint contract must capture 2-hop downstream `orders` table (via ValidateOrderRules) and `order.created` topic
    assert_eq!(bp.contracts.endpoints.len(), 1);
    let ep = &bp.contracts.endpoints[0];
    assert_eq!(ep.method, "POST");
    assert_eq!(ep.route, "/api/orders");
    assert_eq!(ep.tables, vec!["orders"]);
    assert_eq!(ep.topics, vec!["order.created"]);

    // Private symbol `ValidateOrderRules` excluded from public contracts; `CreateOrderAsync` keeps 3 parameters & CC=9
    assert!(
        !bp.contracts
            .public_symbols
            .iter()
            .any(|s| s.name == "ValidateOrderRules")
    );
    let create_fn = bp
        .contracts
        .public_symbols
        .iter()
        .find(|s| s.name == "CreateOrderAsync")
        .expect("CreateOrderAsync contract");
    assert_eq!(create_fn.parameter_count, 3);
    assert_eq!(create_fn.complexity, 9);
    assert_eq!(create_fn.call_out_count, 2);

    // Bottom-up topological units: Core.Uast leaf first, Core.Parsers second, Order.Api last
    assert_eq!(bp.units.len(), 3);
    assert_eq!(bp.units[0].module, "Core.Uast");
    assert!(bp.units[0].depends_on.is_empty());
    assert_eq!(bp.units[1].module, "Core.Parsers");
    assert_eq!(bp.units[2].module, "Order.Api");

    let first_brief = next_work_unit(&bp).expect("first work unit");
    assert_eq!(first_brief.unit.module, "Core.Uast");
}

#[test]
fn stage2_rearchitect_enforces_drop_reason_dag_acyclicity_and_100_percent_accounting() {
    let store = seed_csharp_source_graph();
    let mut bp = extract_blueprint(&store, &ExtractOptions::default()).expect("extract");
    let orig_sym_total = bp.contracts.public_symbols.len();

    // 1. Reject drop_symbols without human rationale
    let bad_drop = RearchitectSpec {
        drop_symbols: vec![DropRule {
            pattern: "ParseLegacyXmlConfig".to_owned(),
            reason: "   ".to_owned(),
        }],
        ..RearchitectSpec::default()
    };
    assert!(rearchitect_blueprint(&mut bp.clone(), &bad_drop).is_err());

    // 2. Reject circular module dependencies
    let mut cycle_deps = BTreeMap::new();
    cycle_deps.insert("Core.Uast".to_owned(), vec!["Order.Api".to_owned()]);
    let bad_cycle = RearchitectSpec {
        allowed_deps: cycle_deps,
        ..RearchitectSpec::default()
    };
    assert!(rearchitect_blueprint(&mut bp.clone(), &bad_cycle).is_err());

    // 3. Valid rearchitecture to Rust workspace:
    //    - Rename Core.Uast -> ce-uast, Order.Api -> order-api
    //    - Split Core.Parsers -> ce-parsers-oop & ce-parsers-procedural
    //    - Add ce-storage leaf crate
    //    - Drop ParseLegacyXmlConfig with explicit rationale
    //    - Add anti-leak LayerBoundaryRule banning `ef_table` inside `ce-parsers-oop` and `ce-parsers-oop -> ce-storage`
    let mut renames = BTreeMap::new();
    renames.insert("Core.Uast".to_owned(), "ce-uast".to_owned());
    renames.insert("Order.Api".to_owned(), "order-api".to_owned());

    let mut allowed = BTreeMap::new();
    allowed.insert("ce-uast".to_owned(), vec![]);
    allowed.insert("ce-storage".to_owned(), vec![]);
    allowed.insert("ce-parsers-oop".to_owned(), vec!["ce-uast".to_owned()]);
    allowed.insert(
        "ce-parsers-procedural".to_owned(),
        vec!["ce-uast".to_owned()],
    );
    allowed.insert(
        "order-api".to_owned(),
        vec![
            "ce-uast".to_owned(),
            "ce-storage".to_owned(),
            "ce-parsers-oop".to_owned(),
            "ce-parsers-procedural".to_owned(),
        ],
    );

    let spec = RearchitectSpec {
        target_language: Some("rust".to_owned()),
        notes: Some("Port C# service to modular Rust crates with mandatory UAST spine".to_owned()),
        rename_modules: renames,
        merge_modules: vec![],
        split_modules: vec![ModuleSplitRule {
            source: "Core.Parsers".to_owned(),
            routes: vec![
                SplitRoute {
                    path_contains: Some("/Oop/".to_owned()),
                    symbol_contains: None,
                    target_module: "ce-parsers-oop".to_owned(),
                    role: Some("Library".to_owned()),
                },
                SplitRoute {
                    path_contains: Some("/Procedural/".to_owned()),
                    symbol_contains: None,
                    target_module: "ce-parsers-procedural".to_owned(),
                    role: Some("Library".to_owned()),
                },
            ],
            fallback_module: "ce-parsers-oop".to_owned(),
        }],
        add_modules: vec![NewModuleSpec {
            name: "ce-storage".to_owned(),
            role: "Library".to_owned(),
            rel_dir: "crates/ce-storage".to_owned(),
            allowed_deps: vec![],
            required_in_spine: false,
        }],
        allowed_deps: allowed,
        layer_rules: vec![LayerBoundaryRule {
            id: "no-storage-or-orm-leak-in-oop-parsers".to_owned(),
            from_module: "ce-parsers-oop".to_owned(),
            forbidden_to_modules: vec!["ce-storage".to_owned()],
            forbidden_symbol_patterns: vec!["detect_ef_table".to_owned()],
            rationale: "Language walkers must emit UAST, never ORM/storage heuristics directly"
                .to_owned(),
        }],
        drop_symbols: vec![DropRule {
            pattern: "ParseLegacyXmlConfig".to_owned(),
            reason: "Deprecated v1 XML format replaced by YAML blueprint".to_owned(),
        }],
    };

    rearchitect_blueprint(&mut bp, &spec).expect("valid rearchitecture");

    // 100% symbol accounting preserved: active + dropped == original_total
    assert_eq!(bp.contracts.public_symbols.len(), orig_sym_total);
    let status = blueprint_status(&bp);
    assert_eq!(status.symbols_dropped, 1);
    assert_eq!(status.symbols_active + status.symbols_dropped, orig_sym_total);
    assert_eq!(bp.modules.len(), 5);
}

#[test]
fn stage3_and_stage4_dump_and_verify_catch_all_four_rewrite_failures_then_pass() {
    let store = seed_csharp_source_graph();
    let mut bp = extract_blueprint(&store, &ExtractOptions::default()).expect("extract");

    let mut renames = BTreeMap::new();
    renames.insert("Core.Uast".to_owned(), "ce-uast".to_owned());
    renames.insert("Core.Parsers".to_owned(), "ce-parsers-oop".to_owned());
    renames.insert("Order.Api".to_owned(), "order-api".to_owned());

    let mut allowed = BTreeMap::new();
    allowed.insert("ce-uast".to_owned(), vec![]);
    allowed.insert("ce-parsers-oop".to_owned(), vec!["ce-uast".to_owned()]);
    allowed.insert(
        "order-api".to_owned(),
        vec!["ce-uast".to_owned(), "ce-parsers-oop".to_owned()],
    );

    rearchitect_blueprint(
        &mut bp,
        &RearchitectSpec {
            target_language: Some("rust".to_owned()),
            rename_modules: renames,
            allowed_deps: allowed,
            layer_rules: vec![LayerBoundaryRule {
                id: "parsers-no-orm-leak".to_owned(),
                from_module: "ce-parsers-oop".to_owned(),
                forbidden_to_modules: vec!["order-api".to_owned()],
                forbidden_symbol_patterns: vec!["detect_ef_table".to_owned()],
                rationale: "Parsers must not embed ORM table detectors".to_owned(),
            }],
            drop_symbols: vec![DropRule {
                pattern: "ParseLegacyXmlConfig".to_owned(),
                reason: "Removed in v2".to_owned(),
            }],
            ..RearchitectSpec::default()
        },
    )
    .expect("rearchitect");

    // Stage 3: Dump workspace skeleton, Cargo.toml manifests, SIG gates, and BLUEPRINT_MAP.md
    let tmp_dir = std::env::temp_dir().join(format!(
        "ce_blueprint_test_{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp_dir);
    let dump = dump_blueprint_structure(&mut bp, &tmp_dir, true).expect("dump structure");

    assert!(tmp_dir.join(".codeexplorer/blueprint.yaml").exists());
    assert!(tmp_dir.join("BLUEPRINT_MAP.md").exists());
    assert_eq!(dump.generated_gates.len(), 2);
    let oop_cargo = fs::read_to_string(tmp_dir.join("crates/ce-parsers-oop/Cargo.toml"))
        .expect("oop Cargo.toml");
    assert!(oop_cargo.contains("ce-uast = { path = \"../ce-uast\" }"));
    assert!(!oop_cargo.contains("order-api"));

    let reloaded =
        load_blueprint_file(&tmp_dir.join(".codeexplorer/blueprint.yaml")).expect("reload yaml");
    assert_eq!(reloaded.modules.len(), 3);

    // =========================================================================
    // Stage 4A: Verify catches ALL 4 LLM rewrite failure modes on a flawed Rust port:
    //   1. UAST exists only as an isolated dead stub (0 inbound calls/deps -> ConceptBypassed)
    //   2. CreateOrderAsync misses 2 of 3 parameters, is a CC=1/0-call stub (ParameterMismatch + SuspectedStub),
    //      and POST /api/orders lost downstream `order.created` topic lineage (ContractLineageLost)
    //   3. Leftover UNIMPLEMENTED_BLUEPRINT_STUB marker in scaffolded files (UnimplementedStubMarker)
    //   4. Abstraction leak `detect_ef_table_access` inside `crates/ce-parsers-oop` caught by SIG gate (AbstractionLeak)
    // =========================================================================
    let flawed_target = GraphStore::open_in_memory().expect("flawed store");
    let proj = NodeKind::Project.id();
    let ty = NodeKind::Type.id();
    let func = NodeKind::Function.id();
    let param = NodeKind::Parameter.id();
    let ep = NodeKind::Endpoint.id();
    let entry = NodeKind::EntryPoint.id();
    let tbl = NodeKind::Table.id();
    let topic = NodeKind::Topic.id();

    let dep = RelationshipKind::DependsOn.id();
    let exposes = RelationshipKind::ExposesEndpoint.id();
    let calls = RelationshipKind::Calls.id();
    let writes = RelationshipKind::WritesTo.id();
    let publishes = RelationshipKind::PublishesTo.id();
    let has_param = RelationshipKind::HasParameter.id();
    let uses_ty = RelationshipKind::UsesType.id();

    flawed_target
        .seed_test_sql(&format!(
            "
            INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
                (10, 'p:uast', {proj}, 'ce-uast', 'crates/ce-uast', NULL, jsonb('{{}}')),
                (11, 'p:oop', {proj}, 'ce-parsers-oop', 'crates/ce-parsers-oop', NULL, jsonb('{{}}')),
                (12, 'p:api', {proj}, 'order-api', 'crates/order-api', NULL, jsonb('{{}}')),

                -- Dead UAST stub: exists, but nobody depends on or calls it!
                (30, 'ty:uast', {ty}, 'UastDocument', NULL, 'crates/ce-uast/src/lib.rs', jsonb('{{\"visibility\":\"public\"}}')),

                -- Parsers: includes leaked ORM detector function `detect_ef_table_access`!
                (40, 'fn:pcs', {func}, 'parse_csharp', NULL, 'crates/ce-parsers-oop/src/lib.rs', jsonb('{{\"visibility\":\"public\",\"cyclomatic_complexity\":4}}')),
                (41, 'fn:pc', {func}, 'parse_c_source', NULL, 'crates/ce-parsers-oop/src/lib.rs', jsonb('{{\"visibility\":\"public\",\"cyclomatic_complexity\":3}}')),
                (49, 'fn:leak', {func}, 'detect_ef_table_access', NULL, 'crates/ce-parsers-oop/src/csharp.rs', jsonb('{{\"visibility\":\"private\",\"cyclomatic_complexity\":2}}')),

                -- Flawed create_order: only 1 param instead of 3, CC=1, 0 calls (stub!), and missing topic publish
                (50, 'fn:co', {func}, 'create_order', NULL, 'crates/order-api/src/main.rs', jsonb('{{\"visibility\":\"public\",\"cyclomatic_complexity\":1}}')),
                (51, 'p:1', {param}, 'customer_id', NULL, 'crates/order-api/src/main.rs', jsonb('{{}}')),
                (60, 'ep:1', {ep}, 'POST /api/orders', NULL, 'crates/order-api/src/main.rs', jsonb('{{\"http_method\":\"POST\",\"route\":\"/api/orders\"}}')),
                (61, 'en:1', {entry}, 'main', NULL, 'crates/order-api/src/main.rs', jsonb('{{\"kind\":\"main\"}}')),
                (70, 'tb:1', {tbl}, 'orders', NULL, NULL, jsonb('{{}}')),
                (71, 'tp:1', {topic}, 'order.created', NULL, NULL, jsonb('{{}}'));

            INSERT INTO edges (from_id, to_id, kind, properties) VALUES
                (12, 11, {dep}, NULL),
                (50, 51, {has_param}, NULL),
                (50, 60, {exposes}, NULL),
                (50, 70, {writes}, NULL);
            "
        ))
        .expect("seed flawed target");

    let flawed_report =
        verify_blueprint(&mut bp, &flawed_target, Some(&tmp_dir), None).expect("verify flawed");
    assert!(!flawed_report.passed);

    let kinds: Vec<ParityIssueKind> = flawed_report.issues.iter().map(|i| i.kind).collect();
    assert!(
        kinds.contains(&ParityIssueKind::ConceptBypassed),
        "Expected ConceptBypassed in {:?}",
        flawed_report.issues
    );
    assert!(
        kinds.contains(&ParityIssueKind::ParameterMismatch),
        "Expected ParameterMismatch in {:?}",
        flawed_report.issues
    );
    assert!(
        kinds.contains(&ParityIssueKind::SuspectedStub),
        "Expected SuspectedStub in {:?}",
        flawed_report.issues
    );
    assert!(
        kinds.contains(&ParityIssueKind::ContractLineageLost),
        "Expected ContractLineageLost in {:?}",
        flawed_report.issues
    );
    assert!(
        kinds.contains(&ParityIssueKind::UnimplementedStubMarker),
        "Expected UnimplementedStubMarker in {:?}",
        flawed_report.issues
    );
    assert!(
        kinds.contains(&ParityIssueKind::AbstractionLeak),
        "Expected AbstractionLeak in {:?}",
        flawed_report.issues
    );

    // =========================================================================
    // Stage 4B: Replace scaffold stubs with real files & compliant target graph -> 100% PASS!
    // =========================================================================
    fs::write(
        tmp_dir.join("crates/ce-uast/src/lib.rs"),
        "pub struct UastDocument;\n",
    )
    .expect("write uast");
    fs::write(
        tmp_dir.join("crates/ce-parsers-oop/src/lib.rs"),
        "pub fn parse_csharp() {}\npub fn parse_c_source() {}\n",
    )
    .expect("write parsers");
    fs::write(
        tmp_dir.join("crates/order-api/src/main.rs"),
        "fn main() {}\n",
    )
    .expect("write api");

    let clean_target = GraphStore::open_in_memory().expect("clean store");
    clean_target
        .seed_test_sql(&format!(
            "
            INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
                (10, 'p:uast', {proj}, 'ce-uast', 'crates/ce-uast', NULL, jsonb('{{}}')),
                (11, 'p:oop', {proj}, 'ce-parsers-oop', 'crates/ce-parsers-oop', NULL, jsonb('{{}}')),
                (12, 'p:api', {proj}, 'order-api', 'crates/order-api', NULL, jsonb('{{}}')),

                (30, 'ty:uast', {ty}, 'UastDocument', NULL, 'crates/ce-uast/src/lib.rs', jsonb('{{\"visibility\":\"public\"}}')),
                (40, 'fn:pcs', {func}, 'parse_csharp', NULL, 'crates/ce-parsers-oop/src/lib.rs', jsonb('{{\"visibility\":\"public\",\"cyclomatic_complexity\":5}}')),
                (41, 'fn:pc', {func}, 'parse_c_source', NULL, 'crates/ce-parsers-oop/src/lib.rs', jsonb('{{\"visibility\":\"public\",\"cyclomatic_complexity\":4}}')),

                (50, 'fn:co', {func}, 'create_order', NULL, 'crates/order-api/src/main.rs', jsonb('{{\"visibility\":\"public\",\"cyclomatic_complexity\":8}}')),
                (51, 'p:1', {param}, 'customer_id', NULL, 'crates/order-api/src/main.rs', jsonb('{{}}')),
                (52, 'p:2', {param}, 'sku_list', NULL, 'crates/order-api/src/main.rs', jsonb('{{}}')),
                (53, 'p:3', {param}, 'idempotency_key', NULL, 'crates/order-api/src/main.rs', jsonb('{{}}')),
                (54, 'fn:val', {func}, 'validate_order_rules', NULL, 'crates/order-api/src/main.rs', jsonb('{{\"visibility\":\"private\",\"cyclomatic_complexity\":4}}')),

                (60, 'ep:1', {ep}, 'POST /api/orders', NULL, 'crates/order-api/src/main.rs', jsonb('{{\"http_method\":\"POST\",\"route\":\"/api/orders\"}}')),
                (61, 'en:1', {entry}, 'Program::main', NULL, 'crates/order-api/src/main.rs', jsonb('{{\"kind\":\"main\"}}')),
                (70, 'tb:1', {tbl}, 'orders', NULL, NULL, jsonb('{{}}')),
                (71, 'tp:1', {topic}, 'order.created', NULL, NULL, jsonb('{{}}'));

            INSERT INTO edges (from_id, to_id, kind, properties) VALUES
                (11, 10, {dep}, NULL),
                (12, 11, {dep}, NULL),
                (12, 10, {dep}, NULL),
                (40, 30, {uses_ty}, NULL),
                (41, 30, {uses_ty}, NULL),
                (50, 30, {uses_ty}, NULL),
                (50, 51, {has_param}, NULL),
                (50, 52, {has_param}, NULL),
                (50, 53, {has_param}, NULL),
                (50, 60, {exposes}, NULL),
                (50, 40, {calls}, NULL),
                (50, 54, {calls}, NULL),
                (54, 70, {writes}, NULL),
                (50, 71, {publishes}, NULL);
            "
        ))
        .expect("seed clean target");

    let clean_report =
        verify_blueprint(&mut bp, &clean_target, Some(&tmp_dir), None).expect("verify clean");
    assert!(
        clean_report.passed,
        "Expected clean verification pass, got issues: {:?}",
        clean_report.issues
    );
    assert_eq!(clean_report.verified_units, clean_report.total_units);
    assert!(bp.units.iter().all(|u| u.status == UnitStatus::Verified));
    assert!(
        bp.spine
            .iter()
            .all(|s| s.status == ParityItemStatus::Verified)
    );

    let final_status = blueprint_status(&bp);
    assert!((final_status.progress_percent - 100.0).abs() < f64::EPSILON);
    assert!(next_work_unit(&bp).is_none());

    let _ = fs::remove_dir_all(&tmp_dir);
}
