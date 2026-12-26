#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_analysis::{
    AnalysisService, ContextGateRule, ContextPackRequest, extract_search_concepts,
};
use ce_ontology::{NodeKind, RelationshipKind};
use ce_storage::GraphStore;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempDb {
    path: PathBuf,
    store: Option<GraphStore>,
}

impl TempDb {
    fn new(label: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "ce_analysis_t5_ctx_{label}_{}_{}.db",
            std::process::id(),
            id
        ));
        let _ = std::fs::remove_file(&path);
        let store = GraphStore::open(&path).expect("open temp GraphStore");
        Self {
            path,
            store: Some(store),
        }
    }

    fn store(&self) -> &GraphStore {
        self.store.as_ref().expect("temp GraphStore open")
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        self.store.take();
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_file(self.path.with_extension("db-wal"));
        let _ = std::fs::remove_file(self.path.with_extension("db-shm"));
    }
}

// Adapted from C# `c.name + '.' + fn.name AS symbol` because `cypher-sql` compiles `+` as
// SQLite numeric addition rather than string concatenation.
const GATE_QUERY: &str = "MATCH (c:Type)-[:HAS_METHOD]->(fn:Function)-[:WRITES_TO]->(t:Table) \
    WHERE c.name ENDS WITH 'Controller' \
    RETURN coalesce(fn.file_path, c.file_path) AS file, \
           coalesce(fn.start_line, 1) AS line, \
           fn.name AS symbol, \
           t.name AS target, \
           'Direct DB write in controller' AS message";

#[test]
fn extract_search_concepts_synthesizes_camel_case_compounds_and_filters_stop_words() {
    let (concepts, tokens) =
        extract_search_concepts("when an API key is revoked, clean up usage limits");

    assert!(tokens.contains(&"api".to_owned()), "tokens={tokens:?}");
    assert!(tokens.contains(&"key".to_owned()), "tokens={tokens:?}");
    assert!(tokens.contains(&"revoked".to_owned()), "tokens={tokens:?}");
    assert!(tokens.contains(&"usage".to_owned()), "tokens={tokens:?}");
    assert!(tokens.contains(&"limit".to_owned()), "tokens={tokens:?}");
    assert!(!tokens.contains(&"when".to_owned()), "tokens={tokens:?}");

    assert!(
        concepts.contains(&"apiKey".to_owned()),
        "concepts={concepts:?}"
    );
    assert!(
        concepts.contains(&"usageLimit".to_owned()),
        "concepts={concepts:?}"
    );
}

#[test]
fn get_task_context_returns_anchors_canonical_owner_side_effects_and_ratcheted_legacy_trap() {
    let db = TempDb::new("pack");
    let typ = NodeKind::Type.id();
    let fun = NodeKind::Function.id();
    let tbl = NodeKind::Table.id();

    let has_method = RelationshipKind::HasMethod.id();
    let calls = RelationshipKind::Calls.id();
    let writes_to = RelationshipKind::WritesTo.id();
    let reads_from = RelationshipKind::ReadsFrom.id();
    let implemented_by = RelationshipKind::ImplementedBy.id();
    let uses_type = RelationshipKind::UsesType.id();

    db.store()
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
               (1, 'type:ul_entity', {typ}, 'UsageLimitEntity', 'src/usage-limit/usage-limit.entity.ts', 'src/usage-limit/usage-limit.entity.ts', jsonb('{{\"start_line\":3}}')),
               (2, 'tbl:usage_limit', {tbl}, 'usageLimit', 'src/usage-limit/usage-limit.entity.ts', 'src/usage-limit/usage-limit.entity.ts', jsonb('{{}}')),
               (3, 'type:cache_svc', {typ}, 'WorkspaceCacheService', 'src/usage-limit/cache.service.ts', 'src/usage-limit/cache.service.ts', jsonb('{{\"start_line\":3}}')),
               (4, 'fn:invalidate_cache', {fun}, 'invalidateUsageCache', 'src/usage-limit/cache.service.ts', 'src/usage-limit/cache.service.ts', jsonb('{{\"start_line\":4}}')),
               (5, 'type:ul_svc', {typ}, 'UsageLimitService', 'src/usage-limit/usage-limit.service.ts', 'src/usage-limit/usage-limit.service.ts', jsonb('{{\"start_line\":8}}')),
               (6, 'fn:delete_limit', {fun}, 'deleteLimit', 'src/usage-limit/usage-limit.service.ts', 'src/usage-limit/usage-limit.service.ts', jsonb('{{\"start_line\":15}}')),
               (7, 'fn:find_limits', {fun}, 'findLimits', 'src/usage-limit/usage-limit.service.ts', 'src/usage-limit/usage-limit.service.ts', jsonb('{{\"start_line\":20}}')),
               (8, 'type:api_ctrl', {typ}, 'ApiKeyController', 'src/auth/api-key.controller.ts', 'src/auth/api-key.controller.ts', jsonb('{{\"start_line\":7}}')),
               (9, 'fn:legacy_seed', {fun}, 'legacySeed', 'src/auth/api-key.controller.ts', 'src/auth/api-key.controller.ts', jsonb('{{\"start_line\":14}}')),
               (10, 'fn:revoke_key', {fun}, 'revokeApiKey', 'src/auth/api-key.controller.ts', 'src/auth/api-key.controller.ts', jsonb('{{\"start_line\":19}}')),
               (11, 'type:ul_mod', {typ}, 'UsageLimitModule', 'src/usage-limit/usage-limit.module.ts', 'src/usage-limit/usage-limit.module.ts', jsonb('{{\"start_line\":6}}')),
               (12, 'type:api_mod', {typ}, 'ApiKeyModule', 'src/auth/api-key.module.ts', 'src/auth/api-key.module.ts', jsonb('{{\"start_line\":5}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
               (2, 1, {implemented_by}, jsonb('{{}}')),
               (3, 4, {has_method}, jsonb('{{}}')),
               (5, 6, {has_method}, jsonb('{{}}')),
               (5, 7, {has_method}, jsonb('{{}}')),
               (6, 2, {writes_to}, jsonb('{{}}')),
               (6, 4, {calls}, jsonb('{{}}')),
               (7, 2, {reads_from}, jsonb('{{}}')),
               (8, 9, {has_method}, jsonb('{{}}')),
               (8, 10, {has_method}, jsonb('{{}}')),
               (9, 2, {writes_to}, jsonb('{{}}')),
               (11, 5, {uses_type}, jsonb('{{}}')),
               (11, 3, {uses_type}, jsonb('{{}}')),
               (12, 8, {uses_type}, jsonb('{{}}'));"
        ))
        .expect("seed context pack graph");

    let mut baseline_keys = BTreeSet::new();
    baseline_keys.insert("src/auth/api-key.controller.ts|legacySeed|usageLimit".to_owned());

    let req = ContextPackRequest {
        query: "revoke api key usage limit".to_owned(),
        max_anchors: 8,
        include_gates: true,
        gate_rules: vec![ContextGateRule {
            id: "SIG-CTX-001".to_owned(),
            name: "No Direct Controller DB Writes".to_owned(),
            remediation: "Delegate table mutations to the owning domain Service.".to_owned(),
            query: GATE_QUERY.to_owned(),
            baseline_keys,
        }],
    };

    let svc = AnalysisService::new(db.store());
    let yaml = svc
        .build_task_context_yaml(&req)
        .expect("build_task_context_yaml");

    assert!(yaml.contains("ApiKeyController"), "yaml:\n{yaml}");
    assert!(yaml.contains("UsageLimitService"), "yaml:\n{yaml}");
    assert!(yaml.contains("invalidateUsageCache"), "yaml:\n{yaml}");
    assert!(
        yaml.contains("canonicalOwner: UsageLimitService"),
        "yaml:\n{yaml}"
    );
    assert!(yaml.contains("ApiKeyModule"), "yaml:\n{yaml}");
    assert!(yaml.contains("UsageLimitModule"), "yaml:\n{yaml}");
    assert!(yaml.contains("SAFE_DIRECT_IMPORT"), "yaml:\n{yaml}");
    assert!(yaml.contains("SIG-CTX-001"), "yaml:\n{yaml}");
    assert!(yaml.contains("TOLERATED LEGACY DEBT"), "yaml:\n{yaml}");
}

#[test]
fn context_pack_resolves_v2_file_based_module_wiring_and_cycles() {
    let db = TempDb::new("file_mod_wiring");
    let typ = NodeKind::Type.id();
    let fun = NodeKind::Function.id();
    let file = NodeKind::File.id();

    let has_method = RelationshipKind::HasMethod.id();
    let depends_on = RelationshipKind::DependsOn.id();

    db.store()
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
               (1, 'f:orders_mod', {file}, 'orders.module.ts', 'src/orders/orders.module.ts', 'src/orders/orders.module.ts', jsonb('{{}}')),
               (2, 'f:orders_svc', {file}, 'orders.service.ts', 'src/orders/orders.service.ts', 'src/orders/orders.service.ts', jsonb('{{}}')),
               (3, 'f:billing_mod', {file}, 'billing.module.ts', 'src/billing/billing.module.ts', 'src/billing/billing.module.ts', jsonb('{{}}')),
               (4, 'f:billing_svc', {file}, 'billing.service.ts', 'src/billing/billing.service.ts', 'src/billing/billing.service.ts', jsonb('{{}}')),
               (5, 't:orders_mod', {typ}, 'OrdersModule', 'src/orders/orders.module.ts', 'src/orders/orders.module.ts', jsonb('{{\"start_line\":3}}')),
               (6, 't:orders_svc', {typ}, 'OrdersService', 'src/orders/orders.service.ts', 'src/orders/orders.service.ts', jsonb('{{\"start_line\":4}}')),
               (7, 'fn:cancel_order', {fun}, 'cancelOrder', 'src/orders/orders.service.ts', 'src/orders/orders.service.ts', jsonb('{{\"start_line\":10}}')),
               (8, 't:billing_mod', {typ}, 'BillingModule', 'src/billing/billing.module.ts', 'src/billing/billing.module.ts', jsonb('{{\"start_line\":3}}')),
               (9, 't:billing_svc', {typ}, 'BillingService', 'src/billing/billing.service.ts', 'src/billing/billing.service.ts', jsonb('{{\"start_line\":4}}')),
               (10, 'fn:refund_billing', {fun}, 'refundBilling', 'src/billing/billing.service.ts', 'src/billing/billing.service.ts', jsonb('{{\"start_line\":12}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
               (6, 7, {has_method}, jsonb('{{}}')),
               (9, 10, {has_method}, jsonb('{{}}')),
               (1, 2, {depends_on}, jsonb('{{}}')),
               (3, 4, {depends_on}, jsonb('{{}}')),
               (1, 3, {depends_on}, jsonb('{{}}'));"
        ))
        .expect("seed file-based module wiring graph");

    let req = ContextPackRequest::new("cancel order refund billing");
    let svc = AnalysisService::new(db.store());
    let pack = svc
        .build_task_context_pack(&req)
        .expect("build_task_context_pack");
    let wiring = pack
        .module_wiring_and_cycle_safety
        .expect("expected file-based moduleWiringAndCycleSafety");

    assert!(
        wiring
            .import_safety_verdicts
            .iter()
            .any(|v| v.contains("ALREADY_IMPORTED: OrdersModule already imports BillingModule")),
        "verdicts={:?}",
        wiring.import_safety_verdicts
    );
    assert!(
        wiring
            .import_safety_verdicts
            .iter()
            .any(|v| v.contains("CYCLE_WARNING: Importing OrdersModule into BillingModule")),
        "verdicts={:?}",
        wiring.import_safety_verdicts
    );
}
