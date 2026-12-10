//! Tier-5 identifier search tests ported from `CodeExplorer.Tests/IdentifierSearchTests.cs`.

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_ontology::{NodeKind, RelationshipKind};
use ce_storage::{GraphStore, IndexedEdgeRecord, IndexedGraphWriter, IndexedNodeRecord};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ce_storage_t5_search_{tag}_{}_{}",
            std::process::id(),
            id
        ));
        let _ = std::fs::create_dir_all(&dir);
        Self(dir)
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn seed_search_graph(store: &GraphStore) {
    let type_k = NodeKind::Type.id();
    let fn_k = NodeKind::Function.id();
    let ep_k = NodeKind::Endpoint.id();
    let mem_k = NodeKind::Member.id();
    let has_method = RelationshipKind::HasMethod.id();
    let has_member = RelationshipKind::HasMember.id();

    let sql = format!(
        "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
          (1, 't1', {type_k}, 'GateCommandHandler', 'cli/Commands/GateCommandHandler.cs', NULL, jsonb('{{\"start_line\":10}}')),
          (2, 'f1', {fn_k}, 'HandleAsync', 'cli/Commands/GateCommandHandler.cs', NULL, jsonb('{{\"start_line\":17}}')),
          (3, 'ep1', {ep_k}, 'POST:/api/gates/check', 'Server.cs', NULL, jsonb('{{\"route_template\":\"/api/gates/check\",\"start_line\":330}}')),
          (4, 'm1', {mem_k}, 'GetGatesRequest', 'ws:sym:cli/Protocol.cs:Member:GetGatesRequest', 'cli/Protocol.cs', jsonb('{{\"start_line\":26}}'));
         INSERT INTO edges (from_id, to_id, kind, properties) VALUES
          (1, 2, {has_method}, jsonb('{{}}')),
          (1, 4, {has_member}, jsonb('{{}}'));"
    );
    store.seed_test_sql(&sql).expect("seed search graph");
}

#[test]
fn hybrid_search_scores_are_normalized_and_rank_related_higher_than_unrelated() {
    let store = GraphStore::open_in_memory().expect("open_in_memory");
    let fn_k = NodeKind::Function.id();
    let sql = format!(
        "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
          (1, 'f_exact', {fn_k}, 'HandleAsync', 'cli/Commands/GateCommandHandler.cs', 'cli/Commands/GateCommandHandler.cs', jsonb('{{}}')),
          (2, 'f_related', {fn_k}, 'GateCommandHandler.HandleAsync', 'cli/Commands/GateCommandHandler.cs', 'cli/Commands/GateCommandHandler.cs', jsonb('{{}}')),
          (3, 'f_unrelated', {fn_k}, 'RandomUnrelatedCustomerPaymentService', 'src/Payment.cs', 'src/Payment.cs', jsonb('{{}}'));"
    );
    store.seed_test_sql(&sql).expect("seed ranking graph");

    // Querying "HandleAsync" scores HandleAsync / GateCommandHandler.HandleAsync above unrelated.
    let res_method = store
        .find_symbols_hybrid("HandleAsync", None, None, 10)
        .expect("search HandleAsync");
    assert!(!res_method.is_empty());
    for m in &res_method {
        assert!(
            (0.0..=1.0).contains(&m.score),
            "score must be normalized in [0, 1], got {}",
            m.score
        );
    }
    assert_eq!(res_method[0].name, "HandleAsync");
    assert!(res_method[0].score > 0.40);
    assert!(
        !res_method
            .iter()
            .any(|m| m.name == "RandomUnrelatedCustomerPaymentService"),
        "unrelated identifier should not pass MIN_HYBRID_SCORE: {res_method:?}"
    );

    // Querying "gate command" scores GateCommandHandler.HandleAsync > 0.40 and excludes unrelated.
    let res_partial = store
        .find_symbols_hybrid("gate command", None, None, 10)
        .expect("search gate command");
    assert!(!res_partial.is_empty());
    assert_eq!(res_partial[0].name, "GateCommandHandler.HandleAsync");
    assert!(res_partial[0].score > 0.40);
    assert!(
        !res_partial
            .iter()
            .any(|m| m.name == "RandomUnrelatedCustomerPaymentService")
    );
}

#[test]
fn identifier_search_engine_finds_exact_and_fuzzy_matches_in_memory() {
    let store = GraphStore::open_in_memory().expect("open_in_memory");
    seed_search_graph(&store);
    assert_search_assertions(&store);
}

#[test]
fn identifier_search_engine_finds_exact_and_fuzzy_matches_with_compact_fts5() {
    let tmp = TempDirGuard::new("fts5");
    let db_path = tmp.0.join("search.db");

    let nodes = vec![
        IndexedNodeRecord {
            nid: 1,
            id: "t1",
            kind: NodeKind::Type,
            name: "GateCommandHandler",
            path: Some("cli/Commands/GateCommandHandler.cs"),
            file_path: None,
            properties_json: r#"{"start_line":10}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 2,
            id: "f1",
            kind: NodeKind::Function,
            name: "HandleAsync",
            path: Some("cli/Commands/GateCommandHandler.cs"),
            file_path: None,
            properties_json: r#"{"start_line":17}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 3,
            id: "ep1",
            kind: NodeKind::Endpoint,
            name: "POST:/api/gates/check",
            path: Some("Server.cs"),
            file_path: None,
            properties_json: r#"{"route_template":"/api/gates/check","start_line":330}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 4,
            id: "m1",
            kind: NodeKind::Member,
            name: "GetGatesRequest",
            path: Some("ws:sym:cli/Protocol.cs:Member:GetGatesRequest"),
            file_path: Some("cli/Protocol.cs"),
            properties_json: r#"{"start_line":26}"#.to_owned(),
        },
    ];
    let edges = vec![
        IndexedEdgeRecord {
            from_nid: 1,
            to_nid: 2,
            kind: RelationshipKind::HasMethod,
            properties_json: None,
        },
        IndexedEdgeRecord {
            from_nid: 1,
            to_nid: 4,
            kind: RelationshipKind::HasMember,
            properties_json: None,
        },
    ];

    IndexedGraphWriter::write_atomic(&db_path, &tmp.0, &nodes, &edges, &[], &[], false)
        .expect("write_atomic");
    let store = GraphStore::open_read_only(&db_path).expect("open_read_only");
    assert_search_assertions(&store);
}

fn assert_search_assertions(store: &GraphStore) {
    // 1. Search for "HandleAsync"
    let res1 = store
        .find_symbols_hybrid("HandleAsync", None, None, 10)
        .expect("search HandleAsync");
    assert!(!res1.is_empty(), "expected matches for HandleAsync");
    assert_eq!(res1[0].full_name, "GateCommandHandler.HandleAsync");

    // 2. Search for route "/api/gates/check" via "gates check"
    let res2 = store
        .find_symbols_hybrid("gates check", None, None, 10)
        .expect("search gates check");
    assert!(!res2.is_empty(), "expected matches for 'gates check'");
    assert!(
        res2.iter().any(|r| r.name.contains("gates/check")),
        "expected endpoint containing 'gates/check', got: {res2:?}"
    );

    // 3. Resolve "GateCommandHandler.HandleAsync" -> node_id == "f1"
    let resolved = store
        .find_symbols_hybrid("GateCommandHandler.HandleAsync", None, None, 5)
        .expect("resolve GateCommandHandler.HandleAsync");
    assert!(!resolved.is_empty(), "expected match for GateCommandHandler.HandleAsync");
    assert_eq!(resolved[0].node_id, "f1");

    // 4. Member node returns clean file_path instead of symbol ID path
    let member_matches = store
        .find_symbols_hybrid("GetGatesRequest", Some("Member"), None, 10)
        .expect("search Member GetGatesRequest");
    assert_eq!(member_matches.len(), 1, "got: {member_matches:?}");
    assert_eq!(member_matches[0].file_path.as_deref(), Some("cli/Protocol.cs"));

    // 5. Non-existent identifier without trigram overlap does not return hash-collision noise
    let bogus_matches = store
        .find_symbols_hybrid("Terraform", None, None, 10)
        .expect("search Terraform");
    assert!(bogus_matches.is_empty(), "expected empty, got: {bogus_matches:?}");
}
