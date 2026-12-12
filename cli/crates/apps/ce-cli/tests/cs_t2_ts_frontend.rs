//! Ported from `TypeScriptFrontendFrameworkTests.cs` (all 9 behavioral tests).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_common::CommonPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_js::files::typescript::TypeScriptParser;
use ce_parser_sdk::{FileParser, ParseContext as SdkParseContext, ParserRegistry};
use ce_storage::GraphStore;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&CommonPlatform);
    parsers.register_platform(&JsPlatform);
    let semantics = SemanticsRegistry::with_all_platforms();
    SharedEnv { parsers, semantics }
});

struct TempWorkspace {
    root: PathBuf,
    db: PathBuf,
}

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "ce2_t2_ts_fe_{tag}_{}_{}",
            std::process::id(),
            seq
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

fn query_rows(store: &GraphStore, cypher: &str) -> Vec<Vec<serde_json::Value>> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
}

fn query_strings(store: &GraphStore, cypher: &str) -> Vec<String> {
    query_rows(store, cypher)
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect()
}

fn query_pairs(store: &GraphStore, cypher: &str) -> Vec<(String, String)> {
    query_rows(store, cypher)
        .iter()
        .map(|r| (str_cell(&r[0]), str_cell(&r[1])))
        .collect()
}

#[test]
fn test_react_root_mount_and_lazy_import() {
    let ws = TempWorkspace::new("react_root");
    ws.write(
        "package.json",
        r#"{"name": "react-web", "dependencies": {"react": "^18.0.0", "react-dom": "^18.0.0"}}"#,
    );
    ws.write("UserModal.tsx", "export function UserModal() { return null; }\n");
    ws.write(
        "index.tsx",
        r#"
import React, { lazy } from 'react';
import { createRoot } from 'react-dom/client';

const UserModal = lazy(() => import('./UserModal'));

function App() {
  return null;
}

const container = { id: 'root' };
const root = createRoot(container as any);
root.render(React.createElement(App, null));
"#,
    );

    let store = ws.scan();
    let eps = query_pairs(
        &store,
        "MATCH (ep:EntryPoint) RETURN ep.name, coalesce(ep.kind, '')",
    );
    assert!(
        eps.iter().any(|(n, kind)| n == "Root" && kind == "react_root"),
        "expected React Root EntryPoint; got {eps:?}"
    );

    let ep_targets = query_strings(
        &store,
        "MATCH (ep:EntryPoint {name: 'Root'})-[:DEPENDS_ON|IMPLEMENTED_BY|TRIGGERS|CALLS|USES_TYPE]->(t) RETURN t.name",
    );
    assert!(
        ep_targets.iter().any(|t| t == "App"),
        "expected React:Root EntryPoint to reference App; got {ep_targets:?}"
    );

    let file_deps = query_pairs(
        &store,
        "MATCH (a:File)-[:DEPENDS_ON]->(b:File) RETURN a.path, b.path",
    );
    assert!(
        file_deps
            .iter()
            .any(|(a, b)| a.ends_with("index.tsx") && b.ends_with("UserModal.tsx")),
        "expected lazy import DEPENDS_ON ./UserModal; got {file_deps:?}"
    );
}

#[test]
fn test_jsx_component_calls_extracted() {
    let ws = TempWorkspace::new("jsx_calls");
    ws.write(
        "package.json",
        r#"{"name": "react-jsx", "dependencies": {"react": "^18.0.0"}}"#,
    );
    ws.write("Toolbar.tsx", "export function Toolbar() { return null; }\n");
    ws.write(
        "App.tsx",
        r#"
import React from 'react';
import { Toolbar } from './Toolbar';
export function App() {
  return (
    <div>
      <Toolbar />
    </div>
  );
}
"#,
    );

    let store = ws.scan();
    let fn_calls = query_pairs(
        &store,
        "MATCH (f:Function {name: 'App'})-[r:CALLS|RENDERS]->(t) RETURN type(r), t.name",
    );
    assert!(
        fn_calls.iter().any(|(_, t)| t == "Toolbar"),
        "expected App Function to reference Toolbar via CALLS or RENDERS; got {fn_calls:?}"
    );
}

#[test]
fn test_vue_create_app_mount_and_async_component() {
    let ws = TempWorkspace::new("vue_root");
    ws.write(
        "package.json",
        r#"{"name": "vue-web", "dependencies": {"vue": "^3.4.0"}}"#,
    );
    ws.write("UserProfile.ts", "export default { template: '<div>Profile</div>' };\n");
    ws.write(
        "main.ts",
        r#"
import { createApp, defineAsyncComponent } from 'vue';

const UserProfile = defineAsyncComponent(() => import('./UserProfile'));

const App = {
  template: '<h1>Hello Vue</h1>'
};

createApp(App).mount('#app');
"#,
    );

    let store = ws.scan();
    let eps = query_pairs(
        &store,
        "MATCH (ep:EntryPoint) RETURN ep.name, coalesce(ep.kind, '')",
    );
    assert!(
        eps.iter().any(|(n, kind)| n == "Root" && kind == "vue_root"),
        "expected Vue Root EntryPoint; got {eps:?}"
    );

    let ep_targets = query_strings(
        &store,
        "MATCH (ep:EntryPoint {name: 'Root'})-[:DEPENDS_ON|IMPLEMENTED_BY|TRIGGERS|CALLS|USES_TYPE]->(t) RETURN t.name",
    );
    assert!(
        ep_targets.iter().any(|t| t == "App"),
        "expected Vue:Root EntryPoint to depend on App; got {ep_targets:?}"
    );

    let file_deps = query_pairs(
        &store,
        "MATCH (a:File)-[:DEPENDS_ON]->(b:File) RETURN a.path, b.path",
    );
    assert!(
        file_deps
            .iter()
            .any(|(a, b)| a.ends_with("main.ts") && b.ends_with("UserProfile.ts")),
        "expected defineAsyncComponent DEPENDS_ON ./UserProfile; got {file_deps:?}"
    );
}

#[test]
fn test_angular_bootstrap_application_and_component_decorator() {
    let ws = TempWorkspace::new("angular_bootstrap");
    ws.write(
        "package.json",
        r#"{"name": "ng-web", "dependencies": {"@angular/core": "^18.0.0"}}"#,
    );
    ws.write("app.component.html", "<div>App</div>\n");
    ws.write(
        "main.ts",
        r#"
import { Component, bootstrapApplication } from '@angular/core';

@Component({
  selector: 'app-root',
  templateUrl: './app.component.html'
})
export class AppComponent {}

bootstrapApplication(AppComponent);
"#,
    );

    let store = ws.scan();
    let eps = query_pairs(
        &store,
        "MATCH (ep:EntryPoint) RETURN ep.name, coalesce(ep.kind, '')",
    );
    assert!(
        eps.iter().any(|(n, kind)| n == "Bootstrap" && kind == "angular_bootstrap"),
        "expected Angular Bootstrap EntryPoint; got {eps:?}"
    );

    let ep_targets = query_strings(
        &store,
        "MATCH (ep:EntryPoint {name: 'Bootstrap'})-[:DEPENDS_ON|IMPLEMENTED_BY|TRIGGERS|CALLS|USES_TYPE]->(t) RETURN t.name",
    );
    assert!(
        ep_targets.iter().any(|t| t == "AppComponent"),
        "expected Angular:Bootstrap EntryPoint to depend on AppComponent; got {ep_targets:?}"
    );

    let comp_deps = query_strings(
        &store,
        "MATCH (t:Type {name: 'AppComponent'})-[:DEPENDS_ON]->(f) RETURN coalesce(f.path, f.name)",
    );
    assert!(
        comp_deps.iter().any(|p| p.ends_with("app.component.html")),
        "expected AppComponent Type DEPENDS_ON ./app.component.html; got {comp_deps:?}"
    );
}

#[test]
fn test_svelte_mount_and_new() {
    let ws = TempWorkspace::new("svelte_mount");
    ws.write(
        "package.json",
        r#"{"name": "svelte-web", "dependencies": {"svelte": "^5.0.0"}}"#,
    );
    ws.write(
        "main.ts",
        r#"
import { mount } from 'svelte';

class AppRoot {}

mount(AppRoot, {
  target: '#app'
});
"#,
    );

    let store = ws.scan();
    let eps = query_pairs(
        &store,
        "MATCH (ep:EntryPoint) RETURN ep.name, coalesce(ep.entrypoint_kind, '')",
    );
    assert!(
        eps.iter().any(|(n, _)| n == "Mount"),
        "expected Svelte Mount EntryPoint; got {eps:?}"
    );

    let ep_targets = query_strings(
        &store,
        "MATCH (ep:EntryPoint {name: 'Mount'})-[:DEPENDS_ON|IMPLEMENTED_BY|TRIGGERS|CALLS|USES_TYPE]->(t) RETURN t.name",
    );
    assert!(
        ep_targets.iter().any(|t| t == "AppRoot"),
        "expected Svelte:Mount EntryPoint to depend on AppRoot; got {ep_targets:?}"
    );
}

#[test]
fn test_vite_define_config() {
    let ws = TempWorkspace::new("vite_config");
    ws.write(
        "package.json",
        r#"{"name": "vite-app", "devDependencies": {"vite": "^5.0.0"}}"#,
    );
    ws.write(
        "vite.config.ts",
        r#"
import { defineConfig } from 'vite';

function reactPlugin() { return {}; }
function vuePlugin() { return {}; }

export default defineConfig({
  plugins: [reactPlugin(), vuePlugin()]
});
"#,
    );

    let store = ws.scan();
    let eps = query_pairs(
        &store,
        "MATCH (ep:EntryPoint) RETURN ep.name, coalesce(ep.entrypoint_kind, '')",
    );
    assert!(
        eps.iter().any(|(n, _)| n == "Config"),
        "expected Vite Config EntryPoint; got {eps:?}"
    );

    let ep_targets = query_strings(
        &store,
        "MATCH (ep:EntryPoint {name: 'Config'})-[:DEPENDS_ON|IMPLEMENTED_BY|TRIGGERS|CALLS|USES_TYPE]->(t) RETURN t.name",
    );
    assert!(
        ep_targets.iter().any(|t| t == "reactPlugin")
            && ep_targets.iter().any(|t| t == "vuePlugin"),
        "expected Vite:Config EntryPoint to depend on reactPlugin & vuePlugin; got {ep_targets:?}"
    );
}

#[test]
fn test_angular_route_data_services_extracted_as_external_service() {
    let ws = TempWorkspace::new("ng_route_data_services");
    ws.write(
        "package.json",
        r#"{"name": "fe", "dependencies": {"@angular/core": "^18.0.0", "@angular/router": "^18.0.0"}}"#,
    );
    ws.write(
        "src/environments/environment.ts",
        r#"
export const environment = {
  bff_service: '/bff_service',
  domain_service: '/domain_service'
};
"#,
    );
    ws.write(
        "src/app/routing.module.ts",
        r#"
import { Routes } from '@angular/router';
import { environment } from '../environments/environment';

const routes: Routes = [
  {
    path: 'custom',
    data: {
      services: [
        environment.bff_service,
        environment.domain_service
      ]
    }
  }
];
"#,
    );

    let store = ws.scan();
    let svcs = query_pairs(
        &store,
        "MATCH (es:ExternalService) RETURN lower(coalesce(es.name, '')), lower(coalesce(es.target, ''))",
    );
    assert!(
        svcs.iter().any(|(n, t)| n.contains("bff_service") || t.contains("bff_service")),
        "expected ExternalService for bff_service; got {svcs:?}"
    );
    assert!(
        svcs.iter().any(|(n, t)| n.contains("domain_service") || t.contains("domain_service")),
        "expected ExternalService for domain_service; got {svcs:?}"
    );
}

#[test]
fn vscode_webview_instantiation_emits_instantiates_reference() {
    let ws = TempWorkspace::new("vscode_webview");
    ws.write(
        "package.json",
        r#"{"name": "ce-vscode-ext", "dependencies": {"vscode": "^1.85.0"}}"#,
    );
    ws.write("media/webview.js", "console.log('webview');\n");
    ws.write(
        "graphPanel.ts",
        r#"
import * as vscode from 'vscode';

export class GraphPanel {
    private updateHtml(webview: vscode.Webview, extensionUri: vscode.Uri) {
        const scriptUri = webview.asWebviewUri(
            vscode.Uri.joinPath(extensionUri, 'media', 'webview.js')
        );
    }
}
"#,
    );

    let store = ws.scan();
    let insts = query_pairs(
        &store,
        "MATCH (src)-[:INSTANTIATES]->(dst) RETURN src.name, coalesce(dst.path, dst.name)",
    );
    assert!(
        insts.iter().any(|(_, d)| d.contains("media/webview.js") || d.ends_with("webview.js")),
        "expected INSTANTIATES edge to media/webview.js; got {insts:?}"
    );
}

#[test]
fn tsx_jsx_attribute_with_url_query_params_parses_cleanly_without_syntax_errors() {
    let code = r#"
import React from 'react';

export const MyComponent = () => (
    <div>
        <a href="https://example.com/api?utm_source=nx-project&sub_confirmation=1">Link 1</a>
        <iframe src="./iframe.html?id=landing-pages-header--desktop&viewMode=story" />
    </div>
);
"#;

    let (_arena, _) = TypeScriptParser
        .parse_to_uast(&SdkParseContext::new("component.tsx", code))
        .expect("parse component.tsx");

    let ws = TempWorkspace::new("tsx_query_params");
    ws.write("package.json", r#"{"name": "tsx-app", "dependencies": {"react": "^18.0.0"}}"#);
    ws.write("component.tsx", code);
    let store = ws.scan();
    let issues = query_strings(&store, "MATCH (i:ScanIssue) RETURN i.message");
    assert!(
        issues.is_empty(),
        "expected zero ScanIssue diagnostics on TSX attribute query params; got {issues:?}"
    );
}
