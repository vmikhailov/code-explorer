//! Pure UAST `package.json` & `pnpm-workspace.yaml` manifest parser (zero `std::fs`).

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser, line_span};
use ce_uast::{
    DependencyScope, FileEntryKind, NodeId, NodePayload, NodeRange, ProjectRefKind,
    ProjectRoleHint, SourceSlice, TextSpan, UastArena,
};
use serde_json::Value;

use crate::files;

pub const ID: ParserId = ParserId("js.package_json");

pub const JS_PREFERRED_PARSERS: &[ParserId] = &[
    files::typescript::ID,
    files::sfc::ID,
    files::templates::ID,
    ce_parser_common::json::ID,
    ce_parser_common::yaml::ID,
    ce_parser_common::toml::ID,
    ce_parser_common::sql::ID,
    ce_parser_common::markdown::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct PackageJsonParser;

impl ProjectParser for PackageJsonParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "js"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["package.json", "pnpm-workspace.yaml"]
    }

    fn is_aggregator_manifest(&self, file_name: &str) -> bool {
        file_name.eq_ignore_ascii_case("pnpm-workspace.yaml")
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        low == "package.json"
            || low == "pnpm-workspace.yaml"
            || low == "nx.json"
            || low == "turbo.json"
            || low == "lerna.json"
            || low == "angular.json"
            || low.starts_with("vite.config.")
            || low.starts_with("next.config.")
            || low.starts_with("nuxt.config.")
            || low.starts_with("svelte.config.")
            || low.starts_with("astro.config.")
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &[
            "node_modules",
            "dist",
            "build",
            ".next",
            ".nuxt",
            ".svelte-kit",
            ".astro",
            ".turbo",
            "coverage",
        ]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        JS_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        if ctx.file_name().eq_ignore_ascii_case("pnpm-workspace.yaml") {
            return parse_pnpm_workspace(ctx);
        }
        parse_package_json_manifest(ctx)
    }
}

fn parse_pnpm_workspace(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity(32);
    let mut member_ids = Vec::new();
    let mut in_packages = false;

    let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
    for (line_idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let trimmed = raw_line.trim();
        let abs_start = line_start + (raw_line.len() - raw_line.trim_start().len());
        let sp = line_span(abs_start, abs_start + trimmed.len(), line_idx as u32);

        if !trimmed.is_empty() && !trimmed.starts_with('#') {
            let indent = raw_line.len() - raw_line.trim_start().len();
            if indent == 0 {
                in_packages = trimmed.starts_with("packages:");
            } else if in_packages
                && let Some(item) = trimmed.strip_prefix('-')
            {
                let glob = item
                    .split('#')
                    .next()
                    .unwrap_or(item)
                    .trim()
                    .trim_matches(['"', '\'']);
                if !glob.is_empty() && !glob.starts_with('!') {
                    let target_path = arena.intern_str(glob);
                    member_ids.push(arena.alloc(
                        sp,
                        NodePayload::ProjectReference {
                            target_path,
                            alias: SourceSlice::EMPTY,
                            kind: ProjectRefKind::WorkspaceGlob,
                        },
                    ));
                }
            }
        }
        line_start += raw_line.len();
    }

    let doc_span = doc_span_for(source);
    let name = arena.intern_str(dir_name_or_default(ctx.file_path, "pnpm-workspace"));
    let eco = arena.intern_str("js");
    let members = arena.push_children(&member_ids);
    let ws = arena.alloc(
        doc_span,
        NodePayload::WorkspaceDeclaration {
            name,
            ecosystem: eco,
            members,
            dependencies: NodeRange::EMPTY,
            properties: NodeRange::EMPTY,
        },
    );
    let children = arena.push_children(&[ws]);
    let doc = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    Ok((arena, doc))
}

fn parse_package_json_manifest(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
    let doc_span = doc_span_for(source);

    let val: Value = serde_json::from_str(source).unwrap_or(Value::Null);
    let Some(obj) = val.as_object() else {
        let doc = arena.alloc(
            doc_span,
            NodePayload::Document {
                children: NodeRange::EMPTY,
            },
        );
        arena.root = Some(doc);
        return Ok((arena, doc));
    };

    // Skip secondary-entrypoint / marker-only `package.json` files (e.g. Angular `ng-packagr`
    // `{ "ngPackage": { "lib": { "entryFile": "public-api.ts" } } }`, `{ "type": "module" }`,
    // `{ "sideEffects": false }`) that carry neither package identity nor dependencies/scripts.
    let has_identity = obj
        .get("name")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());
    let has_pkg_surface = obj.contains_key("dependencies")
        || obj.contains_key("devDependencies")
        || obj.contains_key("peerDependencies")
        || obj.contains_key("scripts")
        || obj.contains_key("workspaces")
        || obj.contains_key("bin")
        || obj.contains_key("main");
    if (!has_identity && !has_pkg_surface) || (obj.contains_key("ngPackage") && !has_identity) {
        let doc = arena.alloc(
            doc_span,
            NodePayload::Document {
                children: NodeRange::EMPTY,
            },
        );
        arena.root = Some(doc);
        return Ok((arena, doc));
    }

    let raw_name = obj
        .get("name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let unscoped_name = raw_name.map(|n| {
        if let Some(rest) = n.strip_prefix('@')
            && let Some((_, pkg)) = rest.split_once('/')
        {
            let trimmed = pkg.trim();
            if !trimmed.is_empty() {
                return trimmed;
            }
        }
        n
    });
    let proj_name = unscoped_name.unwrap_or_else(|| dir_name_or_default(ctx.file_path, "js-project"));

    let mut deps = Vec::new();
    let mut proj_refs = Vec::new();
    let mut props = Vec::new();
    let mut entries = Vec::new();

    for (section, scope) in [
        ("dependencies", DependencyScope::Runtime),
        ("devDependencies", DependencyScope::Dev),
        ("peerDependencies", DependencyScope::Peer),
        ("optionalDependencies", DependencyScope::Optional),
    ] {
        if let Some(map) = obj.get(section).and_then(|v| v.as_object()) {
            for (dep_name, dep_ver) in map {
                let ver_str = dep_ver.as_str().map(str::trim).unwrap_or("");
                let is_ws = ver_str.starts_with("workspace:");
                if let Some(rel_target) = ver_str
                    .strip_prefix("file:")
                    .or_else(|| ver_str.strip_prefix("link:"))
                {
                    let tp = arena.intern_str(rel_target.trim());
                    let al = arena.intern_str(dep_name);
                    proj_refs.push(arena.alloc(
                        doc_span,
                        NodePayload::ProjectReference {
                            target_path: tp,
                            alias: al,
                            kind: ProjectRefKind::ProjectRef,
                        },
                    ));
                }
                let n = arena.intern_str(dep_name);
                let v = if ver_str.is_empty() {
                    SourceSlice::EMPTY
                } else {
                    arena.intern_str(ver_str)
                };
                deps.push(arena.alloc(
                    doc_span,
                    NodePayload::PackageDependency {
                        name: n,
                        version: v,
                        scope,
                        is_workspace_inherited: is_ws,
                    },
                ));
            }
        }
    }

    for key in ["version", "type", "main", "module", "types", "typings", "publisher"] {
        if let Some(v) = obj
            .get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let k = arena.intern_str(key);
            let val_s = arena.intern_str(v);
            props.push(arena.alloc(
                doc_span,
                NodePayload::BuildProperty {
                    key: k,
                    value: val_s,
                },
            ));
            if matches!(key, "main" | "module") {
                entries.push(arena.alloc(
                    doc_span,
                    NodePayload::FileEntry {
                        path: val_s,
                        kind: FileEntryKind::Source,
                    },
                ));
            }
        }
    }

    if obj
        .get("engines")
        .and_then(|e| e.as_object())
        .is_some_and(|e| e.contains_key("vscode"))
    {
        let k = arena.intern_str("is_vscode_extension");
        let v = arena.intern_str("true");
        props.push(arena.alloc(doc_span, NodePayload::BuildProperty { key: k, value: v }));
    }

    if let Some(bin_val) = obj.get("bin") {
        match bin_val {
            Value::String(s) => {
                let target = s.trim();
                if !target.is_empty() {
                    let k = arena.intern_str("bin");
                    let v = arena.intern_str(target);
                    props.push(arena.alloc(doc_span, NodePayload::BuildProperty { key: k, value: v }));
                    entries.push(arena.alloc(
                        doc_span,
                        NodePayload::FileEntry {
                            path: v,
                            kind: FileEntryKind::Source,
                        },
                    ));
                }
            }
            Value::Object(map) => {
                for (bin_name, bin_target) in map {
                    if let Some(target) = bin_target.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        let k = arena.intern_str(&format!("bin:{bin_name}"));
                        let v = arena.intern_str(target);
                        props.push(arena.alloc(doc_span, NodePayload::BuildProperty { key: k, value: v }));
                        entries.push(arena.alloc(
                            doc_span,
                            NodePayload::FileEntry {
                                path: v,
                                kind: FileEntryKind::Source,
                            },
                        ));
                    }
                }
            }
            _ => {}
        }
    }

    if let Some(scripts) = obj.get("scripts").and_then(|v| v.as_object()) {
        for (sname, cmd) in scripts {
            if let Some(cmd_str) = cmd.as_str() {
                let k = arena.intern_str(&format!("script:{sname}"));
                let v = arena.intern_str(cmd_str.trim());
                props.push(arena.alloc(doc_span, NodePayload::BuildProperty { key: k, value: v }));
            }
        }
    }

    let (role_hint, is_test) = classify_package_json_role(proj_name, ctx.file_path, &val);
    let has_ts = has_dep(&val, "typescript")
        || obj.contains_key("types")
        || obj.contains_key("typings");
    let ptype = if has_ts { "typescript" } else { "javascript" };

    let eco = arena.intern_str("js");
    let name_slice = arena.intern_str(proj_name);
    let pkg_slice = arena.intern_str(raw_name.unwrap_or(proj_name));
    let ptype_slice = arena.intern_str(ptype);

    let dep_range = arena.push_children(&deps);
    let ref_range = arena.push_children(&proj_refs);
    let prop_range = arena.push_children(&props);
    let entry_range = arena.push_children(&entries);

    let mut top_nodes = Vec::with_capacity(2);
    top_nodes.push(arena.alloc(
        doc_span,
        NodePayload::ProjectDeclaration {
            name: name_slice,
            package_name: pkg_slice,
            ecosystem: eco,
            project_type: ptype_slice,
            role_hint,
            is_test,
            dependencies: dep_range,
            project_refs: ref_range,
            properties: prop_range,
            entries: entry_range,
        },
    ));

    // If `workspaces` is declared, also emit a WorkspaceDeclaration with WorkspaceGlob members.
    let ws_globs = extract_workspace_globs(&val);
    if !ws_globs.is_empty() {
        let mut ws_members = Vec::with_capacity(ws_globs.len());
        for g in ws_globs {
            let tp = arena.intern_str(g);
            ws_members.push(arena.alloc(
                doc_span,
                NodePayload::ProjectReference {
                    target_path: tp,
                    alias: SourceSlice::EMPTY,
                    kind: ProjectRefKind::WorkspaceGlob,
                },
            ));
        }
        let members = arena.push_children(&ws_members);
        top_nodes.push(arena.alloc(
            doc_span,
            NodePayload::WorkspaceDeclaration {
                name: name_slice,
                ecosystem: eco,
                members,
                dependencies: NodeRange::EMPTY,
                properties: NodeRange::EMPTY,
            },
        ));
    }

    let children = arena.push_children(&top_nodes);
    let doc = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    Ok((arena, doc))
}

fn extract_workspace_globs(val: &Value) -> Vec<&str> {
    let arr = val
        .get("workspaces")
        .and_then(|w| w.as_array().or_else(|| w.get("packages").and_then(|p| p.as_array())));
    let Some(items) = arr else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|v| v.as_str().map(str::trim))
        .filter(|s| !s.is_empty() && !s.starts_with('!'))
        .collect()
}

fn has_dep(val: &Value, name: &str) -> bool {
    ["dependencies", "devDependencies", "peerDependencies"]
        .iter()
        .any(|sec| {
            val.get(*sec)
                .and_then(|d| d.as_object())
                .is_some_and(|m| m.contains_key(name))
        })
}

fn has_any_dep(val: &Value, sections: &[&str], deps: &[&str]) -> bool {
    sections.iter().any(|sec| {
        val.get(*sec)
            .and_then(|d| d.as_object())
            .is_some_and(|m| deps.iter().any(|d| m.contains_key(*d)))
    })
}

fn classify_package_json_role(name: &str, file_path: &str, val: &Value) -> (ProjectRoleHint, bool) {
    // True mounted frontend app runtimes — intentionally excludes bare `"react"` and `"vite"`,
    // which UI component libraries and monorepo roots commonly declare.
    const FRONTEND_APP_DEPS: &[&str] = &[
        "react-dom",
        "vue",
        "@angular/core",
        "@angular/platform-browser",
        "svelte",
        "solid-js",
        "next",
        "nuxt",
        "astro",
        "electron",
        "react-native",
        "expo",
    ];
    const FRONTEND_BUNDLER_DEPS: &[&str] = &["vite"];
    const WEB_DEPS: &[&str] = &[
        "@nestjs/core",
        "@nestjs/common",
        "express",
        "fastify",
        "koa",
        "hono",
        "@hapi/hapi",
        "@grpc/grpc-js",
        "@apollo/server",
        "graphql-yoga",
    ];
    const E2E_DEPS: &[&str] = &[
        "@playwright/test",
        "playwright",
        "cypress",
        "testcafe",
        "webdriverio",
    ];

    const TEST_FRAMEWORK_DEPS: &[&str] = &[
        "jest",
        "vitest",
        "mocha",
        "cypress",
        "playwright",
        "@playwright/test",
        "@jest/globals",
    ];
    const DOCS_DEPS: &[&str] = &[
        "mintlify",
        "@mintlify/cli",
        "docusaurus",
        "@docusaurus/core",
        "vitepress",
        "nextra",
    ];

    let short = name
        .rsplit('/')
        .next()
        .unwrap_or(name)
        .to_ascii_lowercase();
    let _ = file_path;

    let has_workspaces = !extract_workspace_globs(val).is_empty();
    let has_frontend_runtime = has_any_dep(val, &["dependencies"], FRONTEND_APP_DEPS);
    let has_frontend_bundler_script = val
        .get("scripts")
        .and_then(Value::as_object)
        .is_some_and(|m| {
            ["dev", "start", "serve", "preview", "build"]
                .iter()
                .any(|k| {
                    m.get(*k)
                        .and_then(Value::as_str)
                        .is_some_and(is_frontend_bundler_script)
                })
        });
    let has_frontend_bundler = has_any_dep(
        val,
        &["dependencies", "devDependencies"],
        FRONTEND_BUNDLER_DEPS,
    ) || has_frontend_bundler_script;
    let has_frontend = has_frontend_runtime || has_frontend_bundler;
    let has_web = has_any_dep(val, &["dependencies"], WEB_DEPS);
    let has_e2e = has_any_dep(val, &["dependencies", "devDependencies"], E2E_DEPS);
    let has_test_fw = has_any_dep(val, &["dependencies", "devDependencies"], TEST_FRAMEWORK_DEPS);
    let has_runtime_deps = val
        .get("dependencies")
        .and_then(Value::as_object)
        .is_some_and(|m| !m.is_empty());

    if (has_e2e && !has_web && !has_frontend_runtime)
        || (has_test_fw
            && !has_web
            && !has_frontend_runtime
            && !has_runtime_deps
            && val.get("main").is_none()
            && val.get("exports").is_none()
            && val.get("bin").is_none())
    {
        return (ProjectRoleHint::TestSuite, true);
    }

    let has_bin = match val.get("bin") {
        Some(Value::String(s)) => !s.trim().is_empty(),
        Some(Value::Object(m)) => !m.is_empty(),
        _ => false,
    } || val
        .get("directories")
        .and_then(Value::as_object)
        .and_then(|d| d.get("bin"))
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());
    if has_bin {
        return (ProjectRoleHint::Cli, false);
    }

    let has_docs_runtime_dep = has_any_dep(val, &["dependencies", "peerDependencies"], DOCS_DEPS);
    let has_docs_dev_dep = has_any_dep(val, &["devDependencies"], DOCS_DEPS);
    let is_docs = has_docs_runtime_dep
        || (has_docs_dev_dep && !has_frontend_runtime)
        || val.get("scripts").and_then(Value::as_object).is_some_and(|m| {
            m.iter().any(|(k, v)| {
                let kl = k.to_ascii_lowercase();
                let vl = v.as_str().unwrap_or("").to_ascii_lowercase();
                kl == "mintlify"
                    || kl == "docusaurus"
                    || kl == "vitepress"
                    || vl.contains("mintlify")
            })
        })
        || ((short.ends_with("-docs") || short == "docs") && !has_web);
    if is_docs && !has_web {
        return (ProjectRoleHint::Library, false);
    }

    let has_app_run_script = val
        .get("scripts")
        .and_then(Value::as_object)
        .is_some_and(|m| {
            ["start", "dev", "serve"].iter().any(|k| {
                m.get(*k)
                    .and_then(Value::as_str)
                    .is_some_and(|cmd| !is_library_watch_script(cmd))
            })
        });

    let is_private = val.get("private").and_then(Value::as_bool) == Some(true);
    let has_publish_or_peer =
        val.get("peerDependencies").is_some() || val.get("publishConfig").is_some();
    let has_lib_contract = has_publish_or_peer
        || val.get("ngPackage").is_some()
        || val.get("exports").is_some()
        || val.get("types").is_some();

    // Monorepo workspace root (`"workspaces": [...]`) must be treated as a workspace/library
    // aggregator rather than an `App`, even when root devDependencies include `vite`/`react`.
    if has_workspaces && !has_web {
        return (ProjectRoleHint::Library, false);
    }
    if has_publish_or_peer && !is_private && !has_app_run_script {
        return (ProjectRoleHint::Library, false);
    }
    if has_lib_contract && !has_app_run_script && !has_web && !has_frontend_runtime {
        return (ProjectRoleHint::Library, false);
    }
    if has_web {
        return (ProjectRoleHint::Service, false);
    }
    // Emit `Frontend` only for standalone non-library apps; let L4 `attribution.rs` decide
    // ambiguous UI packages from full graph signals (`in_proj_deps`, `Renders`, `EntryPoint`s).
    if !has_lib_contract
        && (has_frontend_runtime || (has_frontend_bundler && has_app_run_script))
    {
        return (ProjectRoleHint::Frontend, false);
    }
    if has_lib_contract {
        return (ProjectRoleHint::Library, false);
    }
    let is_release_tooling_only = !has_runtime_deps
        && !has_app_run_script
        && val
            .get("scripts")
            .and_then(Value::as_object)
            .is_some_and(|m| m.contains_key("semantic-release") || m.contains_key("release"));
    if (is_private && (!has_runtime_deps && !has_app_run_script))
        || is_release_tooling_only
        || (!has_runtime_deps && !has_app_run_script && val.get("files").is_some())
    {
        return (ProjectRoleHint::Library, false);
    }
    let is_asset_or_build_only_pkg = !has_app_run_script
        && !has_web
        && !has_frontend
        && val
            .get("scripts")
            .and_then(Value::as_object)
            .is_some_and(|m| {
                !m.is_empty()
                    && m.get("build")
                        .and_then(Value::as_str)
                        .is_some_and(|cmd| {
                            let low = cmd.to_ascii_lowercase();
                            low.contains("webpack")
                                || low.contains("mjml")
                                || low.contains("sass")
                                || low.contains("gulp")
                                || low.contains("grunt")
                                || low.contains("parcel")
                                || low.contains("build.js")
                                || is_library_watch_script(cmd)
                        })
            });
    if val.get("main").is_some() || is_asset_or_build_only_pkg {
        return (ProjectRoleHint::Library, false);
    }
    (ProjectRoleHint::Service, false)
}

fn first_script_command(cmd: &str) -> String {
    let segment = cmd.split(['&', ';', '|']).next().unwrap_or(cmd);
    let mut tokens = segment.split_whitespace().peekable();
    while let Some(&tok) = tokens.peek() {
        let low = tok.to_ascii_lowercase();
        if tok.contains('=') || matches!(low.as_str(), "npx" | "pnpx" | "yarn" | "pnpm" | "cross-env") {
            tokens.next();
            continue;
        }
        return low;
    }
    String::new()
}

fn is_frontend_bundler_script(cmd: &str) -> bool {
    matches!(
        first_script_command(cmd).as_str(),
        "vite"
            | "next"
            | "nuxt"
            | "astro"
            | "react-scripts"
            | "webpack-dev-server"
            | "svelte-kit"
            | "expo"
            | "ng"
    )
}

fn is_library_watch_script(cmd: &str) -> bool {
    matches!(
        first_script_command(cmd).as_str(),
        "tsc"
            | "tsup"
            | "rollup"
            | "esbuild"
            | "unbuild"
            | "pkgroll"
            | "swc"
            | "babel"
            | "rimraf"
            | "storybook"
            | "start-storybook"
            | "build-storybook"
    )
}

fn dir_name_or_default<'a>(file_path: &'a str, fallback: &'a str) -> &'a str {
    if let Some((parent, _)) = file_path.rsplit_once(['/', '\\'])
        && let Some(base) = parent.rsplit(['/', '\\']).next()
        && !base.is_empty()
    {
        return base;
    }
    fallback
}

fn doc_span_for(source: &str) -> TextSpan {
    TextSpan {
        start_byte: 0,
        end_byte: source.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: source.lines().count().saturating_sub(1) as u32,
        end_col: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emits_bin_main_and_scripts_build_properties() {
        let src = r#"{
  "name": "@acme/cli-tool",
  "main": "dist/index.js",
  "bin": {
    "acme": "./bin/acme.js",
    "acme-dev": "./bin/dev.js"
  },
  "scripts": {
    "build": "tsc",
    "postinstall": "node scripts/setup.js",
    "test": "vitest"
  }
}"#;
        let ctx = ParseContext::new("packages/cli/package.json", src);
        let (arena, root) = PackageJsonParser
            .parse_manifest_to_uast(&ctx)
            .expect("parse package.json");
        let mut props = Vec::new();
        arena.walk_preorder_pruning(root, |id| {
            if let Some(node) = arena.get(id)
                && let NodePayload::BuildProperty { key, value } = &node.payload
            {
                props.push((
                    arena.slice_trimmed(*key, src).to_owned(),
                    arena.slice_trimmed(*value, src).to_owned(),
                ));
            }
            true
        });
        assert!(props.contains(&("main".to_owned(), "dist/index.js".to_owned())));
        assert!(props.contains(&("bin:acme".to_owned(), "./bin/acme.js".to_owned())));
        assert!(props.contains(&("bin:acme-dev".to_owned(), "./bin/dev.js".to_owned())));
        assert!(props.contains(&("script:build".to_owned(), "tsc".to_owned())));
        assert!(props.contains(&(
            "script:postinstall".to_owned(),
            "node scripts/setup.js".to_owned()
        )));
    }

    #[test]
    fn unscopes_name_classifies_mintlify_suite_and_skips_templates() {
        let scoped = r#"{"name": "@ats/sample-service"}"#;
        let (arena, _) = PackageJsonParser
            .parse_manifest_to_uast(&ParseContext::new("svc/package.json", scoped))
            .expect("scoped");
        let decl = arena
            .nodes
            .iter()
            .find_map(|n| match &n.payload {
                NodePayload::ProjectDeclaration {
                    name, package_name, ..
                } => Some((
                    arena.slice_trimmed(*name, scoped),
                    arena.slice_trimmed(*package_name, scoped),
                )),
                _ => None,
            })
            .expect("ProjectDeclaration");
        assert_eq!(decl, ("sample-service", "@ats/sample-service"));

        let docs = r#"{"name": "acme-docs", "scripts": {"mintlify": "npx mintlify"}, "devDependencies": {"@mdx-js/mdx": "3.1.1"}}"#;
        let (da, _) = PackageJsonParser
            .parse_manifest_to_uast(&ParseContext::new("packages/acme-docs/package.json", docs))
            .expect("docs");
        let docs_role = da.nodes.iter().find_map(|n| match &n.payload {
            NodePayload::ProjectDeclaration { role_hint, .. } => Some(*role_hint),
            _ => None,
        });
        assert_eq!(docs_role, Some(ProjectRoleHint::Library));

        let suite = r#"{"name": "suite-jest", "devDependencies": {"jest": "^1.0.0"}}"#;
        let (sa, _) = PackageJsonParser
            .parse_manifest_to_uast(&ParseContext::new("package.json", suite))
            .expect("suite");
        let suite_role = sa.nodes.iter().find_map(|n| match &n.payload {
            NodePayload::ProjectDeclaration {
                role_hint, is_test, ..
            } => Some((*role_hint, *is_test)),
            _ => None,
        });
        assert_eq!(suite_role, Some((ProjectRoleHint::TestSuite, true)));

        let ui_lib = r#"{"name": "twenty-ui", "publishConfig": {"access": "public"}, "main": "dist/index.cjs", "devDependencies": {"react": "^19.0.0", "vite": "^8.0.0"}}"#;
        let (ua, _) = PackageJsonParser
            .parse_manifest_to_uast(&ParseContext::new("packages/twenty-ui/package.json", ui_lib))
            .expect("ui_lib");
        let ui_role = ua.nodes.iter().find_map(|n| match &n.payload {
            NodePayload::ProjectDeclaration { role_hint, .. } => Some(*role_hint),
            _ => None,
        });
        assert_eq!(ui_role, Some(ProjectRoleHint::Library));

        let ng_lib = r#"{"name": "@myorg/ui-components", "version": "1.0.0", "ngPackage": "./ng-package.json"}"#;
        let (na, _) = PackageJsonParser
            .parse_manifest_to_uast(&ParseContext::new(
                "projects/ui-components/package.json",
                ng_lib,
            ))
            .expect("ngPackage");
        let ng_role = na.nodes.iter().find_map(|n| match &n.payload {
            NodePayload::ProjectDeclaration { role_hint, .. } => Some(*role_hint),
            _ => None,
        });
        assert_eq!(ng_role, Some(ProjectRoleHint::Library));
    }

    #[test]
    fn workspace_roots_storybook_and_ui_libs_do_not_classify_as_frontend_app() {
        let role_of = |path: &str, json: &str| {
            let (arena, _) = PackageJsonParser
                .parse_manifest_to_uast(&ParseContext::new(path, json))
                .expect("parse");
            arena.nodes.iter().find_map(|n| match &n.payload {
                NodePayload::ProjectDeclaration { role_hint, .. } => Some(*role_hint),
                _ => None,
            })
        };

        // 1. Monorepo workspace root with react/vite devDependencies -> Library (aggregator), NOT Frontend
        assert_eq!(
            role_of(
                "package.json",
                r#"{"name": "root", "private": true, "workspaces": ["packages/*"], "devDependencies": {"react": "^18.0.0", "vite": "^5.0.0"}}"#
            ),
            Some(ProjectRoleHint::Library)
        );

        // 2. Private React component library with exports + storybook script -> Library, NOT Frontend
        assert_eq!(
            role_of(
                "packages/scaffolding/package.json",
                r#"{"name": "@plat/lui-scaffolding-components", "private": true, "exports": "./dist/index.js", "dependencies": {"react": "^18.0.0"}, "scripts": {"dev": "storybook dev -p 6006"}}"#
            ),
            Some(ProjectRoleHint::Library)
        );

        // 3. Standalone React SPA with react-dom runtime -> Frontend
        assert_eq!(
            role_of(
                "apps/portal/package.json",
                r#"{"name": "plat-lui-portal-dashboard-mfe", "private": true, "dependencies": {"react": "^18.0.0", "react-dom": "^18.0.0"}, "scripts": {"dev": "vite"}}"#
            ),
            Some(ProjectRoleHint::Frontend)
        );

        // 4. Nested Vite sub-app with hoisted deps (no local dependencies) and vite dev script -> Frontend
        assert_eq!(
            role_of(
                "apps/sub-driver/package.json",
                r#"{"name": "@acme/sub-driver", "private": true, "type": "module", "scripts": {"dev": "vite --config vite.config.ts --port 3020", "build": "vite --config vite.config.ts build"}}"#
            ),
            Some(ProjectRoleHint::Frontend)
        );
    }
}
