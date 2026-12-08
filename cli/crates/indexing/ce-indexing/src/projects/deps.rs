use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::path::{Component, Path, PathBuf};

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{ids, ExtractedEdge, ExtractedNode};
use rustc_hash::{FxHashMap, FxHashSet};

use super::{DiscoveredProject, ProjectDiscoveryResult};

#[allow(clippy::too_many_arguments)]
pub(super) fn add_package_dep(
    from_proj_id: &str,
    from_workload_id: Option<&str>,
    ecosystem: &str,
    pkg_name: &str,
    version: Option<&str>,
    scope: Option<&str>,
    result: &mut ProjectDiscoveryResult,
    seen_packages: &mut FxHashSet<String>,
) {
    let trimmed = pkg_name.trim();
    if trimmed.is_empty() {
        return;
    }
    let pkg_id = ids::package_id(ecosystem, trimmed);
    if seen_packages.insert(pkg_id.clone()) {
        let eff_scope = scope.filter(|s| !s.is_empty()).unwrap_or("runtime");
        let mut node = ExtractedNode::new(&pkg_id, NodeKind::Package, trimmed)
            .with_path("")
            .with_prop("ecosystem", ecosystem)
            .with_prop("is_internal", false)
            .with_prop("is_external", true)
            .with_prop("archetype", "PureUtility")
            .with_prop("dependency_scope", eff_scope);
        let ver = version.filter(|s| !s.is_empty()).unwrap_or("unknown");
        node = node.with_prop("version", ver).with_prop("raw_version", ver);
        result.nodes.push(node);
    }
    let pkgs_entry = result
        .packages_by_project
        .entry(from_proj_id.to_owned())
        .or_default();
    if !pkgs_entry.iter().any(|p| p.eq_ignore_ascii_case(trimmed)) {
        pkgs_entry.push(trimmed.to_owned());
    }
    let is_cli_workload = from_workload_id.is_some_and(|w| w.contains(":cli:"));
    if is_cli_workload
        && let Some(wl_id) = from_workload_id
    {
        result.edges.push(
            ExtractedEdge::new(wl_id, &pkg_id, RelationshipKind::DependsOn)
                .with_prop("category", "library")
                .with_prop("dependency_type", "library")
                .with_prop("is_semantic", "true"),
        );
    }
    result.edges.push(
        ExtractedEdge::new(from_proj_id, &pkg_id, RelationshipKind::DependsOn)
            .with_prop("category", "library")
            .with_prop("dependency_type", "package"),
    );
    if !is_cli_workload
        && let Some(wl_id) = from_workload_id
    {
        result.edges.push(
            ExtractedEdge::new(wl_id, &pkg_id, RelationshipKind::DependsOn)
                .with_prop("category", "library")
                .with_prop("dependency_type", "library")
                .with_prop("is_semantic", "true"),
        );
    }
}


/// Topological project ordering matching C# `Layer3SyntacticAnalyzer.OrderProjectsTopologically`:
/// dependencies first, prioritized by `(tier, -dependents_count, original_index)` where
/// `tier = 0` for libraries, `1` for services/apps/workers/CLI, and `2` for test suites.
pub(super) fn order_projects_topologically(
    projects: &mut Vec<DiscoveredProject>,
    dep_pairs: &FxHashSet<(usize, usize)>,
) {
    let n = projects.len();
    if n <= 1 {
        return;
    }

    let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut in_degree: Vec<usize> = vec![0; n];

    // `(from_idx, to_idx)` means `from` depends on `to`, so `to` must come before `from`.
    for &(from_idx, to_idx) in dep_pairs {
        if from_idx < n && to_idx < n && from_idx != to_idx {
            dependents[to_idx].push(from_idx);
            in_degree[from_idx] += 1;
        }
    }

    let tier_of = |p: &DiscoveredProject| -> u8 {
        if p.role == NodeKind::TestSuite {
            return 2;
        }
        if p.role == NodeKind::Library
            || has_shared_library_hint(&p.name)
            || has_shared_library_hint(&p.rel_dir)
        {
            return 0;
        }
        1
    };

    let mut heap: BinaryHeap<Reverse<(u8, isize, usize)>> = BinaryHeap::with_capacity(n);
    for (i, p) in projects.iter().enumerate() {
        if in_degree[i] == 0 {
            heap.push(Reverse((tier_of(p), -(dependents[i].len() as isize), i)));
        }
    }

    let mut order: Vec<usize> = Vec::with_capacity(n);
    let mut visited: Vec<bool> = vec![false; n];

    while let Some(Reverse((_, _, idx))) = heap.pop() {
        if visited[idx] {
            continue;
        }
        visited[idx] = true;
        order.push(idx);
        for &consumer_idx in &dependents[idx] {
            in_degree[consumer_idx] = in_degree[consumer_idx].saturating_sub(1);
            if in_degree[consumer_idx] == 0 && !visited[consumer_idx] {
                let c = &projects[consumer_idx];
                heap.push(Reverse((
                    tier_of(c),
                    -(dependents[consumer_idx].len() as isize),
                    consumer_idx,
                )));
            }
        }
    }

    if order.len() < n {
        let mut remaining: Vec<usize> = (0..n).filter(|&i| !visited[i]).collect();
        remaining.sort_by_key(|&i| (tier_of(&projects[i]), -(dependents[i].len() as isize), i));
        order.extend(remaining);
    }

    let mut slots: Vec<Option<DiscoveredProject>> = projects.drain(..).map(Some).collect();
    for idx in order {
        if let Some(p) = slots[idx].take() {
            projects.push(p);
        }
    }
}

pub(super) fn has_shared_library_hint(val: &str) -> bool {
    let lower = val.to_ascii_lowercase();
    lower.contains("shared")
        || lower.contains("common")
        || lower.contains("core")
        || lower.contains("utils")
        || lower.contains("sdk")
        || lower.contains("types")
        || lower.contains("models")
        || lower.contains("contracts")
        || lower.contains("config")
        || lower.contains("-ui")
        || lower.contains("/ui")
}

pub(super) fn normalize_ts_manifest_name(raw_name: &str) -> Option<String> {
    let mut name = raw_name.trim();
    if name.starts_with('@')
        && let Some(slash) = name.find('/') {
            name = name[slash + 1..].trim();
        }
    if name.is_empty() {
        return None;
    }
    let lower = name.to_ascii_lowercase();
    let stripped = if lower.starts_with("integration-service-") {
        &name["integration-service-".len()..]
    } else if lower.starts_with("internal-service-") {
        &name["internal-service-".len()..]
    } else if lower.starts_with("external-service-") {
        &name["external-service-".len()..]
    } else if lower.starts_with("service-") {
        &name["service-".len()..]
    } else if lower.starts_with("svc-") {
        &name["svc-".len()..]
    } else if lower.starts_with("ms-") {
        &name["ms-".len()..]
    } else {
        name
    };
    if !stripped.is_empty() {
        Some(stripped.to_owned())
    } else {
        Some(name.to_owned())
    }
}

pub(super) fn is_generic_folder_name(folder: &str) -> bool {
    matches!(
        folder.to_ascii_lowercase().as_str(),
        "src"
            | "app"
            | "apps"
            | "packages"
            | "libs"
            | "libraries"
            | "modules"
            | "shared"
            | "core"
    )
}

/// Ports C# `Layer2BoundariesAnalyzer.NormalizeProjectFolderNames`:
/// prefers the project's folder name over its manifest name when unambiguous and non-generic.
pub(super) fn normalize_project_folder_names(
    projects: &mut [DiscoveredProject],
    nodes: &mut [ExtractedNode],
    edges: &mut [ExtractedEdge],
    conventions: &crate::conventions::WorkspaceConventions,
) {
    let folders: Vec<String> = projects
        .iter()
        .map(|p| dir_basename(&p.rel_dir).to_owned())
        .collect();

    // Process non-library workloads before libraries so services claim their folder name first
    // when both `libs/<name>` and `services/<name>` exist (matching C# Layer2BoundariesAnalyzer).
    let mut indices: Vec<usize> = (0..projects.len()).collect();
    indices.sort_by_key(|&i| if projects[i].role == NodeKind::Library { 1 } else { 0 });

    let mut renames: FxHashMap<String, String> = FxHashMap::default();
    for idx in indices {
        if projects[idx].rel_dir.is_empty()
            || projects[idx].project_type == "script"
            || projects[idx].name.ends_with(".Scripts")
        {
            continue;
        }
        let folder_name = folders[idx].as_str();
        if folder_name.is_empty()
            || folder_name.eq_ignore_ascii_case(&projects[idx].name)
            || is_generic_folder_name(folder_name)
        {
            continue;
        }
        let folder_taken = projects
            .iter()
            .enumerate()
            .any(|(j, p)| j != idx && p.name.eq_ignore_ascii_case(folder_name));
        if folder_taken {
            continue;
        }
        let has_matching_folder = folders
            .iter()
            .any(|f| f.eq_ignore_ascii_case(&projects[idx].name));
        let is_duplicate_name = projects
            .iter()
            .filter(|p| p.name.eq_ignore_ascii_case(&projects[idx].name))
            .count()
            > 1;
        if !has_matching_folder || is_duplicate_name {
            projects[idx].name = folder_name.to_owned();
            renames.insert(projects[idx].id.clone(), folder_name.to_owned());
        }
    }

    if !renames.is_empty() {
        for node in nodes.iter_mut() {
            if node.kind == NodeKind::Project
                && let Some(new_name) = renames.get(&node.id)
            {
                node.name = new_name.clone();
                node.set_prop("raw_name", new_name.as_str());
            }
        }
    }

    // Apply `WorkspaceConventions::normalize_service_name` to compute C# `clean_name` on all workload
    // & project nodes, and canonicalize `workload_id` to `ws:<prefix>:<clean_name>` (matching C# Layer 4).
    let raw_proj_names: FxHashSet<String> = projects
        .iter()
        .map(|p| p.name.to_ascii_lowercase())
        .collect();
    let mut workload_clean_names: FxHashMap<String, (String, String)> = FxHashMap::default();
    let mut workload_id_remap: FxHashMap<String, String> = FxHashMap::default();
    let mut proj_clean_names: FxHashMap<String, (String, String)> = FxHashMap::default();
    let mut claimed_wids: FxHashSet<String> = FxHashSet::default();
    let mut raw_to_clean: FxHashMap<String, String> = FxHashMap::default();
    for p in projects.iter_mut() {
        let mut clean = conventions.normalize_service_name(&p.name);
        if clean.is_empty() {
            clean = p.name.to_ascii_lowercase();
        }
        if !clean.eq_ignore_ascii_case(&p.name) && raw_proj_names.contains(&clean) {
            clean = p.name.trim().to_ascii_lowercase();
        }
        let target_wid = ids::module_id(p.role, &clean);
        let final_wid = if claimed_wids.insert(target_wid.clone()) {
            target_wid
        } else {
            let disambig = format!(
                "{}:{}",
                target_wid,
                ids::normalize_path_cow(&p.rel_dir)
                    .trim_end_matches('/')
                    .to_ascii_lowercase()
            );
            claimed_wids.insert(disambig.clone());
            disambig
        };
        if p.workload_id != final_wid {
            workload_id_remap.insert(p.workload_id.clone(), final_wid.clone());
            p.workload_id = final_wid.clone();
        }
        raw_to_clean.insert(p.name.clone(), clean.clone());
        proj_clean_names.insert(p.id.clone(), (p.name.clone(), clean.clone()));
        workload_clean_names.insert(final_wid, (p.name.clone(), clean));
    }
    if !workload_id_remap.is_empty() {
        for node in nodes.iter_mut() {
            if let Some(new_wid) = workload_id_remap.get(&node.id) {
                node.id = new_wid.clone();
            }
        }
        for edge in edges.iter_mut() {
            if let Some(new_from) = workload_id_remap.get(&edge.from_id) {
                edge.from_id = new_from.clone();
            }
            if let Some(new_to) = workload_id_remap.get(&edge.to_id) {
                edge.to_id = new_to.clone();
            }
        }
    }
    let mut db_id_remap: FxHashMap<String, String> = FxHashMap::default();
    for node in nodes.iter_mut() {
        if let Some((raw_nm, clean)) = workload_clean_names.get(&node.id) {
            node.name = clean.clone();
            node.set_prop("raw_name", raw_nm.as_str());
            node.set_prop("clean_name", clean.as_str());
        } else if node.kind == NodeKind::Project
            && let Some((raw_nm, clean)) = proj_clean_names.get(&node.id)
        {
            node.set_prop("raw_name", raw_nm.as_str());
            node.set_prop("clean_name", clean.as_str());
        } else if node.kind == NodeKind::Database {
            let target_clean = node
                .prop("owner_project_id")
                .and_then(|v| v.as_str())
                .and_then(|pid| proj_clean_names.get(pid))
                .map(|(_, clean)| clean.as_str())
                .or_else(|| {
                    node.name
                        .split_once('.')
                        .and_then(|(_, raw_proj)| raw_to_clean.get(raw_proj).map(String::as_str))
                });
            if let Some(clean) = target_clean
                && let Some((eng, cur_sch)) = node.name.split_once('.')
                && cur_sch != clean
            {
                let eng_owned = eng.to_owned();
                let clean_owned = clean.to_owned();
                let new_db_id = ids::database_id(&eng_owned, &clean_owned);
                if node.id != new_db_id {
                    db_id_remap.insert(node.id.clone(), new_db_id.clone());
                    node.id = new_db_id;
                }
                node.name = format!("{eng_owned}.{clean_owned}");
                node.set_prop("schema", clean_owned.as_str());
            }
        }
    }
    if !db_id_remap.is_empty() {
        for edge in edges.iter_mut() {
            if let Some(new_from) = db_id_remap.get(&edge.from_id) {
                edge.from_id = new_from.clone();
            }
            if let Some(new_to) = db_id_remap.get(&edge.to_id) {
                edge.to_id = new_to.clone();
            }
        }
    }
}

/// Generates a unique initial workload node ID per project directory before folder-name normalization;
/// `normalize_project_folder_names` canonicalizes it to `ws:<prefix>:<clean_name>`.
pub(super) fn workload_id_for_project(role: NodeKind, rel_dir: &str, fallback_name: &str) -> String {
    let norm = ids::normalize_path_cow(rel_dir);
    let trimmed = norm.trim_end_matches('/');
    let key = if trimmed.is_empty() {
        fallback_name
    } else {
        trimmed
    };
    ids::module_id(role, key)
}

#[inline]
pub(super) fn dir_basename_or_workspace(workspace_root: &Path, rel_dir: &str) -> String {
    if !rel_dir.is_empty() {
        dir_basename(rel_dir).to_owned()
    } else {
        workspace_root
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("root")
            .to_owned()
    }
}

#[inline]
pub(super) fn parent_dir(rel_path: &str) -> &str {
    match rel_path.rfind('/') {
        Some(idx) => &rel_path[..idx],
        None => "",
    }
}

#[inline]
pub(super) fn dir_basename(rel_dir: &str) -> &str {
    if rel_dir.is_empty() {
        "root"
    } else {
        rel_dir.rsplit('/').next().unwrap_or(rel_dir)
    }
}

pub(super) fn resolve_relative_dir(base_rel_dir: &str, target_rel: &str) -> String {
    let combined = if base_rel_dir.is_empty() {
        PathBuf::from(target_rel)
    } else {
        Path::new(base_rel_dir).join(target_rel)
    };
    let mut parts: Vec<String> = Vec::new();
    for comp in combined.components() {
        match comp {
            Component::Normal(s) => parts.push(s.to_string_lossy().into_owned()),
            Component::ParentDir => {
                if parts.last().is_none_or(|p| p == "..") {
                    parts.push("..".to_owned());
                } else {
                    parts.pop();
                }
            }
            Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
        }
    }
    parts.join("/")
}

pub(super) fn extract_xml_attr<'a>(line: &'a str, attr: &str) -> Option<&'a str> {
    let pattern = format!("{attr}=\"");
    let start = line.find(&pattern)? + pattern.len();
    let rest = &line[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

pub(super) fn extract_first_xml_tag<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let rest = &xml[start..];
    let end = rest.find(&close)?;
    let val = rest[..end].trim();
    if val.is_empty() { None } else { Some(val) }
}

pub(super) fn extract_quoted_string(line: &str) -> Option<&str> {
    for quote in ['"', '\''] {
        if let Some(start) = line.find(quote) {
            let rest = &line[start + 1..];
            if let Some(end) = rest.find(quote) {
                return Some(&rest[..end]);
            }
        }
    }
    None
}

const WEB_SERVER_PKGS: &[&str] = &[
    "express",
    "@types/express",
    "fastify",
    "@nestjs/core",
    "@nestjs/common",
    "koa",
    "hono",
    "@hapi/hapi",
];

const TEST_RUNNER_EXACT_PKGS: &[&str] = &[
    "jest",
    "@types/jest",
    "ts-jest",
    "babel-jest",
    "@jest/globals",
    "vitest",
    "mocha",
    "@types/mocha",
    "cypress",
    "playwright",
    "@playwright/test",
    "jasmine",
    "jasmine-core",
    "@types/jasmine",
    "karma",
    "supertest",
    "pytest",
    "xunit",
    "nunit",
];

const WORKER_COMPONENT_PKGS: &[&str] = &[
    "@nestjs/schedule",
    "@nestjs/bull",
    "@nestjs/bullmq",
    "node-cron",
    "cron",
    "agenda",
    "bree",
    "node-schedule",
    "bullmq",
    "bull",
    "amqplib",
    "kafkajs",
    "@cloudflare/workers-types",
    "wrangler",
    "rhea",
];

const WORKER_MANIFEST_PREFIXES: &[&str] = &[
    "rxjs",
    "winston",
    "pino",
    "masstransit",
    "rabbitmq.client",
    "confluent.kafka",
    "hangfire",
    "quartz",
];

const ROLE_SERVICE: &str = "Service";
const ROLE_TEST: &str = "Test";
const ROLE_WORKER: &str = "Worker";
const ROLE_LIBRARY: &str = "Library";
const ENTRY_PKG_EXPORT_PREFIX: &str = ":entry:package-export:";
const PROP_SECONDARY_ROLES: &str = "secondary_roles";
const PROP_ALL_ROLES: &str = "all_roles";

pub(super) fn populate_project_secondary_roles(
    projects: &[DiscoveredProject],
    packages_by_project: &FxHashMap<String, Vec<String>>,
    nodes: &mut [ExtractedNode],
    edges: &[ExtractedEdge],
) {
    let mut projects_with_pkg_export: FxHashSet<&str> = FxHashSet::default();
    for e in edges {
        if e.kind == RelationshipKind::HasEntrypoint && e.to_id.contains(ENTRY_PKG_EXPORT_PREFIX) {
            projects_with_pkg_export.insert(e.from_id.as_str());
        }
    }

    let mut roles_by_id: FxHashMap<String, (String, String)> = FxHashMap::default();
    for p in projects {
        let is_lib = matches!(p.role, NodeKind::Library | NodeKind::SharedLibrary);
        let is_test = matches!(p.role, NodeKind::TestSuite | NodeKind::Test);
        let primary = if is_lib {
            ROLE_LIBRARY
        } else if is_test {
            ROLE_TEST
        } else {
            p.role.label()
        };

        let mut sec: Vec<&'static str> = Vec::new();
        if !is_lib && !is_test {
            let pkgs = packages_by_project
                .get(&p.id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let has_web = pkgs
                .iter()
                .any(|d| WEB_SERVER_PKGS.iter().any(|w| d.eq_ignore_ascii_case(w)));
            let has_test = pkgs.iter().any(|d| {
                let low = d.to_ascii_lowercase();
                TEST_RUNNER_EXACT_PKGS.contains(&low.as_str())
                    || low.starts_with("@testing-library/")
                    || low.starts_with("mstest")
            });
            let has_comp_worker = pkgs
                .iter()
                .any(|d| WORKER_COMPONENT_PKGS.iter().any(|w| d.eq_ignore_ascii_case(w)));
            let has_manifest_worker = !has_web
                && pkgs.iter().any(|d| {
                    let low = d.to_ascii_lowercase();
                    WORKER_MANIFEST_PREFIXES
                        .iter()
                        .any(|pfx| low.starts_with(pfx))
                });

            if has_web && primary != ROLE_SERVICE {
                sec.push(ROLE_SERVICE);
            }
            if has_test && primary != ROLE_TEST {
                sec.push(ROLE_TEST);
            }
            if (has_comp_worker || has_manifest_worker) && primary != ROLE_WORKER {
                sec.push(ROLE_WORKER);
            }
            if p.role == NodeKind::CliTool && projects_with_pkg_export.contains(p.id.as_str()) {
                sec.push(ROLE_LIBRARY);
            }
        }

        let mut all: Vec<&str> = Vec::with_capacity(1 + sec.len());
        all.push(primary);
        all.extend(sec.iter().copied());
        let sec_json = serde_json::to_string(&sec).unwrap_or_else(|_| "[]".to_owned());
        let all_json = serde_json::to_string(&all).unwrap_or_else(|_| "[]".to_owned());
        roles_by_id.insert(p.id.clone(), (sec_json.clone(), all_json.clone()));
        roles_by_id.insert(p.workload_id.clone(), (sec_json, all_json));
    }

    for n in nodes.iter_mut() {
        if let Some((sec_json, all_json)) = roles_by_id.get(&n.id) {
            n.set_prop(PROP_SECONDARY_ROLES, sec_json.as_str());
            n.set_prop(PROP_ALL_ROLES, all_json.as_str());
        }
    }
}

