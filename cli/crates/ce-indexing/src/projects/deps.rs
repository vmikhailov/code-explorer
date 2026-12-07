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
        let mut node = ExtractedNode::new(&pkg_id, NodeKind::Package, trimmed)
            .with_prop("ecosystem", ecosystem);
        if let Some(v) = version.filter(|s| !s.is_empty()) {
            node = node.with_prop("version", v);
        }
        result.nodes.push(node);
    }
    let build_edge = |from_id: &str| {
        let mut edge = ExtractedEdge::new(from_id, &pkg_id, RelationshipKind::DependsOn);
        if let Some(v) = version.filter(|s| !s.is_empty()) {
            edge = edge.with_prop("version", v);
        }
        if let Some(sc) = scope.filter(|s| !s.is_empty()) {
            edge = edge.with_prop("scope", sc);
        }
        edge
    };
    result.edges.push(build_edge(from_proj_id));
    if let Some(wl_id) = from_workload_id {
        result.edges.push(build_edge(wl_id));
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
            }
        }
    }

    // Apply `WorkspaceConventions::normalize_service_name` to compute C# `clean_name` on all workload nodes.
    let raw_proj_names: FxHashSet<String> = projects
        .iter()
        .map(|p| p.name.to_ascii_lowercase())
        .collect();
    let mut workload_clean_names: FxHashMap<String, String> = FxHashMap::default();
    let mut raw_to_clean: FxHashMap<String, String> = FxHashMap::default();
    for p in projects.iter() {
        let mut clean = conventions.normalize_service_name(&p.name);
        if clean.is_empty() {
            clean = p.name.to_ascii_lowercase();
        }
        if !clean.eq_ignore_ascii_case(&p.name) && raw_proj_names.contains(&clean) {
            clean = p.name.trim().to_ascii_lowercase();
        }
        raw_to_clean.insert(p.name.clone(), clean.clone());
        workload_clean_names.insert(p.workload_id.clone(), clean);
    }
    for node in nodes.iter_mut() {
        if let Some(clean) = workload_clean_names.get(&node.id) {
            node.name = clean.clone();
            node.set_prop("clean_name", clean.as_str());
        } else if node.kind == NodeKind::Database
            && let Some((eng, raw_proj)) = node.name.split_once('.')
            && let Some(clean) = raw_to_clean.get(raw_proj)
            && clean != raw_proj
        {
            node.name = format!("{eng}.{clean}");
        }
    }
}

/// Generates a globally unique workload node ID per project directory so two projects
/// with identical names in different directories never collide on `Service`/`Library`/etc.
pub(super) fn workload_id_for_project(role: NodeKind, rel_dir: &str, fallback_name: &str) -> String {
    let kind_seg = match role {
        NodeKind::Service => "svc",
        NodeKind::App => "app",
        NodeKind::Worker => "worker",
        NodeKind::CliTool => "cli",
        NodeKind::Library | NodeKind::SharedLibrary => "lib",
        NodeKind::TestSuite | NodeKind::Test => "suite",
        _ => "mod",
    };
    let norm = ids::normalize_path_cow(rel_dir);
    let trimmed = norm.trim_end_matches('/');
    let key = if trimmed.is_empty() {
        fallback_name
    } else {
        trimmed
    };
    format!("ws:w:{kind_seg}:{}", key.to_ascii_lowercase())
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
                parts.pop();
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

