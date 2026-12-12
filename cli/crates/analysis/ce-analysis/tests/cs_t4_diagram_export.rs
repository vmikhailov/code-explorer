#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_analysis::AnalysisService;
use ce_ontology::{DiagramFormat, DiagramType, NodeKind, RelationshipKind};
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
            "ce_analysis_t4_diag_{label}_{}_{}.db",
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

fn seed_diagram_workspace(store: &GraphStore) {
    let ws = NodeKind::Workspace.id();
    let proj = NodeKind::Project.id();
    let db = NodeKind::Database.id();
    let ext = NodeKind::ExternalService.id();
    let typ = NodeKind::Type.id();
    let tbl = NodeKind::Table.id();

    let uses_db = RelationshipKind::UsesDb.id();
    let svc_call = RelationshipKind::ServiceCall.id();
    let implemented_by = RelationshipKind::ImplementedBy.id();

    store
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
               (1, 'ws:demo', {ws}, 'diagram_test', '/tmp/diagram_test', '/tmp/diagram_test', jsonb('{{}}')),
               (2, 'proj:order', {proj}, 'OrderService', 'OrderService', 'OrderService/OrderService.csproj', jsonb('{{\"project_type\":\"C#\",\"role\":\"Service\",\"is_library\":\"false\"}}')),
               (3, 'proj:common', {proj}, 'CommonUtils', 'CommonUtils', 'CommonUtils/CommonUtils.csproj', jsonb('{{\"project_type\":\"C#\",\"role\":\"SharedLibrary\",\"is_library\":\"true\"}}')),
               (4, 'db:postgres', {db}, 'Postgres', 'OrderService/appsettings.json', 'OrderService/appsettings.json', jsonb('{{\"engine\":\"Postgres\",\"db_type\":\"Relational\"}}')),
               (5, 'ext:stripe', {ext}, 'Stripe', 'OrderService/appsettings.json', 'OrderService/appsettings.json', jsonb('{{}}')),
               (6, 'type:order', {typ}, 'Order', 'OrderService/Order.cs', 'OrderService/Order.cs', jsonb('{{\"kind\":\"Class\",\"project\":\"OrderService\"}}')),
               (7, 'tbl:orders', {tbl}, 'orders', 'OrderService/Order.cs', 'OrderService/Order.cs', jsonb('{{}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
               (2, 4, {uses_db}, jsonb('{{}}')),
               (2, 5, {svc_call}, jsonb('{{}}')),
               (7, 6, {implemented_by}, jsonb('{{}}'));"
        ))
        .expect("seed diagram workspace");
}

#[test]
fn export_mermaid_architecture() {
    let db = TempDb::new("mermaid_arch");
    seed_diagram_workspace(db.store());
    let svc = AnalysisService::new(db.store());

    let mermaid = svc
        .export_diagram(DiagramFormat::Mermaid, DiagramType::Architecture, None, false)
        .expect("export mermaid architecture");

    assert!(mermaid.starts_with("flowchart TD"), "got:\n{mermaid}");
    assert!(mermaid.contains("OrderService"), "got:\n{mermaid}");
    assert!(!mermaid.contains("CommonUtils"), "got:\n{mermaid}");
    assert!(
        mermaid.to_ascii_lowercase().contains("postgres"),
        "got:\n{mermaid}"
    );
    assert!(mermaid.contains("Stripe"), "got:\n{mermaid}");
}

#[test]
fn export_mermaid_architecture_with_libraries_includes_libraries_subgraph() {
    let db = TempDb::new("mermaid_libs");
    seed_diagram_workspace(db.store());
    let svc = AnalysisService::new(db.store());

    let mermaid = svc
        .export_diagram(DiagramFormat::Mermaid, DiagramType::Architecture, None, true)
        .expect("export mermaid architecture with libs");

    assert!(mermaid.starts_with("flowchart TD"), "got:\n{mermaid}");
    assert!(mermaid.contains("OrderService"), "got:\n{mermaid}");
    assert!(mermaid.contains("CommonUtils"), "got:\n{mermaid}");
    assert!(
        mermaid.contains("subgraph Libraries [Shared Libraries & SDKs]"),
        "got:\n{mermaid}"
    );
}

#[test]
fn export_c4_architecture() {
    let db = TempDb::new("c4_arch");
    seed_diagram_workspace(db.store());
    let svc = AnalysisService::new(db.store());

    let c4 = svc
        .export_diagram(DiagramFormat::C4, DiagramType::Architecture, None, false)
        .expect("export c4 architecture");

    assert!(c4.starts_with("C4Container"), "got:\n{c4}");
    assert!(c4.contains("Container("), "got:\n{c4}");
    assert!(!c4.contains("CommonUtils"), "got:\n{c4}");
    assert!(c4.contains("ContainerDb("), "got:\n{c4}");
}

#[test]
fn export_c4_architecture_with_libraries() {
    let db = TempDb::new("c4_libs");
    seed_diagram_workspace(db.store());
    let svc = AnalysisService::new(db.store());

    let c4 = svc
        .export_diagram(DiagramFormat::C4, DiagramType::Architecture, None, true)
        .expect("export c4 architecture with libs");

    assert!(c4.starts_with("C4Container"), "got:\n{c4}");
    assert!(c4.contains("Container("), "got:\n{c4}");
    assert!(c4.contains("CommonUtils"), "got:\n{c4}");
    assert!(c4.contains("Shared Library"), "got:\n{c4}");
}

#[test]
fn export_data_lineage() {
    let db = TempDb::new("lineage");
    seed_diagram_workspace(db.store());
    let svc = AnalysisService::new(db.store());

    let lineage = svc
        .export_diagram(DiagramFormat::Mermaid, DiagramType::DataLineage, None, false)
        .expect("export lineage");

    assert!(lineage.starts_with("flowchart LR"), "got:\n{lineage}");
    assert!(lineage.contains("Order"), "got:\n{lineage}");
    assert!(lineage.contains("orders"), "got:\n{lineage}");
    assert!(lineage.contains("PERSISTED_IN"), "got:\n{lineage}");
}

#[test]
fn export_domain_mermaid() {
    let db = TempDb::new("domain");
    seed_diagram_workspace(db.store());
    let svc = AnalysisService::new(db.store());

    let domain = svc
        .export_diagram(
            DiagramFormat::Mermaid,
            DiagramType::DomainServices,
            None,
            false,
        )
        .expect("export domain");

    assert!(domain.starts_with("flowchart TD"), "got:\n{domain}");
    assert!(domain.contains("Databases"), "got:\n{domain}");
    assert!(
        domain.to_ascii_lowercase().contains("orderservice"),
        "got:\n{domain}"
    );
}
