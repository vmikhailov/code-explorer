//! Ported Tier-1 `IgnoreAndVendorFilterTests` (13 remaining methods, excluding
//! `Test_Layer1Scan_NegatedDirectory_IndexesReincludedFiles` basic case already in
//! `cs_ported_tier1.rs`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_indexing::discovery::discover_workspace;
use ce_indexing::{
    IndexOptions, IndexStats, IndexerV2, SemanticsRegistry, is_default_ignored_dir,
};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_infra::InfraPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_perl::PerlPlatform;
use ce_parser_php::PhpPlatform;
use ce_parser_python::PythonPlatform;
use ce_parser_sdk::ParserRegistry;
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
    parsers.register_platform(&PythonPlatform);
    parsers.register_platform(&PhpPlatform);
    parsers.register_platform(&PerlPlatform);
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
        let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "ce2_t1_iv_{tag}_{}_{}_{}",
            std::process::id(),
            seq,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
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

    fn scan_with_stats(&self, clear: bool) -> (GraphStore, IndexStats) {
        let env = &*ENV;
        let mut opts = IndexOptions::new(&self.root, &self.db);
        opts.clear = clear;
        let stats = IndexerV2::new(&env.parsers, &env.semantics)
            .scan(&opts)
            .unwrap_or_else(|e| panic!("scan failed for {}: {e}", self.root.display()));
        let store = GraphStore::open_read_only(&self.db).expect("open db");
        (store, stats)
    }

    fn scan(&self, clear: bool) -> GraphStore {
        self.scan_with_stats(clear).0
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

fn is_path_ignored_by_defaults(rel_path: &str) -> bool {
    let norm = rel_path.replace('\\', "/");
    let parts: Vec<&str> = norm.split('/').collect();
    // Check directory segments (exclude last segment unless caller checked dir)
    for seg in &parts[..parts.len().saturating_sub(1)] {
        if is_default_ignored_dir(seg) {
            return true;
        }
    }
    false
}

// ============================================================================
// 1. Test_GitIgnoreMatcher_LoadsCodeExplorerIgnore
// ============================================================================

#[test]
fn t1_gitignore_matcher_loads_codeexplorer_ignore() {
    let ws = TempWorkspace::new("ce_ignore");
    ws.write(
        ".ceignore",
        "# Custom ignore\nScripts/vendor/\n*.generated.cs\n",
    );
    ws.write("Scripts/vendor/bundle.js", "export const v = 1;\n");
    ws.write(
        "Foo.generated.cs",
        "public class FooGenerated { public void Run() {} }\n",
    );
    ws.write("Scripts/app.js", "export function runApp() {}\n");
    ws.write("Foo.cs", "public class Foo { public void Bar() {} }\n");

    let env = &*ENV;
    let opts = IndexOptions::new(&ws.root, &ws.db).with_clear(true);
    let disc = discover_workspace(&opts, &env.parsers, None).expect("discover");
    let files: BTreeSet<&str> = disc.files.iter().map(|f| f.rel_path.as_str()).collect();

    assert!(
        !files.contains("Scripts/vendor/bundle.js"),
        "Scripts/vendor/ in .ceignore must be ignored; got {files:?}"
    );
    assert!(
        !disc.folders.iter().any(|d| d == "Scripts/vendor"),
        "Scripts/vendor folder must be ignored; got {:?}",
        disc.folders
    );
    assert!(
        !files.contains("Foo.generated.cs"),
        "*.generated.cs in .ceignore must be ignored; got {files:?}"
    );
    assert!(
        files.contains("Scripts/app.js"),
        "Scripts/app.js must be kept; got {files:?}"
    );
    assert!(files.contains("Foo.cs"), "Foo.cs must be kept; got {files:?}");
}

// ============================================================================
// 2. Test_LibManAndDeclarationFiltering_InLayer1Scan
// ============================================================================

#[test]
fn t1_libman_and_declaration_filtering_in_layer1_scan() {
    let ws = TempWorkspace::new("libman");
    ws.write(
        "libman.json",
        r#"{
  "libraries": [
    {
      "library": "monaco-editor@0.55.1",
      "destination": "Scripts/monaco-editor"
    }
  ]
}"#,
    );
    ws.write(
        "Scripts/monaco-editor/editor.js",
        "function monacoInternal() {}\n",
    );
    ws.write(
        "Scripts/ViewControllers/app.d.ts",
        "declare module 'foo' {}\n",
    );
    ws.write(
        "Scripts/ViewControllers/MyController.js",
        "class MyController {}\n",
    );

    let store = ws.scan(true);
    let paths: BTreeSet<String> = query_strings(&store, "MATCH (f:File) RETURN f.path")
        .into_iter()
        .collect();

    assert!(
        paths.iter().any(|p| p.ends_with("MyController.js")),
        "MyController.js must be indexed; got {paths:?}"
    );
    assert!(
        !paths.iter().any(|p| p.contains("editor.js")),
        "libman destination Scripts/monaco-editor/editor.js must be skipped; got {paths:?}"
    );
    assert!(
        !paths.iter().any(|p| p.contains("app.d.ts")),
        ".d.ts declaration file must be skipped; got {paths:?}"
    );
}

// ============================================================================
// 3. Test_GitIgnoreMatcher_BuiltInSafeDefaults
// ============================================================================

#[test]
fn t1_gitignore_matcher_built_in_safe_defaults() {
    let ws = TempWorkspace::new("safe_defaults");
    ws.write("node_modules/express/index.js", "module.exports = {};\n");
    ws.write("bin/Debug/net10.0/app.js", "console.log(1);\n");
    ws.write("obj/Release/app.cs", "class ObjGen {}\n");
    ws.write(".next/cache/turbopack.js", "export const x = 1;\n");
    ws.write(".turbo/cache.js", "export const t = 1;\n");
    ws.write("dist/bundle.js", "export const d = 1;\n");
    ws.write("src/app.ts", "export function main() {}\n");

    assert!(is_path_ignored_by_defaults("node_modules/express/index.js"));
    assert!(is_path_ignored_by_defaults("bin/Debug/net10.0/app.dll"));
    assert!(is_path_ignored_by_defaults("obj/Release/app.pdb"));
    assert!(is_path_ignored_by_defaults(".next/cache/turbopack.js"));
    assert!(
        is_path_ignored_by_defaults(".turbo/build.log"),
        ".turbo must be in DEFAULT_IGNORE_DIRS"
    );
    assert!(is_path_ignored_by_defaults("dist/bundle.js"));
    assert!(!is_path_ignored_by_defaults("src/app.ts"));

    let env = &*ENV;
    let opts = IndexOptions::new(&ws.root, &ws.db).with_clear(true);
    let disc = discover_workspace(&opts, &env.parsers, None).expect("discover");
    let files: BTreeSet<&str> = disc.files.iter().map(|f| f.rel_path.as_str()).collect();
    assert!(files.contains("src/app.ts"), "src/app.ts must be discovered; got {files:?}");
    assert!(!files.contains("node_modules/express/index.js"));
    assert!(!files.contains("bin/Debug/net10.0/app.js"));
    assert!(!files.contains("obj/Release/app.cs"));
    assert!(!files.contains(".next/cache/turbopack.js"));
    assert!(!files.contains(".turbo/cache.js"), ".turbo/cache.js must be ignored; got {files:?}");
    assert!(!files.contains("dist/bundle.js"));
}

// ============================================================================
// 4. Test_GitIgnoreMatcher_NestedScopedIgnoreFiles
// ============================================================================

#[test]
fn t1_gitignore_matcher_nested_scoped_ignore_files() {
    let ws = TempWorkspace::new("nested_ignore");
    ws.write("services/auth/.gitignore", "local_cache/\n*.tmp.ts\n");
    ws.write("services/auth/local_cache/data.ts", "export const a = 1;\n");
    ws.write("services/auth/test.tmp.ts", "export const b = 2;\n");
    ws.write("services/auth/handler.ts", "export const ok = 1;\n");
    ws.write("services/billing/local_cache/data.ts", "export const c = 3;\n");
    ws.write("root.tmp.ts", "export const d = 4;\n");

    let env = &*ENV;
    let opts = IndexOptions::new(&ws.root, &ws.db).with_clear(true);
    let disc = discover_workspace(&opts, &env.parsers, None).expect("discover");
    let files: BTreeSet<&str> = disc.files.iter().map(|f| f.rel_path.as_str()).collect();

    assert!(!files.contains("services/auth/local_cache/data.ts"));
    assert!(!files.contains("services/auth/test.tmp.ts"));
    assert!(files.contains("services/auth/handler.ts"));
    assert!(files.contains("services/billing/local_cache/data.ts"));
    assert!(files.contains("root.tmp.ts"));
}

// ============================================================================
// 5. Test_GitIgnoreMatcher_NegationPattern_ReincludesDirectoryAndFiles
// ============================================================================

#[test]
fn t1_gitignore_matcher_negation_pattern_reincludes_directory_and_files() {
    let ws = TempWorkspace::new("negation_dir");
    ws.write(".gitignore", "**/lib/\n!packages/ui/src/lib/\n");
    ws.write("packages/ui/src/lib/utils.ts", "export const cn = () => '';\n");
    ws.write("other/package/lib/utils.ts", "export const x = 1;\n");

    let env = &*ENV;
    let opts = IndexOptions::new(&ws.root, &ws.db).with_clear(true);
    let disc = discover_workspace(&opts, &env.parsers, None).expect("discover");
    let files: BTreeSet<&str> = disc.files.iter().map(|f| f.rel_path.as_str()).collect();

    assert!(
        files.contains("packages/ui/src/lib/utils.ts"),
        "negated dir !packages/ui/src/lib/ must keep utils.ts; got {files:?}"
    );
    assert!(
        !files.contains("other/package/lib/utils.ts"),
        "other/package/lib/ must remain ignored; got {files:?}"
    );
}

// ============================================================================
// 6. Test_GitIgnoreMatcher_RuleOrdering_LaterRuleOverridesEarlier
// ============================================================================

#[test]
fn t1_gitignore_matcher_rule_ordering_later_rule_overrides_earlier() {
    let ws = TempWorkspace::new("rule_ordering");
    ws.write(
        ".gitignore",
        "*.tmp.ts\n!important.tmp.ts\n!overridden.ts\noverridden.ts\n",
    );
    ws.write("debug.tmp.ts", "export const d = 1;\n");
    ws.write("important.tmp.ts", "export const imp = 1;\n");
    ws.write("overridden.ts", "export const ov = 1;\n");

    let env = &*ENV;
    let opts = IndexOptions::new(&ws.root, &ws.db).with_clear(true);
    let disc = discover_workspace(&opts, &env.parsers, None).expect("discover");
    let files: BTreeSet<&str> = disc.files.iter().map(|f| f.rel_path.as_str()).collect();

    assert!(!files.contains("debug.tmp.ts"));
    assert!(files.contains("important.tmp.ts"));
    assert!(!files.contains("overridden.ts"));
}

// ============================================================================
// 7. Test_GitIgnoreMatcher_AncestorDirectoryWithDescendantNegation
// ============================================================================

#[test]
fn t1_gitignore_matcher_ancestor_directory_with_descendant_negation() {
    let ws = TempWorkspace::new("ancestor_neg");
    ws.write(".gitignore", "packages/\n!packages/ui/src/lib/\n");
    ws.write("packages/ui/src/lib/utils.ts", "export const u = 1;\n");
    ws.write("packages/other/drop.ts", "export const o = 2;\n");

    let env = &*ENV;
    let opts = IndexOptions::new(&ws.root, &ws.db).with_clear(true);
    let disc = discover_workspace(&opts, &env.parsers, None).expect("discover");
    let files: BTreeSet<&str> = disc.files.iter().map(|f| f.rel_path.as_str()).collect();

    assert!(
        files.contains("packages/ui/src/lib/utils.ts"),
        "ancestor directory with later descendant negation must keep reincluded file; got {files:?}"
    );
    assert!(
        !files.contains("packages/other/drop.ts"),
        "non-negated sibling packages/other/ must stay ignored; got {files:?}"
    );
}

// ============================================================================
// 8. Test_WorkspaceFileFilter_DynamicExclusions_FromConnectedParsers_WithDeduplication
// ============================================================================

#[test]
fn t1_workspace_file_filter_dynamic_exclusions_from_connected_parsers_with_dedup() {
    // 1. Dotnet-only registry
    let mut cs_only = ParserRegistry::new();
    cs_only.register_platform(&DotnetPlatform);
    let cs_dirs: BTreeSet<String> = cs_only
        .all_project_parsers()
        .iter()
        .flat_map(|pp| pp.ignore_dirs().iter().map(|s| s.to_ascii_lowercase()))
        .collect();
    assert!(cs_dirs.contains("bin"));
    assert!(cs_dirs.contains("obj"));
    assert!(!cs_dirs.contains("node_modules"));
    assert!(!cs_dirs.contains("__pycache__"));
    assert!(cs_only.match_manifest_parser("app.csproj").is_some());
    assert!(cs_only.match_manifest_parser("package.json").is_none());

    // 2. TypeScript-only registry
    let mut ts_only = ParserRegistry::new();
    ts_only.register_platform(&JsPlatform);
    let ts_dirs: BTreeSet<String> = ts_only
        .all_project_parsers()
        .iter()
        .flat_map(|pp| pp.ignore_dirs().iter().map(|s| s.to_ascii_lowercase()))
        .collect();
    assert!(ts_dirs.contains("node_modules"));
    assert!(ts_dirs.contains("dist"));
    assert!(!ts_dirs.contains("bin"));
    assert!(!ts_dirs.contains("obj"));
    assert!(ts_only.match_manifest_parser("package.json").is_some());
    assert!(ts_only.match_manifest_parser("app.csproj").is_none());

    // 3. Combined C#, TS, and Python registry with deduplication
    let mut combined = ParserRegistry::new();
    combined.register_platform(&DotnetPlatform);
    combined.register_platform(&JsPlatform);
    combined.register_platform(&PythonPlatform);

    let mut combined_vec: Vec<String> = ce_indexing::options::DEFAULT_IGNORE_DIRS
        .iter()
        .map(|s| s.to_ascii_lowercase())
        .collect();
    for pp in combined.all_project_parsers() {
        for &ig in pp.ignore_dirs() {
            let low = ig.to_ascii_lowercase();
            if !combined_vec.contains(&low) {
                combined_vec.push(low);
            }
        }
    }
    let distinct: BTreeSet<&str> = combined_vec.iter().map(String::as_str).collect();
    assert_eq!(combined_vec.len(), distinct.len());
    for expected in ["bin", "obj", "node_modules", "__pycache__", "venv", ".git"] {
        assert!(
            distinct.contains(expected),
            "missing expected ignore dir `{expected}` in {distinct:?}"
        );
    }
    assert!(combined.match_manifest_parser("app.csproj").is_some());
    assert!(combined.match_manifest_parser("package.json").is_some());
    assert!(combined.match_manifest_parser("requirements.txt").is_some());
    assert!(combined.match_manifest_parser("unknown.txt").is_none());
}

// ============================================================================
// 9. Test_ProjectScopedLayer1Scan_SkipsGitWorktrees_PrunesEmptyFolders_AndDiscoversNestedProjects
// ============================================================================

#[test]
fn t1_project_scoped_layer1_scan_skips_git_worktrees_prunes_empty_folders_and_discovers_nested_projects()
{
    let ws = TempWorkspace::new("proj_scoped");
    // 1. Unowned structural folders outside all projects
    ws.write("docs/perf/lighthouse-report.json", r#"{"score": 99}"#);
    ws.write("docs/perf/notes.md", "# Perf notes\n");

    // 2. Parent project + nested project + unindexed dump/lockfile
    ws.write(
        "vscode-extension/package.json",
        r#"{"name": "my-vscode-ext", "workspaces": ["webview"]}"#,
    );
    ws.write(
        "vscode-extension/src/extension.ts",
        "export function activate() {}\n",
    );
    ws.write(
        "vscode-extension/docs/fixture-dump.json",
        r#"{"items": [1, 2, 3]}"#,
    );
    ws.write("vscode-extension/pnpm-lock.yaml", "lockfileVersion: '9.0'\n");
    ws.write(
        "vscode-extension/webview/package.json",
        r#"{"name": "my-webview", "dependencies": {"react": "^19.0.0"}}"#,
    );
    ws.write(
        "vscode-extension/webview/src/App.tsx",
        "export function App() { return null; }\n",
    );

    // 3. Nested linked Git worktree inside workspace (must be completely skipped)
    ws.write(
        "tmp-sandboxes/0d5542783c1d652905121d814a33609f/.git",
        "gitdir: /repo/.git/worktrees/0d5542783c1d652905121d814a33609f\n",
    );
    ws.write(
        "tmp-sandboxes/0d5542783c1d652905121d814a33609f/package.json",
        r#"{"name": "cloned-worktree"}"#,
    );
    ws.write(
        "tmp-sandboxes/0d5542783c1d652905121d814a33609f/src/ClonedClone.ts",
        "export class ClonedClone {}\n",
    );

    let store = ws.scan(true);
    let projects = query_strings(&store, "MATCH (p:Project) RETURN p.name");
    assert!(
        projects.iter().any(|p| p == "my-vscode-ext" || p == "vscode-extension"),
        "parent project missing; got {projects:?}"
    );
    assert!(
        projects.iter().any(|p| p == "my-webview" || p == "webview"),
        "nested project missing; got {projects:?}"
    );
    assert!(
        !projects
            .iter()
            .any(|p| p.contains("cloned-worktree") || p.contains("0d5542783c1d652905121d814a33609f")),
        "linked git worktree must not become a Project; got {projects:?}"
    );

    let files = query_strings(&store, "MATCH (f:File) RETURN f.path");
    assert!(files.iter().any(|p| p == "vscode-extension/src/extension.ts"));
    assert!(files.iter().any(|p| p == "vscode-extension/webview/src/App.tsx"));
    assert!(!files.iter().any(|p| p.contains("lighthouse-report.json")));
    assert!(!files.iter().any(|p| p.contains("fixture-dump.json")));
    assert!(!files.iter().any(|p| p.contains("pnpm-lock.yaml")));
    assert!(
        !files.iter().any(|p| p.contains("ClonedClone.ts")),
        "ClonedClone.ts inside linked git worktree must be skipped; got {files:?}"
    );

    let folders: BTreeSet<String> = query_strings(&store, "MATCH (fl:Folder) RETURN fl.name")
        .into_iter()
        .collect();
    assert!(!folders.contains("perf"), "empty folder perf should be pruned; got {folders:?}");
    assert!(!folders.contains("docs"), "empty folder docs should be pruned; got {folders:?}");
    assert!(
        !folders.contains("tmp-sandboxes"),
        "worktree parent tmp-sandboxes should be pruned; got {folders:?}"
    );

    // Immediate incremental scan should hit no-op fast path
    let (_store2, stats2) = ws.scan_with_stats(false);
    assert!(
        stats2.was_noop_fast_path,
        "immediate second scan must be a no-op cache hit"
    );
}

// ============================================================================
// 10. Test_GitIgnoreTrieMatcher_100PercentParityWithLegacyMatcher
// ============================================================================

#[test]
fn t1_gitignore_trie_matcher_parity_across_root_and_scoped_rules() {
    let ws = TempWorkspace::new("matcher_parity");
    ws.write(
        ".gitignore",
        "# Root ignore rules
Scripts/vendor/
*.generated.cs
*.log.ts
!important.log.ts
!overridden.ts
overridden.ts
**/lib/
!packages/ui/src/lib/
packages/legacy/
!packages/legacy/keep/
npm-debug.log*
.env.*
build-*/*.tmp.ts
",
    );
    ws.write(
        "services/auth/.gitignore",
        "local_cache/
*.secret.ts
!public.secret.ts
snapshots/*.snap.ts
",
    );

    let cases: &[(&str, bool)] = &[
        ("Scripts/vendor/bundle.js", true),
        ("Scripts/app.js", false),
        ("Foo.generated.cs", true),
        ("Foo.cs", false),
        ("node_modules/express/index.js", true),
        ("bin/Debug/net10.0/app.js", true),
        ("obj/Release/app.cs", true),
        ("dist/bundle.js", true),
        ("src/app.ts", false),
        ("debug.log.ts", true),
        ("important.log.ts", false),
        ("overridden.ts", true),
        ("packages/ui/src/lib/utils.ts", false),
        ("other/package/lib/utils.ts", true),
        ("npm-debug.log.ts", true),
        (".env.local", true),
        ("build-prod/out.tmp.ts", true),
        ("services/auth/local_cache/data.ts", true),
        ("services/billing/local_cache/data.ts", false),
        ("services/auth/db.secret.ts", true),
        ("services/auth/public.secret.ts", false),
        ("services/auth/snapshots/login.snap.ts", true),
        ("services/billing/snapshots/login.snap.ts", false),
    ];

    for &(rel, _) in cases {
        ws.write(rel, "// fixture\n");
    }

    let env = &*ENV;
    let opts = IndexOptions::new(&ws.root, &ws.db).with_clear(true);
    let disc = discover_workspace(&opts, &env.parsers, None).expect("discover");
    let kept: BTreeSet<&str> = disc.files.iter().map(|f| f.rel_path.as_str()).collect();

    for &(rel, expect_ignored) in cases {
        assert_eq!(
            !kept.contains(rel),
            expect_ignored,
            "discover_workspace ignore mismatch for `{rel}`; kept={kept:?}"
        );
    }
}

// ============================================================================
// 11. Benchmark_GitIgnoreTrieMatcher_Vs_LegacyRegexMatcher_On700Projects44kFiles
// ============================================================================

#[test]
fn t1_gitignore_scale_correctness_across_700_projects() {
    let ws = TempWorkspace::new("scale_700");
    ws.write(
        ".gitignore",
        "*.log.ts\n*.tmp.ts\n*.generated.cs\nnpm-debug.log*\n.env.*\ncoverage/\n.cache/\ndocs/internal/drafts/\nscripts/local/tmp/\n!scripts/local/tmp/keep.sh\n",
    );
    for p in 0..100usize {
        ws.write(
            &format!("repos/project-{p:03}/.gitignore"),
            "dist/\nbuild/\nout/\n*.snap.ts\nsrc/generated/\n!src/generated/schema.ts\ntest-results/\n",
        );
    }

    let mut expected_kept = BTreeSet::new();
    let mut expected_ignored = BTreeSet::new();
    for p in 0..700usize {
        let keep_src = format!("repos/project-{p:03}/src/service.ts");
        let ign_gen = format!("repos/project-{p:03}/src/Client.generated.cs");
        let ign_log = format!("repos/project-{p:03}/logs/server.log.ts");
        let ign_env = format!("repos/project-{p:03}/.env.development");
        ws.write(&keep_src, "export const s = 1;\n");
        ws.write(&ign_gen, "class C {}\n");
        ws.write(&ign_log, "export const l = 1;\n");
        ws.write(&ign_env, "KEY=1\n");
        expected_kept.insert(keep_src);
        expected_ignored.insert(ign_gen);
        expected_ignored.insert(ign_log);
        expected_ignored.insert(ign_env);

        if p < 100 {
            let ign_snap = format!("repos/project-{p:03}/tests/view.snap.ts");
            let keep_schema = format!("repos/project-{p:03}/src/generated/schema.ts");
            ws.write(&ign_snap, "export const snap = 1;\n");
            ws.write(&keep_schema, "export const schema = 1;\n");
            expected_ignored.insert(ign_snap);
            expected_kept.insert(keep_schema);
        }
    }

    let env = &*ENV;
    let opts = IndexOptions::new(&ws.root, &ws.db).with_clear(true);
    let disc = discover_workspace(&opts, &env.parsers, None).expect("discover");
    let kept: BTreeSet<&str> = disc.files.iter().map(|f| f.rel_path.as_str()).collect();

    for k in &expected_kept {
        assert!(kept.contains(k.as_str()), "expected kept file missing: {k}");
    }
    for ig in &expected_ignored {
        assert!(!kept.contains(ig.as_str()), "expected ignored file present: {ig}");
    }
}

// ============================================================================
// 12. Test_MultiRepoContainerWithLooseScripts_PreservesAllChildRepoSourceFilesAndFunctions
// ============================================================================

#[test]
fn t1_multi_repo_container_with_loose_scripts_preserves_child_repo_files_and_functions() {
    let ws = TempWorkspace::new("ats_multirepo");
    ws.write("clone-all.sh", "#!/usr/bin/env bash\necho clone\n");
    ws.write("sync-repos.py", "def sync_all():\n    pass\n");
    ws.write(
        "global-schema.sql",
        "CREATE TABLE accounts (id INT PRIMARY KEY);\n",
    );

    // Repo 1: Manifestless PHP repository
    ws.write(
        "ats-billing-php/.git/config",
        "[remote \"origin\"]\n\turl = git@example.com:ats/billing-php.git\n",
    );
    ws.write("ats-billing-php/Dockerfile", "FROM php:8.2-apache\n");
    ws.write(
        "ats-billing-php/public/index.php",
        "<?php\nfunction bootstrapBilling() { return true; }\n",
    );
    ws.write(
        "ats-billing-php/application/configs/application.ini",
        "[production]\ndb.host = \"localhost\"\n",
    );
    ws.write(
        "ats-billing-php/library/InvoiceProcessor.php",
        "<?php\nclass InvoiceProcessor { public function chargeCustomer() {} }\n",
    );

    // Repo 2: Manifestless Perl repository
    ws.write(
        "ats-domain-perl/.git/config",
        "[remote \"origin\"]\n\turl = git@example.com:ats/domain-perl.git\n",
    );
    ws.write("ats-domain-perl/Dockerfile", "FROM perl:5.38\n");
    ws.write(
        "ats-domain-perl/lib/ATS/Registrar.pm",
        "package ATS::Registrar;\nsub register_domain { return 1; }\n1;\n",
    );
    ws.write(
        "ats-domain-perl/scripts/sync.pl",
        "#!/usr/bin/perl\nsub run_sync { return 1; }\n",
    );

    // Repo 3: Explicit manifest TypeScript repository
    ws.write(
        "ats-portal-ui/.git/config",
        "[remote \"origin\"]\n\turl = git@example.com:ats/portal-ui.git\n",
    );
    ws.write(
        "ats-portal-ui/package.json",
        r#"{"name": "@ats/portal-ui", "version": "1.0.0"}"#,
    );
    ws.write(
        "ats-portal-ui/src/PortalApp.ts",
        "export function renderPortal(): string { return 'ok'; }\n",
    );

    let store = ws.scan(true);
    let files: BTreeSet<String> = query_strings(&store, "MATCH (f:File) RETURN f.path")
        .into_iter()
        .collect();
    for expected in [
        "ats-billing-php/public/index.php",
        "ats-billing-php/application/configs/application.ini",
        "ats-billing-php/library/InvoiceProcessor.php",
        "ats-domain-perl/lib/ATS/Registrar.pm",
        "ats-domain-perl/scripts/sync.pl",
        "ats-portal-ui/src/PortalApp.ts",
        "global-schema.sql",
    ] {
        assert!(
            files.contains(expected),
            "expected child repo / contract file `{expected}` in {files:?}"
        );
    }

    let funcs: BTreeSet<String> = query_strings(&store, "MATCH (fn:Function) RETURN fn.name")
        .into_iter()
        .collect();
    for expected_fn in [
        "bootstrapBilling",
        "chargeCustomer",
        "register_domain",
        "renderPortal",
    ] {
        assert!(
            funcs.contains(expected_fn),
            "expected function `{expected_fn}` in {funcs:?}"
        );
    }
}

// ============================================================================
// 13. Test_Layer1DoesNotReadSourceFilesUpfront_AndLayer3PrunesMinifiedBundlesOnDemand
// ============================================================================

#[test]
fn t1_layer1_does_not_read_source_files_upfront_and_layer3_prunes_minified_bundles() {
    let ws = TempWorkspace::new("lazy_l3");
    ws.write(
        "package.json",
        r#"{"name": "lazy-stream-app", "version": "1.0.0"}"#,
    );
    ws.write(
        "src/app.ts",
        "export function runApp(): number {\n  return 42;\n}\n",
    );
    ws.write(
        "src/webpack-chunk.js",
        "(function(modules){function __webpack_require__(id){return modules[id];}})([]);",
    );

    // 1. Phase 0 discovery must NOT hash/preload source contents upfront
    let env = &*ENV;
    let opts = IndexOptions::new(&ws.root, &ws.db).with_clear(true);
    let disc = discover_workspace(&opts, &env.parsers, None).expect("discover");
    let app_df = disc
        .files
        .iter()
        .find(|f| f.rel_path == "src/app.ts")
        .expect("src/app.ts discovered");
    assert!(
        app_df.cached_hash.is_none(),
        "Phase 0 discovery must not read/hash source files upfront"
    );
    assert!(
        disc.files
            .iter()
            .any(|f| f.is_manifest && f.rel_path == "package.json"),
        "package.json must be flagged as manifest in Phase 0"
    );

    // 2. Full pipeline streams project files in Layer 3, computes loc & hashes, and prunes minified bundles
    let store = ws.scan(true);
    let files: BTreeSet<String> = query_strings(&store, "MATCH (f:File) RETURN f.path")
        .into_iter()
        .collect();
    assert!(files.contains("src/app.ts"));
    assert!(
        !files.contains("src/webpack-chunk.js"),
        "minified webpack bundle must be pruned from File nodes; got {files:?}"
    );

    let funcs: BTreeSet<String> = query_strings(&store, "MATCH (fn:Function) RETURN fn.name")
        .into_iter()
        .collect();
    assert!(funcs.contains("runApp"), "runApp missing; got {funcs:?}");

    let (_store2, stats2) = ws.scan_with_stats(false);
    assert!(
        stats2.was_noop_fast_path,
        "subsequent incremental scan must track both parsed and content-skipped files with 0 changes"
    );
}
