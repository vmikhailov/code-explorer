use super::helpers::*;
use super::models::*;

#[test]
fn layer_classification_reads_persisted_project_properties() {
    assert_eq!(classify_project_layer(true, "", "", "", ""), "Tests");
    assert_eq!(
        classify_project_layer(false, "Core / Domain", "", "", ""),
        "Core / Domain"
    );
    assert_eq!(
        classify_project_layer(false, "", "Service", "", ""),
        "Services / Backend"
    );
    assert_eq!(
        classify_project_layer(false, "", "", "Database", ""),
        "Infrastructure / Data"
    );
    assert_eq!(
        classify_project_layer(false, "", "", "App", ""),
        "UI / Presentation"
    );
    assert_eq!(
        classify_project_layer(false, "", "", "", ""),
        "Other"
    );
}

#[test]
fn build_dependency_detection() {
    assert!(is_build_dependency("jest", "Package", ""));
    assert!(is_build_dependency("@types/node", "Package", ""));
    assert!(is_build_dependency("xunit", "Package", "test"));
    assert!(!is_build_dependency("serde", "Package", "runtime"));
    assert!(!is_build_dependency("build", "Project", ""));
}

#[test]
fn helpers_format_and_match() {
    assert_eq!(format_location("src\\Foo.cs", 42), "src/Foo.cs:42");
    assert_eq!(format_location("src/Foo.cs", 0), "src/Foo.cs");
    assert!(path_matches_changed("cli/src/Core/Foo.cs", "Core/Foo.cs"));
    assert!(!path_matches_changed("cli/src/Core/BarFoo.cs", "Foo.cs"));
    assert_eq!(
        extract_class_name_from_symbol("ws:1:CodeExplorer.Core.OrderService.Submit"),
        Some("OrderService".to_string())
    );
    assert_eq!(classify_risk_level(0, 0), "NONE");
    assert_eq!(classify_risk_level(3, 1), "LOW");
    assert_eq!(classify_risk_level(10, 1), "MEDIUM");
    assert_eq!(classify_risk_level(30, 5), "HIGH");
}

#[test]
fn report_serializes_to_yaml_and_json() {
    let report = FindSymbolReport {
        query: "GraphStore".to_string(),
        total_matches: 1,
        matches: vec![SymbolResult {
            kind: "Type".to_string(),
            name: "GraphStore".to_string(),
            full_name: "ce_storage::GraphStore".to_string(),
            file_path: "crates/ce-storage/src/lib.rs".to_string(),
            start_line: 10,
            end_line: 50,
            project: "ce-storage".to_string(),
            score: 1.0,
        }],
    };
    let yaml = to_yaml(&report).expect("yaml");
    assert!(yaml.contains("GraphStore"));
    let json = to_json(&report).expect("json");
    assert!(json.contains("\"GraphStore\""));
}

#[test]
fn identifier_vector_encoder_ranks_exact_subtokens_and_acronyms() {
    use super::service::{
        encode_identifier_vector, tokenize_identifier, vector_cosine_similarity,
    };

    assert_eq!(
        tokenize_identifier("CreateOrderCommandHandler"),
        vec!["create", "order", "command", "handler"]
    );
    assert_eq!(
        tokenize_identifier("HTTPServer_v2"),
        vec!["http", "server", "v2"]
    );

    let target = encode_identifier_vector("CreateOrderCommandHandler");
    let exact = encode_identifier_vector("CreateOrderCommandHandler");
    let subtokens = encode_identifier_vector("create_order_handler");
    let acronym = encode_identifier_vector("coch");
    let unrelated = encode_identifier_vector("DatabaseMigrationRunner");

    assert!(vector_cosine_similarity(&exact, &target) > 0.99);
    assert!(vector_cosine_similarity(&subtokens, &target) > 0.45);
    assert!(vector_cosine_similarity(&acronym, &target) > 0.25);
    assert!(
        vector_cosine_similarity(&subtokens, &target)
            > vector_cosine_similarity(&unrelated, &target)
    );
}

#[test]
fn callers_traverses_interface_implements_and_excludes_unscoped_module_init() {
    use super::service::AnalysisService;
    use ce_ontology::{NodeKind, RelationshipKind};
    use ce_storage::GraphStore;

    let store = GraphStore::open_in_memory().expect("in-memory store");
    let ty = NodeKind::Type.id();
    let fn_k = NodeKind::Function.id();
    let fl = NodeKind::File.id();
    let has_m = RelationshipKind::HasMethod.id();
    let impls = RelationshipKind::Implements.id();
    let calls = RelationshipKind::Calls.id();
    let imports = RelationshipKind::DependsOn.id();
    let contains = RelationshipKind::Contains.id();

    store
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
               (1, 'f:order', {fl}, 'OrderService.cs', 'src/OrderService.cs', 'src/OrderService.cs', jsonb('{{}}')),
               (2, 't:ipg', {ty}, 'IPaymentGateway', 'src/OrderService.cs', 'src/OrderService.cs', jsonb('{{\"kind\":\"interface\"}}')),
               (3, 'fn:ipg_charge', {fn_k}, 'Charge', 'src/OrderService.cs', 'src/OrderService.cs', jsonb('{{\"start_line\":2}}')),
               (4, 't:stripe', {ty}, 'StripeGateway', 'src/OrderService.cs', 'src/OrderService.cs', jsonb('{{\"kind\":\"class\"}}')),
               (5, 'fn:stripe_charge', {fn_k}, 'Charge', 'src/OrderService.cs', 'src/OrderService.cs', jsonb('{{\"start_line\":3}}')),
               (6, 'f:norm', {fl}, 'entity_normalizer.py', 'scripts/entity_normalizer.py', 'scripts/entity_normalizer.py', jsonb('{{}}')),
               (7, 't:norm', {ty}, 'EntityNormalizer', 'scripts/entity_normalizer.py', 'scripts/entity_normalizer.py', jsonb('{{\"kind\":\"class\"}}')),
               (8, 'fn:norm_resolve', {fn_k}, 'resolve', 'scripts/entity_normalizer.py', 'scripts/entity_normalizer.py', jsonb('{{\"start_line\":4}}')),
               (9, 'f:seed', {fl}, 'build_canonical_seed.py', 'scripts/build_canonical_seed.py', 'scripts/build_canonical_seed.py', jsonb('{{}}')),
               (10, 'fn:seed_init', {fn_k}, '<module_init>', 'scripts/build_canonical_seed.py', 'scripts/build_canonical_seed.py', jsonb('{{\"start_line\":1}}')),
               (11, 'f:caller', {fl}, 'normalize_entities.py', 'scripts/normalize_entities.py', 'scripts/normalize_entities.py', jsonb('{{}}')),
               (12, 'fn:run_norm', {fn_k}, 'run_normalization', 'scripts/normalize_entities.py', 'scripts/normalize_entities.py', jsonb('{{\"start_line\":3}}')),
               (13, 'fn:scoped_init', {fn_k}, '<module_init>', 'scripts/normalize_entities.py', 'scripts/normalize_entities.py', jsonb('{{\"start_line\":1}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
               (2, 3, {has_m}, jsonb('{{}}')),
               (4, 5, {has_m}, jsonb('{{}}')),
               (4, 2, {impls}, jsonb('{{}}')),
               (6, 7, {contains}, jsonb('{{}}')),
               (7, 8, {has_m}, jsonb('{{}}')),
               (10, 8, {calls}, jsonb('{{}}')),
               (12, 8, {calls}, jsonb('{{}}')),
               (11, 6, {imports}, jsonb('{{}}')),
               (13, 8, {calls}, jsonb('{{}}'));"
        ))
        .expect("seed callers graph");

    let svc = AnalysisService::new(&store);

    let iface_callers = svc
        .callers("IPaymentGateway.Charge", false, 50)
        .expect("callers IPaymentGateway.Charge");
    assert!(
        iface_callers
            .callers
            .iter()
            .any(|c| c.caller_name == "StripeGateway.Charge" && c.relationship == "IMPLEMENTS"),
        "expected StripeGateway.Charge via IMPLEMENTS, got: {:?}",
        iface_callers.callers
    );

    let norm_callers = svc
        .callers("EntityNormalizer", true, 50)
        .expect("callers EntityNormalizer");
    assert!(
        norm_callers
            .callers
            .iter()
            .any(|c| c.caller_name == "run_normalization"),
        "expected run_normalization caller, got: {:?}",
        norm_callers.callers
    );
    assert!(
        !norm_callers
            .callers
            .iter()
            .any(|c| c.location.contains("build_canonical_seed.py")),
        "unscoped <module_init> in build_canonical_seed.py must be excluded: {:?}",
        norm_callers.callers
    );

    let method_callers = svc
        .callers("EntityNormalizer.resolve", true, 50)
        .expect("callers EntityNormalizer.resolve");
    assert!(
        !method_callers
            .callers
            .iter()
            .any(|c| c.location.contains("build_canonical_seed.py")),
        "unscoped <module_init> must be excluded for EntityNormalizer.resolve: {:?}",
        method_callers.callers
    );
    assert!(
        method_callers
            .callers
            .iter()
            .any(|c| c.caller_name == "<module_init>" && c.location.contains("normalize_entities.py")),
        "scoped <module_init> importing entity_normalizer.py should remain: {:?}",
        method_callers.callers
    );
}

#[test]
fn analyze_code_impact_traverses_endpoint_triggers_to_resolver_callers() {
    use super::service::AnalysisService;
    use ce_ontology::{NodeKind, RelationshipKind};
    use ce_storage::GraphStore;

    let store = GraphStore::open_in_memory().expect("in-memory store");
    let ep = NodeKind::Endpoint.id();
    let fn_k = NodeKind::Function.id();
    let triggers = RelationshipKind::Triggers.id();
    let calls = RelationshipKind::Calls.id();

    store
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
               (1, 'ep:pub', {ep}, 'publishedItems', 'api/schema.ts', 'api/schema.ts', jsonb('{{\"project\":\"backend-api\"}}')),
               (2, 'fn:pub_res', {fn_k}, 'publishedItems.resolve', 'api/schema.ts', 'api/schema.ts', jsonb('{{\"project\":\"backend-api\",\"start_line\":10}}')),
               (3, 'fn:hook', {fn_k}, 'usePublishedItemsQuery', 'web/generated.ts', 'web/generated.ts', jsonb('{{\"project\":\"web-client\",\"start_line\":5}}')),
               (4, 'fn:page', {fn_k}, 'PublishedItemsPage', 'web/PublishedItemsPage.tsx', 'web/PublishedItemsPage.tsx', jsonb('{{\"project\":\"web-client\",\"start_line\":3}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
               (1, 2, {triggers}, jsonb('{{}}')),
               (3, 2, {calls}, jsonb('{{}}')),
               (4, 3, {calls}, jsonb('{{}}'));"
        ))
        .expect("seed endpoint impact");

    let svc = AnalysisService::new(&store);
    let impact = svc
        .analyze_code_impact("publishedItems", 4, 50)
        .expect("analyze_code_impact publishedItems");
    assert!(impact.total_dependents >= 2, "got: {impact:?}");
    let names: Vec<&str> = impact
        .direct_dependents
        .iter()
        .chain(impact.transitive_dependents.iter())
        .map(|d| d.dependent_name.as_str())
        .collect();
    assert!(names.contains(&"usePublishedItemsQuery"), "names={names:?}");
    assert!(names.contains(&"PublishedItemsPage"), "names={names:?}");
}

#[test]
fn clusters_and_filtered_project_dependencies_work_end_to_end() {
    use super::service::AnalysisService;
    use ce_ontology::{NodeKind, RelationshipKind};
    use ce_storage::GraphStore;

    let store = GraphStore::open_in_memory().expect("in-memory store");
    let proj = NodeKind::Project.id();
    let lib = NodeKind::Library.id();
    let svc_k = NodeKind::Service.id();
    let pkg = NodeKind::Package.id();
    let dep_on = RelationshipKind::DependsOn.id();
    let belongs = RelationshipKind::BelongsTo.id();

    let mut sql = format!(
        "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
           (1, 'proj:js:ats-shared-kernel:@ats/shared-kernel', {proj}, '@ats/shared-kernel', 'ats-shared-kernel', 'ats-shared-kernel/package.json', jsonb('{{\"project_type\":\"typescript\",\"role\":\"Library\"}}')),
           (2, 'ws:lib:@ats/shared-kernel', {lib}, '@ats/shared-kernel', '', '', jsonb('{{}}')),"
    );
    sql.push_str(&format!(
        "  (3, 'proj:js:legacy-docs-archive:@ats/legacy-docs-archive', {proj}, '@ats/legacy-docs-archive', 'legacy-docs-archive', 'legacy-docs-archive/package.json', jsonb('{{\"project_type\":\"typescript\",\"role\":\"Library\"}}')),
           (4, 'ws:lib:@ats/legacy-docs-archive', {lib}, '@ats/legacy-docs-archive', '', '', jsonb('{{}}')),
           (5, 'proj:js:billing-special-worker:@ats/billing-special-worker', {proj}, '@ats/billing-special-worker', 'billing-special-worker', 'billing-special-worker/package.json', jsonb('{{\"project_type\":\"typescript\",\"role\":\"Service\"}}')),
           (6, 'proj:py:PolicyGraph:policy-graph', {proj}, 'policy-graph', 'PolicyGraph', 'PolicyGraph/pyproject.toml', jsonb('{{\"project_type\":\"python\"}}')),
           (7, 'pkg:py:httpx', {pkg}, 'httpx', '', '', jsonb('{{\"version\":\">=0.27\"}}'));"
    ));
    store.seed_test_sql(&sql).expect("seed base projects");

    let mut batch = String::from("INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES ");
    let mut edges_sql = String::from("INSERT INTO edges (from_id, to_id, kind, properties) VALUES ");
    edges_sql.push_str(&format!("(2, 1, {belongs}, jsonb('{{}}')), (4, 3, {belongs}, jsonb('{{}}')), (6, 7, {dep_on}, jsonb('{{\"scope\":\"runtime\"}}'))"));
    for i in 1..=6 {
        let pnid = 100 + i;
        let rnid = 200 + i;
        if i > 1 {
            batch.push(',');
        }
        batch.push_str(&format!(
            "({pnid}, 'proj:js:integration-service-erp-{i:02}', {proj}, '@ats/integration-service-erp-{i:02}', 'integration-service-erp-{i:02}', 'integration-service-erp-{i:02}/package.json', jsonb('{{\"project_type\":\"typescript\"}}')),
             ({rnid}, 'ws:s:integration-service-erp-{i:02}', {svc_k}, '@ats/integration-service-erp-{i:02}', '', '', jsonb('{{}}'))"
        ));
        edges_sql.push_str(&format!(
            ", ({rnid}, {pnid}, {belongs}, jsonb('{{}}')), ({pnid}, 1, {dep_on}, jsonb('{{}}')), ({rnid}, 2, {dep_on}, jsonb('{{}}'))"
        ));
    }
    batch.push(';');
    edges_sql.push(';');
    store.seed_test_sql(&batch).expect("seed integration repos");
    store.seed_test_sql(&edges_sql).expect("seed edges");

    let svc = AnalysisService::new(&store);
    let manual: serde_json::Value = serde_json::json!([
        { "name": "billing-custom", "members": ["billing-special-worker"] }
    ]);
    let report = svc
        .partition_workspace_clusters(None, 1.0, 0.15, Some(&manual))
        .expect("partition_workspace_clusters");

    let shared = report
        .shared_libraries
        .as_ref()
        .expect("shared_libraries must exist");
    assert!(shared.members.iter().any(|m| m == "ats-shared-kernel"), "shared={shared:?}");
    assert!(!shared.members.iter().any(|m| m == "legacy-docs-archive"), "shared={shared:?}");
    assert!(report.standalone_units.iter().any(|u| u == "legacy-docs-archive"), "standalone={:?}", report.standalone_units);
    assert!(report.clusters.iter().any(|c| c.id == "billing-custom"), "clusters={:?}", report.clusters);
    let pool = report
        .clusters
        .iter()
        .find(|c| c.id == "integration-service")
        .expect("integration-service fanout pool");
    assert_eq!(pool.unit_count, 6);

    let deps = svc
        .project_dependencies(Some("policy-graph"), DependencyScope::All, 50)
        .expect("project_dependencies policy-graph");
    assert!(!deps.projects.is_empty());
    assert!(
        deps.edges.iter().any(|e| e.dependency == "httpx"),
        "expected httpx in filtered edges: {:?}",
        deps.edges
    );
}
