//! Port of:
//! - `SpecFileCallLiteralExclusionTests.cs` (2 tests)
//! - `FrontendFalsePositiveSqlTests.cs` (4 tests)
//! Total: 6 behavioral tests.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_infra::InfraPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_sdk::ParserRegistry;
use ce_semantics::{extract_sql_table_ops, looks_like_sql};
use ce_storage::GraphStore;

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&CommonPlatform);
    parsers.register_platform(&InfraPlatform);
    parsers.register_platform(&DotnetPlatform);
    parsers.register_platform(&JsPlatform);
    let semantics = SemanticsRegistry::with_all_platforms();
    SharedEnv { parsers, semantics }
});

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempWorkspace {
    root: PathBuf,
    db: PathBuf,
}

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "ce2_t1_specsql_{tag}_{}_{}",
            std::process::id(),
            id
        ));
        std::fs::create_dir_all(&base).expect("create temp ws");
        let db = base.join(".ce_test_graph.db");
        Self { root: base, db }
    }

    fn write(&self, rel: &str, content: &str) {
        let full = self.root.join(rel);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).expect("create parent dirs");
        }
        std::fs::write(full, content).expect("write fixture file");
    }

    fn scan(&self) -> GraphStore {
        let env = &*ENV;
        let mut opts = IndexOptions::new(&self.root, &self.db);
        opts.clear = true;
        IndexerV2::new(&env.parsers, &env.semantics)
            .scan(&opts)
            .unwrap_or_else(|e| panic!("scan failed for {}: {e}", self.root.display()));
        GraphStore::open_read_only(&self.db).expect("open db")
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn str_cell(val: &serde_json::Value) -> String {
    match val {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn query_strings(store: &GraphStore, cypher: &str) -> Vec<String> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect()
}

// ============================================================================
// 1. SpecFileCallLiteralExclusionTests (2 tests)
// ============================================================================

#[test]
fn regular_source_produces_call_literals() {
    let ws = TempWorkspace::new("regular_call_lit");
    ws.write("package.json", r#"{"name": "helpers-app"}"#);
    ws.write(
        "src/helpers/target-url-generator.helper.ts",
        "export const link = helper.generateLink('campaign-42');\n",
    );
    let store = ws.scan();
    let lits = query_strings(&store, "MATCH (c:CallLiteral) RETURN c.value");
    assert!(
        lits.iter().any(|v| v.contains("campaign-42")),
        "regular source file must produce CallLiteral for 'campaign-42', got: {lits:?}"
    );
}

#[test]
fn spec_source_produces_no_call_literals() {
    let ws = TempWorkspace::new("spec_no_call_lit");
    ws.write("package.json", r#"{"name": "helpers-app"}"#);
    ws.write(
        "src/helpers/target-url-generator.helper.spec.ts",
        r#"
describe('TargetUrlGeneratorHelper', () => {
  it('builds the link', () => {
    expect(helper.generateLink('campaign-42')).toBeDefined();
  });
});
"#,
    );
    let store = ws.scan();
    let lits = query_strings(&store, "MATCH (c:CallLiteral) RETURN c.value");
    assert!(
        lits.is_empty(),
        "*.spec.ts sources must produce 0 CallLiteral nodes, got: {lits:?}"
    );
}

// ============================================================================
// 2. FrontendFalsePositiveSqlTests (4 tests)
// ============================================================================

#[test]
fn try_parse_sql_rejects_ui_strings_and_natural_language() {
    let false_positives = [
        "'Select person'",
        "'agRichSelectCellEditor'",
        "'Delete custom rate'",
        "Are you sure you want to delete the rate?",
        "Select person from dropdown.",
        "Select user from dropdown",
        "Select: Choose an item",
        "Update: status was refreshed",
        "Delete from options",
    ];
    for s in false_positives {
        assert!(
            !looks_like_sql(s),
            "UI / natural-language string '{s}' must NOT be classified as SQL"
        );
        let ops = extract_sql_table_ops(s);
        assert!(
            ops.is_empty(),
            "UI / natural-language string '{s}' must yield 0 SQL table ops, got: {ops:?}"
        );
    }
}

#[test]
fn try_parse_sql_accepts_valid_sql_queries() {
    let valid_queries = [
        ("SELECT id, name FROM users WHERE active = 1", "users"),
        (
            "SELECT * FROM warehouse_inventory WHERE product_id = @Id",
            "warehouse_inventory",
        ),
        (
            "DELETE FROM orders WHERE status = 'cancelled'",
            "orders",
        ),
        (
            "UPDATE accounts SET balance = balance + 10 WHERE id = 1",
            "accounts",
        ),
        (
            "INSERT INTO audit_logs (msg) VALUES ('test')",
            "audit_logs",
        ),
    ];
    for (sql, expected_table) in valid_queries {
        assert!(looks_like_sql(sql), "Valid SQL '{sql}' must pass looks_like_sql");
        let ops = extract_sql_table_ops(sql);
        assert!(
            ops.iter().any(|op| op.table_name.eq_ignore_ascii_case(expected_table)),
            "Valid SQL '{sql}' should extract table '{expected_table}', got: {ops:?}"
        );
    }
}

#[test]
fn is_frontend_file_path_identifies_ui_components_and_pages_correctly() {
    let ws = TempWorkspace::new("frontend_vs_backend_sql");
    ws.write("services/fe/package.json", r#"{"name": "fe"}"#);
    ws.write(
        "services/fe/src/app/pages/rates/modules/rates-custom/rates-custom.component.ts",
        r#"
export const RATES_LABELS = {
  prompt: 'Select person from dropdown',
  action: 'Delete from options',
  cell: 'agRichSelectCellEditor',
};
"#,
    );
    ws.write(
        "services/fe/src/app/pages/quartal-plans/models/okr-grid.model.ts",
        "export const PLAN_HINT = 'Update: status was refreshed';\n",
    );
    ws.write(
        "services/fe/src/components/UserModal.tsx",
        "export const UserModal = () => <div>Select: Choose an item</div>;\n",
    );
    ws.write(
        "services/fe/src/views/DashboardView.vue",
        "<template><div>Are you sure you want to delete the rate?</div></template>\n",
    );

    ws.write("services/bff/package.json", r#"{"name": "bff"}"#);
    ws.write(
        "services/bff/src/user/user.repository.ts",
        r#"
export async function findActiveUsers(db: any) {
  return db.query('SELECT id, name FROM users WHERE active = 1');
}
"#,
    );

    let store = ws.scan();
    let tables = query_strings(&store, "MATCH (t:Table) RETURN t.name");
    assert!(
        tables.iter().any(|t| t == "users"),
        "Backend repository SQL must still extract Table 'users', got: {tables:?}"
    );
    for bad in ["dropdown", "options", "person", "rate"] {
        assert!(
            !tables.iter().any(|t| t.eq_ignore_ascii_case(bad)),
            "Frontend UI file must NOT emit false SQL Table '{bad}', got: {tables:?}"
        );
    }
}

#[test]
fn is_project_directory_rejects_ng_secondary_entry_points_inside_src_lib() {
    let ws = TempWorkspace::new("ng_secondary_entry");
    ws.write(
        "services/fe/projects/ui/package.json",
        r#"{"name": "ui", "version": "1.0.0"}"#,
    );
    ws.write(
        "services/fe/projects/ui/src/lib/button/package.json",
        r#"{"ngPackage": {"lib": {"entryFile": "public-api.ts", "cssUrl": "inline"}}}"#,
    );
    ws.write(
        "services/fe/projects/ui/src/lib/button/public-api.ts",
        "export const ButtonComponent = {};\n",
    );

    let store = ws.scan();
    let projects = query_strings(&store, "MATCH (p:Project) RETURN p.name");
    assert!(
        projects.iter().any(|p| p == "ui"),
        "Root library project 'ui' with name in package.json must be a Project, got: {projects:?}"
    );
    assert!(
        !projects.iter().any(|p| p == "button"),
        "Angular secondary entry point without package name must NOT be a standalone Project, got: {projects:?}"
    );
}
