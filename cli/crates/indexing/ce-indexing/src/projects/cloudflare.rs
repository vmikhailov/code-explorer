//! Dedicated Cloudflare Workers / Pages project parser (`wrangler.toml`, `wrangler.jsonc`, `wrangler.json`).
//!
//! Responsibilities:
//! - Single unified parser (`parse_wrangler_manifest`) for TOML and JSON/JSONC Wrangler manifests
//!   (top-level and `[env.*]` scopes) shared between Layer 2 project discovery and Layer 4 binding enrichment.
//! - Standalone Cloudflare Worker / Pages project discovery when a directory has `wrangler.*` without `package.json`.
//! - Non-duplicating enrichment of coexisting `package.json` projects with Cloudflare Worker metadata
//!   (`cloud_provider = "cloudflare"`, `cloudflare_worker_name`, `wrangler_manifest`, `compatibility_date`).
//! - Role classification (`App` for Pages, `Service` for HTTP/routed Workers, `Worker` for Cron/Queue/background Workers).
//! - `EntryPoint` emission for `main = "..."` and `Job` emission for `triggers.crons`.
//! - Cross-worker internal dependency & `ServiceCall` resolution for `[[services]]` and
//!   `[[durable_objects.bindings]]` (`script_name`) when the target Worker lives in the same workspace.

use std::path::Path;

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{ids, ExtractedEdge, ExtractedNode};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::{json, Value as JsonValue};

use super::{
    add_package_dep, dir_basename, register_project, workload_id_for_project, DiscoveredProject,
    ProjectDiscoveryResult,
};

#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct WranglerServiceBinding {
    pub binding: Option<String>,
    pub service: Option<String>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct WranglerD1Binding {
    pub binding: Option<String>,
    pub database_name: Option<String>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct WranglerKvBinding {
    pub binding: Option<String>,
    pub title: Option<String>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct WranglerR2Binding {
    pub binding: Option<String>,
    pub bucket_name: Option<String>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct WranglerDurableObjectBinding {
    pub name: Option<String>,
    pub class_name: Option<String>,
    pub script_name: Option<String>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct WranglerQueueProducer {
    pub binding: Option<String>,
    pub queue: Option<String>,
}

#[allow(dead_code)]
/// Parsed Cloudflare Wrangler manifest (unified across `wrangler.toml`, `wrangler.jsonc`, `wrangler.json`).
#[derive(Debug, Clone, Default)]
pub struct WranglerManifest {
    pub name: Option<String>,
    pub main: Option<String>,
    pub compatibility_date: Option<String>,
    pub is_pages: bool,
    pub has_assets: bool,
    pub has_routes: bool,
    pub crons: Vec<String>,
    pub services: Vec<WranglerServiceBinding>,
    pub d1_databases: Vec<WranglerD1Binding>,
    pub kv_namespaces: Vec<WranglerKvBinding>,
    pub r2_buckets: Vec<WranglerR2Binding>,
    pub durable_objects: Vec<WranglerDurableObjectBinding>,
    pub queue_producers: Vec<WranglerQueueProducer>,
    pub queue_consumers: Vec<String>,
    pub vars: Vec<(String, String)>,
}

impl WranglerManifest {
    /// Classifies the Cloudflare deployment unit into an ontology `NodeKind` workload role.
    pub fn classify_role(&self) -> NodeKind {
        if self.is_pages {
            NodeKind::App
        } else if !self.has_routes
            && (!self.crons.is_empty() || !self.queue_consumers.is_empty())
            && !self.has_assets
        {
            NodeKind::Worker
        } else if self.has_routes || self.has_assets {
            NodeKind::Service
        } else {
            NodeKind::Worker
        }
    }

    /// Infers the primary source language from `main = "..."` (defaults to `"typescript"`).
    pub fn infer_language(&self) -> &'static str {
        let Some(main) = self.main.as_deref() else {
            return "typescript";
        };
        match main.rsplit('.').next().map(str::to_ascii_lowercase).as_deref() {
            Some("py") => "python",
            Some("rs") => "rust",
            _ => "typescript",
        }
    }
}

/// Parses a `wrangler.toml`, `wrangler.json`, or `wrangler.jsonc` manifest into a unified `WranglerManifest`.
pub fn parse_wrangler_manifest(rel_path: &str, content: &str) -> Option<WranglerManifest> {
    let lower = rel_path.to_ascii_lowercase();
    if lower.ends_with(".toml") {
        let val = content.parse::<toml::Value>().ok()?;
        let json_val = serde_json::to_value(val).ok()?;
        parse_wrangler_json_value(&json_val)
    } else {
        let cleaned = strip_jsonc(content);
        let json_val = serde_json::from_str::<JsonValue>(&cleaned).ok()?;
        parse_wrangler_json_value(&json_val)
    }
}

fn parse_wrangler_json_value(val: &JsonValue) -> Option<WranglerManifest> {
    let root = val.as_object()?;
    let mut manifest = WranglerManifest {
        name: str_field(root, "name"),
        main: str_field(root, "main"),
        compatibility_date: str_field(root, "compatibility_date"),
        is_pages: root.get("pages_build_output_dir").is_some(),
        has_assets: root.get("assets").is_some(),
        has_routes: root.get("routes").is_some() || root.get("route").is_some(),
        ..Default::default()
    };

    collect_scope(root, &mut manifest);

    if let Some(envs) = root.get("env").and_then(|v| v.as_object()) {
        for env_val in envs.values() {
            if let Some(env_obj) = env_val.as_object() {
                if env_obj.get("routes").is_some() || env_obj.get("route").is_some() {
                    manifest.has_routes = true;
                }
                collect_scope(env_obj, &mut manifest);
            }
        }
    }

    Some(manifest)
}

fn collect_scope(obj: &serde_json::Map<String, JsonValue>, out: &mut WranglerManifest) {
    if let Some(crons) = obj
        .get("triggers")
        .and_then(|v| v.get("crons"))
        .and_then(|v| v.as_array())
    {
        for item in crons {
            if let Some(s) = item.as_str() {
                let trimmed = s.trim();
                if !trimmed.is_empty() && !out.crons.iter().any(|c| c == trimmed) {
                    out.crons.push(trimmed.to_owned());
                }
            }
        }
    }

    if let Some(services) = obj.get("services").and_then(|v| v.as_array()) {
        for item in services {
            if let Some(map) = item.as_object() {
                out.services.push(WranglerServiceBinding {
                    binding: str_field(map, "binding"),
                    service: str_field(map, "service"),
                });
            }
        }
    }

    if let Some(d1s) = obj.get("d1_databases").and_then(|v| v.as_array()) {
        for item in d1s {
            if let Some(map) = item.as_object() {
                out.d1_databases.push(WranglerD1Binding {
                    binding: str_field(map, "binding"),
                    database_name: str_field(map, "database_name"),
                });
            }
        }
    }

    if let Some(kvs) = obj.get("kv_namespaces").and_then(|v| v.as_array()) {
        for item in kvs {
            if let Some(map) = item.as_object() {
                out.kv_namespaces.push(WranglerKvBinding {
                    binding: str_field(map, "binding"),
                    title: str_field(map, "title"),
                });
            }
        }
    }

    if let Some(r2s) = obj.get("r2_buckets").and_then(|v| v.as_array()) {
        for item in r2s {
            if let Some(map) = item.as_object() {
                out.r2_buckets.push(WranglerR2Binding {
                    binding: str_field(map, "binding"),
                    bucket_name: str_field(map, "bucket_name"),
                });
            }
        }
    }

    if let Some(do_bindings) = obj
        .get("durable_objects")
        .and_then(|v| v.get("bindings"))
        .and_then(|v| v.as_array())
    {
        for item in do_bindings {
            if let Some(map) = item.as_object() {
                out.durable_objects.push(WranglerDurableObjectBinding {
                    name: str_field(map, "name"),
                    class_name: str_field(map, "class_name"),
                    script_name: str_field(map, "script_name"),
                });
            }
        }
    }

    if let Some(queues) = obj.get("queues").and_then(|v| v.as_object()) {
        if let Some(producers) = queues.get("producers").and_then(|v| v.as_array()) {
            for item in producers {
                if let Some(map) = item.as_object() {
                    out.queue_producers.push(WranglerQueueProducer {
                        binding: str_field(map, "binding"),
                        queue: str_field(map, "queue"),
                    });
                }
            }
        }
        if let Some(consumers) = queues.get("consumers").and_then(|v| v.as_array()) {
            for item in consumers {
                if let Some(qname) = item.get("queue").and_then(|v| v.as_str()) {
                    let trimmed = qname.trim();
                    if !trimmed.is_empty() {
                        out.queue_consumers.push(trimmed.to_owned());
                    }
                }
            }
        }
    }

    if let Some(vars) = obj.get("vars").and_then(|v| v.as_object()) {
        for (k, v) in vars {
            if let Some(s) = v.as_str() {
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    out.vars.push((k.clone(), trimmed.to_owned()));
                }
            }
        }
    }
}

fn str_field(map: &serde_json::Map<String, JsonValue>, key: &str) -> Option<String> {
    map.get(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// Strips `//` line comments, `/* ... */` block comments, and trailing commas for JSONC parsing.
pub fn strip_jsonc(input: &str) -> String {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;
    let mut in_str = false;
    let mut escape = false;

    while i < len {
        let b = bytes[i];
        if in_str {
            out.push(b as char);
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_str = true;
            out.push('"');
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            i = (i + 2).min(len);
            continue;
        }
        out.push(b as char);
        i += 1;
    }

    // Remove trailing commas before `}` or `]`.
    let mut cleaned = String::with_capacity(out.len());
    let out_bytes = out.as_bytes();
    let mut j = 0;
    let mut in_s = false;
    let mut esc = false;
    while j < out_bytes.len() {
        let c = out_bytes[j];
        if in_s {
            cleaned.push(c as char);
            if esc {
                esc = false;
            } else if c == b'\\' {
                esc = true;
            } else if c == b'"' {
                in_s = false;
            }
            j += 1;
            continue;
        }
        if c == b'"' {
            in_s = true;
            cleaned.push('"');
            j += 1;
            continue;
        }
        if c == b',' {
            let mut k = j + 1;
            while k < out_bytes.len() && out_bytes[k].is_ascii_whitespace() {
                k += 1;
            }
            if k < out_bytes.len() && (out_bytes[k] == b'}' || out_bytes[k] == b']') {
                j += 1;
                continue;
            }
        }
        cleaned.push(c as char);
        j += 1;
    }
    cleaned
}

struct ParsedWranglerEntry<'a> {
    rel_dir: &'a str,
    manifest_rel: &'a str,
    proj_id: String,
    workload_id: String,
    worker_name: String,
    manifest: WranglerManifest,
}

/// Discovers standalone Cloudflare Workers/Pages projects, enriches coexisting `package.json`
/// projects with Cloudflare metadata, emits `EntryPoint` (`main`) and `Job` (`triggers.crons`)
/// nodes, and wires cross-worker `[[services]]` / `script_name` edges within the workspace.
pub(super) fn discover_cloudflare_projects(
    workspace_root: &Path,
    wrangler_manifests: FxHashMap<&str, &str>,
    result: &mut ProjectDiscoveryResult,
    seen_project_ids: &mut FxHashSet<String>,
    seen_workload_ids: &mut FxHashSet<String>,
    seen_packages: &mut FxHashSet<String>,
) {
    if wrangler_manifests.is_empty() {
        return;
    }

    let mut sorted: Vec<(&str, &str)> = wrangler_manifests.into_iter().collect();
    sorted.sort_unstable_by(|(da, _), (db, _)| da.split('/').cmp(db.split('/')));

    let mut parsed_entries: Vec<ParsedWranglerEntry<'_>> = Vec::with_capacity(sorted.len());
    let mut worker_lookup: FxHashMap<String, (String, String)> = FxHashMap::default();
    let mut emitted_nodes: FxHashSet<String> = FxHashSet::default();
    let mut emitted_edges: FxHashSet<(String, String, RelationshipKind)> = FxHashSet::default();

    for (w_dir, manifest_rel) in sorted {
        let abs_manifest = workspace_root.join(manifest_rel);
        let content = std::fs::read_to_string(&abs_manifest).unwrap_or_default();
        let manifest = parse_wrangler_manifest(manifest_rel, &content).unwrap_or_default();

        let fallback_name = if w_dir.is_empty() {
            "worker".to_owned()
        } else {
            dir_basename(w_dir).to_owned()
        };
        let worker_name = manifest
            .name
            .clone()
            .unwrap_or_else(|| fallback_name.clone());
        let proj_id = ids::project_id(w_dir);

        let workload_id = if seen_project_ids.contains(&proj_id) {
            // Coexisting `package.json` (or other manifest) project in the same directory:
            // enrich existing `Project` and `Workload` nodes instead of duplicating.
            let existing_wid = result
                .projects
                .iter()
                .find(|p| p.id == proj_id)
                .map(|p| p.workload_id.clone())
                .unwrap_or_else(|| proj_id.clone());

            enrich_existing_cloudflare_nodes(
                &mut result.nodes,
                &proj_id,
                &existing_wid,
                &worker_name,
                manifest_rel,
                manifest.compatibility_date.as_deref(),
            );
            existing_wid
        } else {
            // Standalone Cloudflare Worker / Pages project.
            let role = manifest.classify_role();
            let name = if w_dir.is_empty() {
                worker_name.clone()
            } else {
                fallback_name
            };
            let wid = workload_id_for_project(role, w_dir, &name);
            let project_type = if manifest.is_pages {
                "cloudflare-pages"
            } else {
                "cloudflare-worker"
            };
            let language = manifest.infer_language();

            register_project(
                DiscoveredProject {
                    id: proj_id.clone(),
                    workload_id: wid.clone(),
                    name,
                    package_name: None,
                    rel_dir: w_dir.to_owned(),
                    manifest_path: manifest_rel.to_owned(),
                    project_type: project_type.to_owned(),
                    language: language.to_owned(),
                    role,
                },
                result,
                seen_project_ids,
                seen_workload_ids,
            );
            enrich_existing_cloudflare_nodes(
                &mut result.nodes,
                &proj_id,
                &wid,
                &worker_name,
                manifest_rel,
                manifest.compatibility_date.as_deref(),
            );
            wid
        };

        // Absorb `workers-site/package.json` dependencies into the parent Cloudflare Worker project.
        let workers_site_pkg = if w_dir.is_empty() {
            workspace_root.join("workers-site").join("package.json")
        } else {
            workspace_root.join(w_dir).join("workers-site").join("package.json")
        };
        if workers_site_pkg.is_file()
            && let Ok(ws_pkg_text) = std::fs::read_to_string(&workers_site_pkg)
            && let Ok(ws_pkg_val) = serde_json::from_str::<JsonValue>(&ws_pkg_text)
        {
            for (section, scope) in [("dependencies", "runtime"), ("devDependencies", "dev")] {
                if let Some(obj) = ws_pkg_val.get(section).and_then(|v| v.as_object()) {
                    for (dep_name, dep_ver) in obj {
                        add_package_dep(
                            &proj_id,
                            Some(&workload_id),
                            "npm",
                            dep_name,
                            dep_ver.as_str(),
                            Some(scope),
                            result,
                            seen_packages,
                        );
                    }
                }
            }
        }

        worker_lookup.insert(
            worker_name.to_ascii_lowercase(),
            (proj_id.clone(), workload_id.clone()),
        );
        if !w_dir.is_empty() {
            worker_lookup
                .entry(dir_basename(w_dir).to_ascii_lowercase())
                .or_insert_with(|| (proj_id.clone(), workload_id.clone()));
        }

        // Emit EntryPoint for `main = "src/index.ts"`.
        if let Some(main_rel) = manifest.main.as_deref() {
            let resolved_main = if w_dir.is_empty() {
                ids::normalize_path(main_rel)
            } else {
                ids::normalize_path(&format!("{w_dir}/{}", main_rel.trim_start_matches("./")))
            };
            let ep_id = ids::entrypoint_id(&worker_name, "cloudflare-worker", &resolved_main);
            if emitted_nodes.insert(ep_id.clone()) {
                let ep_node = ExtractedNode::new(&ep_id, NodeKind::EntryPoint, &resolved_main)
                    .with_path(&resolved_main)
                    .with_file_path(&resolved_main)
                    .with_language(manifest.infer_language())
                    .with_prop("kind", json!("cloudflare_worker_main"))
                    .with_prop("provider", json!("cloudflare"));
                result.nodes.push(ep_node);
            }
            push_edge_once(
                &mut result.edges,
                &mut emitted_edges,
                &workload_id,
                &ep_id,
                RelationshipKind::HasEntrypoint,
            );
        }

        // Emit Job nodes for `triggers.crons`.
        for cron_expr in &manifest.crons {
            let job_id = format!("ws:job:{worker_name}:cron:{cron_expr}");
            if emitted_nodes.insert(job_id.clone()) {
                let job_node = ExtractedNode::new(&job_id, NodeKind::Job, cron_expr.as_str())
                    .with_path(manifest_rel)
                    .with_file_path(manifest_rel)
                    .with_prop("provider", json!("cloudflare-cron"))
                    .with_prop("schedule", json!(cron_expr));
                result.nodes.push(job_node);
            }
            push_edge_once(
                &mut result.edges,
                &mut emitted_edges,
                &job_id,
                &workload_id,
                RelationshipKind::Triggers,
            );
        }

        parsed_entries.push(ParsedWranglerEntry {
            rel_dir: w_dir,
            manifest_rel,
            proj_id,
            workload_id,
            worker_name,
            manifest,
        });
    }

    // Second pass: resolve cross-worker `[[services]]` and `durable_objects.bindings[].script_name`
    // to internal Worker projects/workloads when present in the workspace.
    for entry in &parsed_entries {
        let mut target_workers: Vec<&str> = Vec::new();
        for svc in &entry.manifest.services {
            if let Some(svc_name) = svc.service.as_deref() {
                target_workers.push(svc_name);
            }
        }
        for dob in &entry.manifest.durable_objects {
            if let Some(script) = dob.script_name.as_deref() {
                target_workers.push(script);
            }
        }

        for target_name in target_workers {
            let key = target_name.to_ascii_lowercase();
            let Some((target_proj_id, target_wid)) = worker_lookup.get(&key) else {
                continue;
            };
            if target_proj_id == &entry.proj_id {
                continue;
            }
            push_edge_once(
                &mut result.edges,
                &mut emitted_edges,
                &entry.proj_id,
                target_proj_id,
                RelationshipKind::ServiceCall,
            );
            push_edge_once(
                &mut result.edges,
                &mut emitted_edges,
                &entry.workload_id,
                target_wid,
                RelationshipKind::ServiceCall,
            );
        }
    }

    // Keep fields referenced so clippy never complains about unused fields on ParsedWranglerEntry.
    let _ = parsed_entries
        .first()
        .map(|e| (e.rel_dir, e.manifest_rel, e.worker_name.as_str()));
}

fn enrich_existing_cloudflare_nodes(
    nodes: &mut [ExtractedNode],
    proj_id: &str,
    workload_id: &str,
    worker_name: &str,
    manifest_rel: &str,
    compatibility_date: Option<&str>,
) {
    for node in nodes.iter_mut() {
        if node.id == proj_id || node.id == workload_id {
            node.set_prop("cloud_provider", json!("cloudflare"));
            node.set_prop("cloud_runtime", json!("cloudflare-worker"));
            node.set_prop("cloudflare_worker_name", json!(worker_name));
            node.set_prop("wrangler_manifest", json!(manifest_rel));
            if let Some(compat) = compatibility_date {
                node.set_prop("compatibility_date", json!(compat));
            }
        }
    }
}

fn push_edge_once(
    edges: &mut Vec<ExtractedEdge>,
    seen: &mut FxHashSet<(String, String, RelationshipKind)>,
    from_id: &str,
    to_id: &str,
    kind: RelationshipKind,
) {
    let key = (from_id.to_owned(), to_id.to_owned(), kind);
    if seen.insert(key) {
        edges.push(ExtractedEdge::new(from_id, to_id, kind));
    }
}
