#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_analysis::AnalysisService;
use ce_ontology::{ArchitectureViewKind, NodeKind, RelationshipKind};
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
            "ce_analysis_t4_arch_{label}_{}_{}.db",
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

#[test]
fn get_view_delegates_to_engine_successfully() {
    let db = TempDb::new("view");
    let proj = NodeKind::Project.id();
    db.store()
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
               (1, 'proj:test', {proj}, 'TestService', 'TestService', 'TestService', jsonb('{{\"role\":\"Service\",\"is_library\":\"false\"}}'));"
        ))
        .expect("seed project");

    let svc = AnalysisService::new(db.store());
    let view = svc
        .architecture_view(ArchitectureViewKind::SystemContext, None, false)
        .expect("architecture_view SystemContext");

    let systems = view["systems"].as_array().expect("systems array");
    assert!(
        systems
            .iter()
            .any(|s| s["name"].as_str() == Some("TestService")),
        "expected TestService in {view}"
    );
}

#[test]
fn get_all_projects_returns_project_names() {
    let db = TempDb::new("all_proj");
    let proj = NodeKind::Project.id();
    db.store()
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
               (1, 'p1', {proj}, 'OrderService', 'OrderService', 'OrderService', jsonb('{{}}')),
               (2, 'p2', {proj}, 'BillingService', 'BillingService', 'BillingService', jsonb('{{}}'));"
        ))
        .expect("seed projects");

    let svc = AnalysisService::new(db.store());
    let projects = svc.all_projects().expect("all_projects");

    assert!(projects.contains(&"OrderService".to_owned()));
    assert!(projects.contains(&"BillingService".to_owned()));
}

#[test]
fn get_metadata_returns_aggregates() {
    let db = TempDb::new("meta");
    let proj = NodeKind::Project.id();
    let db_kind = NodeKind::Database.id();
    let uses_db = RelationshipKind::UsesDb.id();
    db.store()
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
               (1, 'p1', {proj}, 'AuthService', 'AuthService', 'AuthService', jsonb('{{}}')),
               (2, 'db1', {db_kind}, 'users_db', 'appsettings.json', 'appsettings.json', jsonb('{{}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
               (1, 2, {uses_db}, jsonb('{{}}'));"
        ))
        .expect("seed metadata");

    let svc = AnalysisService::new(db.store());
    let meta = svc.graph_metadata().expect("graph_metadata");

    assert_eq!(meta.total_nodes, 2);
    assert_eq!(meta.total_edges, 1);
}

#[test]
fn get_node_usages_returns_all_usages_of_database() {
    let db = TempDb::new("usages");
    let proj = NodeKind::Project.id();
    let file = NodeKind::File.id();
    let db_kind = NodeKind::Database.id();
    let uses_db = RelationshipKind::UsesDb.id();
    let writes_to = RelationshipKind::WritesTo.id();

    db.store()
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
               (1, 'p1', {proj}, 'OrderService', 'OrderService', 'OrderService', jsonb('{{}}')),
               (2, 'p2', {proj}, 'BillingService', 'BillingService', 'BillingService', jsonb('{{}}')),
               (3, 'f1', {file}, 'OrderRepository.cs', 'src/OrderRepository.cs', 'src/OrderRepository.cs', jsonb('{{\"line\":42}}')),
               (4, 'db1', {db_kind}, 'orders_db', 'appsettings.json', 'appsettings.json', jsonb('{{\"line\":10}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
               (1, 4, {uses_db}, jsonb('{{}}')),
               (2, 4, {uses_db}, jsonb('{{}}')),
               (3, 4, {writes_to}, jsonb('{{}}'));"
        ))
        .expect("seed usages");

    let svc = AnalysisService::new(db.store());
    let result = svc.node_usages("db1").expect("node_usages");

    assert_eq!(result.target_name, "orders_db");
    assert!(result.usages.len() >= 3);
    assert!(
        result
            .usages
            .iter()
            .any(|u| u.source_name == "OrderService" && u.relationship == "USES_DB")
    );
    assert!(
        result
            .usages
            .iter()
            .any(|u| u.source_name == "BillingService" && u.relationship == "USES_DB")
    );
    assert!(
        result
            .usages
            .iter()
            .any(|u| u.source_name == "OrderRepository.cs" && u.file_path == "src/OrderRepository.cs")
    );
}
