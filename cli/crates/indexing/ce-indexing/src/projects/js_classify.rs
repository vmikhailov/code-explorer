use ce_ontology::NodeKind;
use rustc_hash::FxHashSet;

use super::*;

/// Classifies a JavaScript/TypeScript `package.json` project into its concrete workload/module
/// `NodeKind` (`Worker`, `Service`, `App`, `CliTool`, `TestSuite`, or `Library`).
pub fn classify_js_project(
    name: &str,
    rel_dir: &str,
    val: &serde_json::Value,
    has_wrangler_config: bool,
) -> NodeKind {
    classify_js_project_with_context(name, rel_dir, val, has_wrangler_config, false, false, false)
}

pub(super) fn classify_js_project_with_context(
    name: &str,
    rel_dir: &str,
    val: &serde_json::Value,
    has_wrangler_config: bool,
    has_ng_package_file: bool,
    has_nested_workers: bool,
    has_index_html: bool,
) -> NodeKind {
    const CLOUDFLARE_DEPS: &[&str] = &["wrangler", "@cloudflare/workers-types", "miniflare"];
    const WORKER_BROKER_DEPS: &[&str] = &[
        "@nestjs/schedule",
        "@nestjs/bull",
        "@nestjs/bullmq",
        "bullmq",
        "bull",
        "amqplib",
        "kafkajs",
        "@google-cloud/pubsub",
        "node-cron",
        "cron",
        "agenda",
        "@aws-sdk/client-sqs",
        "sqs-consumer",
        "nats",
        "rhea",
    ];
    const FRONTEND_DEPS: &[&str] = &[
        "react",
        "react-dom",
        "vue",
        "@angular/core",
        "svelte",
        "solid-js",
        "next",
        "nuxt",
        "vite",
        "electron",
        "react-native",
        "expo",
    ];
    const WEB_FRAMEWORK_DEPS: &[&str] = &[
        "@nestjs/core",
        "@nestjs/common",
        "express",
        "fastify",
        "koa",
        "hono",
        "@hapi/hapi",
        "@grpc/grpc-js",
        "grpc",
        "apollo-server",
        "@apollo/server",
        "graphql-yoga",
        "socket.io",
    ];
    const E2E_RUNNER_DEPS: &[&str] = &[
        "@playwright/test",
        "playwright",
        "cypress",
        "testcafe",
        "webdriverio",
        "@wdio/cli",
        "nightwatch",
    ];

    let has_dep_in = |section: &str, dep: &str| -> bool {
        val.get(section)
            .and_then(|d| d.as_object())
            .is_some_and(|obj| obj.contains_key(dep))
    };

    let has_any_dep = |sections: &[&str], deps: &[&str]| -> bool {
        sections
            .iter()
            .any(|sec| deps.iter().any(|dep| has_dep_in(sec, dep)))
    };

    let has_dep_prefix = |sections: &[&str], prefix: &str| -> bool {
        sections.iter().any(|sec| {
            val.get(*sec)
                .and_then(|d| d.as_object())
                .is_some_and(|obj| {
                    obj.keys()
                        .any(|k| k.to_ascii_lowercase().starts_with(prefix))
                })
        })
    };

    let short_name = name
        .rsplit('/')
        .next()
        .unwrap_or(name)
        .to_ascii_lowercase();
    let dir_name = dir_basename(rel_dir).to_ascii_lowercase();
    let norm_rel_path = format!("/{}/", rel_dir.trim_matches('/').to_ascii_lowercase());

    let has_laravel_asset_pipeline = has_any_dep(
        &["dependencies", "devDependencies"],
        &["laravel-elixir", "laravel-mix", "laravel-vite-plugin"],
    );
    let has_frontend = !has_laravel_asset_pipeline
        && (has_any_dep(&["dependencies", "devDependencies"], FRONTEND_DEPS)
            || has_dep_prefix(&["dependencies", "devDependencies"], "@remix-run/")
            || has_dep_prefix(&["dependencies", "devDependencies"], "@expo/")
            || has_dep_prefix(&["dependencies", "devDependencies"], "expo-"));
    let has_web_in_deps = has_any_dep(&["dependencies"], WEB_FRAMEWORK_DEPS)
        || has_dep_prefix(&["dependencies"], "@grpc/");
    let has_nest_core_anywhere = has_any_dep(&["dependencies", "devDependencies"], &["@nestjs/core"]);

    // 1. Dedicated test suites (C# `ProjectEntityClassifierRegistry` top priority)
    let is_test_path = norm_rel_path.contains("/test/")
        || norm_rel_path.contains("/tests/")
        || norm_rel_path.contains("/spec/")
        || norm_rel_path.contains("/specs/")
        || norm_rel_path.contains("/__tests__/")
        || norm_rel_path.contains("/e2e/")
        || norm_rel_path.contains("/qa/");
    let is_test_name = short_name.ends_with("-e2e")
        || short_name.ends_with("-tests")
        || short_name.ends_with("-test")
        || short_name.ends_with(".tests")
        || short_name.ends_with(".test")
        || short_name.ends_with("_tests")
        || short_name.ends_with("_test")
        || dir_name == "e2e"
        || dir_name.ends_with("-e2e");
    let has_e2e_runner = has_any_dep(&["dependencies", "devDependencies"], E2E_RUNNER_DEPS);
    if is_test_path || is_test_name || (has_e2e_runner && !has_web_in_deps && !has_frontend) {
        return NodeKind::TestSuite;
    }

    // 2. CLI tools (`bin` field in package.json takes priority over worker devDependencies like `@cloudflare/workers-types`)
    let has_bin = match val.get("bin") {
        Some(serde_json::Value::String(s)) => !s.trim().is_empty(),
        Some(serde_json::Value::Object(map)) => !map.is_empty(),
        _ => false,
    };
    if has_bin {
        return NodeKind::CliTool;
    }

    // 3. Cloudflare Workers / edge workers
    let has_cloudflare_dep = has_any_dep(&["dependencies", "devDependencies"], CLOUDFLARE_DEPS)
        || has_dep_prefix(&["dependencies", "devDependencies"], "cloudflare-")
        || has_dep_prefix(&["dependencies", "devDependencies"], "@cloudflare/");
    if has_wrangler_config || has_nested_workers || has_cloudflare_dep {
        return NodeKind::Worker;
    }

    // 4. Angular library (`ng-package.json` or `"ngPackage"` in `package.json`)
    let has_ng_package = has_ng_package_file || val.get("ngPackage").is_some();
    if has_ng_package {
        return NodeKind::Library;
    }

    let is_lib_path = norm_rel_path.contains("/libs/")
        || norm_rel_path.contains("/lib/")
        || norm_rel_path.contains("/src/lib/")
        || norm_rel_path.contains("/packages/")
        || norm_rel_path.contains("/libraries/")
        || norm_rel_path.contains("/common/")
        || norm_rel_path.contains("/shared/")
        || norm_rel_path.contains("/contracts/")
        || norm_rel_path.contains("/dto/")
        || norm_rel_path.contains("/dtos/");

    let scripts = val.get("scripts").and_then(|s| s.as_object());
    let has_primary_app_start_script = scripts.is_some_and(|obj| {
        obj.keys().any(|k| {
            k.eq_ignore_ascii_case("start")
                || k.eq_ignore_ascii_case("start:prod")
                || k.eq_ignore_ascii_case("serve")
        })
    });
    let has_publish_script = scripts.is_some_and(|obj| {
        obj.values()
            .filter_map(|v| v.as_str())
            .any(|v| v.to_ascii_lowercase().contains("npm publish"))
    });
    let has_worker_scripts = scripts.is_some_and(|obj| {
        obj.iter().any(|(k, v)| {
            let kl = k.to_ascii_lowercase();
            let vl = v.as_str().unwrap_or("").to_ascii_lowercase();
            kl.starts_with("worker:") || kl.contains("wrangler") || vl.contains("wrangler")
        })
    });

    let has_worker_deps = has_any_dep(&["dependencies", "devDependencies"], WORKER_BROKER_DEPS);
    let is_dedicated_worker_name = short_name.contains("worker")
        || short_name.contains("scheduler")
        || short_name.contains("consumer")
        || dir_name.contains("worker")
        || dir_name.contains("scheduler")
        || dir_name.contains("consumer");
    let is_worker_project = has_worker_deps && (is_dedicated_worker_name || has_worker_scripts);

    let has_peer_deps = val.get("peerDependencies").is_some();
    let has_publish_config = val.get("publishConfig").is_some();
    let has_explicit_types_or_exports = val.get("exports").is_some()
        || val.get("types").is_some()
        || val.get("typings").is_some();
    let has_main = val.get("main").is_some();

    let has_strong_library_contract = !is_worker_project
        && (has_peer_deps
            || has_publish_config
            || has_publish_script
            || (has_explicit_types_or_exports && !has_primary_app_start_script));

    // 5. Strong library contract (C# `TypeScriptProjectParser.Manifest.cs:430-467`)
    if has_strong_library_contract && (!has_frontend || is_lib_path || !has_index_html) {
        return NodeKind::Library;
    }

    // 6. NestJS / Express / backend web services (without frontend framework)
    if !has_frontend && (has_web_in_deps || (is_worker_project && has_nest_core_anywhere)) {
        return NodeKind::Service;
    }

    // 7. Dedicated non-Cloudflare background workers / queue consumers
    if is_worker_project {
        return NodeKind::Worker;
    }

    // 8. Frontend web / mobile / desktop apps
    if has_frontend {
        if is_lib_path {
            return NodeKind::Library;
        }
        return NodeKind::App;
    }

    // 9. CLI evidence by name/path
    if short_name.ends_with("-cli")
        || short_name.ends_with("_cli")
        || short_name.ends_with(".cli")
        || short_name == "cli"
        || dir_name.ends_with("-cli")
        || dir_name == "cli"
    {
        return NodeKind::CliTool;
    }

    // 10. Library evidence by path, main-without-start contract, or library suffix
    let is_lib_suffix = short_name == "library"
        || short_name.ends_with("-lib")
        || short_name.ends_with(".lib")
        || short_name.ends_with("-core")
        || short_name.ends_with(".core")
        || short_name.ends_with("-domain")
        || short_name.ends_with(".domain")
        || short_name.ends_with("-models")
        || short_name.ends_with(".models")
        || short_name.ends_with("-model")
        || short_name.ends_with(".model")
        || short_name.ends_with("-entities")
        || short_name.ends_with(".entities")
        || short_name.ends_with("-contracts")
        || short_name.ends_with(".contracts")
        || short_name.ends_with("-types")
        || short_name.ends_with(".types")
        || short_name.ends_with("-common")
        || short_name.ends_with(".common")
        || short_name.ends_with("-shared")
        || short_name.ends_with(".shared");
    if is_lib_path || (has_main && !has_primary_app_start_script) || is_lib_suffix {
        return NodeKind::Library;
    }

    // 11. Default fallback matching C# `ProjectEntityClassifierRegistry.Classify` line 310
    NodeKind::Service
}


pub(super) fn is_absorbed_workers_site_dir(rel_dir: &str, wrangler_dirs: &FxHashSet<&str>) -> bool {
    if !dir_basename(rel_dir).eq_ignore_ascii_case("workers-site") {
        return false;
    }
    let parent = parent_dir(rel_dir);
    wrangler_dirs.contains(parent)
}

pub(super) fn is_vendored_frontend_asset_dir(rel_dir: &str) -> bool {
    let lower = dir_basename(rel_dir).to_ascii_lowercase();
    lower.starts_with("jquery-ui")
        || lower.starts_with("jquery.")
        || lower.starts_with("stuk-jszip")
        || lower.starts_with("tinymce")
        || lower.starts_with("ckeditor")
        || lower.ends_with(".custom")
}

pub(super) fn is_inside_parent_non_monorepo_pkg(
    rel_dir: &str,
    package_json_dirs: &FxHashSet<&str>,
    workspace_root: &Path,
) -> bool {
    let mut cur = rel_dir;
    let mut depth = 0usize;
    while !cur.is_empty() && depth < 8 {
        cur = parent_dir(cur);
        depth += 1;
        if package_json_dirs.contains(cur) {
            let parent_pkg_path = if cur.is_empty() {
                workspace_root.join("package.json")
            } else {
                workspace_root.join(cur).join("package.json")
            };
            let is_monorepo_root = {
                let dir_abs = if cur.is_empty() {
                    workspace_root.to_path_buf()
                } else {
                    workspace_root.join(cur)
                };
                let has_ws_file = dir_abs.join("nx.json").exists()
                    || dir_abs.join("pnpm-workspace.yaml").exists()
                    || dir_abs.join("lerna.json").exists()
                    || dir_abs.join("turbo.json").exists();
                if has_ws_file {
                    true
                } else if let Ok(text) = std::fs::read_to_string(&parent_pkg_path) {
                    serde_json::from_str::<serde_json::Value>(&text)
                        .ok()
                        .and_then(|v| v.get("workspaces").cloned())
                        .is_some()
                } else {
                    false
                }
            };
            if !is_monorepo_root {
                return true;
            }
        }
    }
    false
}

/// Matches C# `TypeScriptProjectParser.IsSubpathEntryPointPackageJson`:
/// excludes secondary entry-point `package.json` files (e.g. Angular `src/lib/*/package.json`)
/// that have no `"name"` and either live inside a parent project or lack root manifest fields.
pub(super) fn is_subpath_entry_point_package_json(
    val: &serde_json::Value,
    rel_dir: &str,
    package_json_dirs: &FxHashSet<&str>,
    workspace_root: &Path,
) -> bool {
    let Some(obj) = val.as_object() else {
        return false;
    };
    if obj.is_empty() {
        return false;
    }
    if obj
        .get("name")
        .and_then(|v| v.as_str())
        .is_some_and(|s| !s.trim().is_empty())
    {
        return false;
    }
    if is_inside_parent_non_monorepo_pkg(rel_dir, package_json_dirs, workspace_root) {
        return true;
    }
    let has_root_manifest_fields = obj.contains_key("version")
        || obj.contains_key("dependencies")
        || obj.contains_key("devDependencies")
        || obj.contains_key("peerDependencies")
        || obj.contains_key("scripts")
        || obj.contains_key("workspaces")
        || obj.contains_key("private");
    !has_root_manifest_fields
}

/// Matches C# `TypeScriptProjectParser.CanContainNestedProject`:
/// a nested JS/TS `package.json` located under `<enclosing_pkg>/src/...` or `<enclosing_pkg>/templates/...`
/// is part of the enclosing project, not a separate project.
pub(super) fn is_nested_under_parent_src_or_templates(
    rel_dir: &str,
    package_json_dirs: &FxHashSet<&str>,
    workspace_root: &Path,
) -> bool {
    let mut cur = rel_dir;
    while !cur.is_empty() {
        let p = parent_dir(cur);
        if package_json_dirs.contains(p) {
            let suffix = if p.is_empty() {
                rel_dir
            } else {
                rel_dir.strip_prefix(p).unwrap_or("").trim_start_matches('/')
            };
            let first_seg = suffix.split('/').next().unwrap_or("");
            if first_seg.eq_ignore_ascii_case("src") || first_seg.eq_ignore_ascii_case("templates")
            {
                let parent_pkg_path = if p.is_empty() {
                    workspace_root.join("package.json")
                } else {
                    workspace_root.join(p).join("package.json")
                };
                let is_monorepo = std::fs::read_to_string(&parent_pkg_path)
                    .ok()
                    .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                    .is_some_and(|v| v.get("workspaces").is_some());
                if !is_monorepo {
                    return true;
                }
            }
        }
        cur = p;
    }
    false
}

