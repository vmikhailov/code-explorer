//! Layer 2 project manifest parsers for C/C++ (`CMakeLists.txt`), Ruby (`Gemfile`),
//! Swift (`Package.swift`), and Scala (`build.sbt`).

use ce_ontology::NodeKind;
use ce_parsers_shared::ids;
use rustc_hash::FxHashSet;

use super::{
    add_package_dep, dir_basename, register_project, workload_id_for_project, DiscoveredProject,
    ProjectDiscoveryResult,
};

pub(super) fn parse_cmake_manifest(
    rel_path: &str,
    rel_dir: &str,
    content: &str,
    result: &mut ProjectDiscoveryResult,
    seen_project_ids: &mut FxHashSet<String>,
    seen_workload_ids: &mut FxHashSet<String>,
    seen_packages: &mut FxHashSet<String>,
) {
    let proj_id = ids::project_id(rel_dir);
    if seen_project_ids.contains(&proj_id) {
        return;
    }

    // Extract `project(Name ...)` if present; skip nested sub-CMakeLists without `project()`
    // unless at workspace root.
    let project_name = extract_cmake_project_name(content);
    if project_name.is_none() && !rel_dir.is_empty() {
        return;
    }
    let name = project_name
        .unwrap_or_else(|| {
            let b = dir_basename(rel_dir);
            if b.is_empty() { "cmake-root".to_owned() } else { b.to_owned() }
        });

    let has_exec = content.to_ascii_lowercase().contains("add_executable");
    let role = if has_exec {
        NodeKind::CliTool
    } else {
        NodeKind::Library
    };
    let workload_id = workload_id_for_project(role, rel_dir, &name);

    register_project(
        DiscoveredProject {
            id: proj_id.clone(),
            workload_id: workload_id.clone(),
            name,
            package_name: None,
            rel_dir: rel_dir.to_owned(),
            manifest_path: rel_path.to_owned(),
            project_type: "cmake".to_owned(),
            language: "cpp".to_owned(),
            role,
        },
        result,
        seen_project_ids,
        seen_workload_ids,
    );

    // Extract `find_package(Pkg ...)` dependencies
    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        let lower = trimmed.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("find_package") {
            let orig_rest = &trimmed[trimmed.len() - rest.len()..];
            if let Some(inner) = orig_rest.trim_start().strip_prefix('(') {
                let pkg = inner
                    .split(|c: char| c.is_whitespace() || c == ')')
                    .next()
                    .unwrap_or("")
                    .trim_matches('"');
                if !pkg.is_empty() && !pkg.starts_with('$') {
                    add_package_dep(
                        &proj_id,
                        Some(&workload_id),
                        "cmake",
                        pkg,
                        None,
                        Some("runtime"),
                        result,
                        seen_packages,
                    );
                }
            }
        }
    }
}

pub(super) fn parse_gemfile(
    rel_path: &str,
    rel_dir: &str,
    content: &str,
    result: &mut ProjectDiscoveryResult,
    seen_project_ids: &mut FxHashSet<String>,
    seen_workload_ids: &mut FxHashSet<String>,
    seen_packages: &mut FxHashSet<String>,
) {
    let proj_id = ids::project_id(rel_dir);
    if seen_project_ids.contains(&proj_id) {
        return;
    }

    let name = {
        let b = dir_basename(rel_dir);
        if b.is_empty() { "ruby-app".to_owned() } else { b.to_owned() }
    };

    let lower = content.to_ascii_lowercase();
    let is_web = lower.contains("'rails'")
        || lower.contains("\"rails\"")
        || lower.contains("'sinatra'")
        || lower.contains("\"sinatra\"")
        || lower.contains("'hanami'")
        || lower.contains("\"hanami\"");
    let is_worker = !is_web && (lower.contains("'sidekiq'") || lower.contains("\"sidekiq\""));
    let role = if is_web {
        NodeKind::Service
    } else if is_worker {
        NodeKind::Worker
    } else {
        NodeKind::Library
    };
    let workload_id = workload_id_for_project(role, rel_dir, &name);

    register_project(
        DiscoveredProject {
            id: proj_id.clone(),
            workload_id: workload_id.clone(),
            name,
            package_name: None,
            rel_dir: rel_dir.to_owned(),
            manifest_path: rel_path.to_owned(),
            project_type: "bundler".to_owned(),
            language: "ruby".to_owned(),
            role,
        },
        result,
        seen_project_ids,
        seen_workload_ids,
    );

    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if let Some(rest) = trimmed.strip_prefix("gem ") {
            let gem_name = extract_first_quoted(rest.trim());
            if let Some(g) = gem_name {
                add_package_dep(
                    &proj_id,
                    Some(&workload_id),
                    "rubygems",
                    g,
                    None,
                    Some("runtime"),
                    result,
                    seen_packages,
                );
            }
        }
    }
}

pub(super) fn parse_package_swift(
    rel_path: &str,
    rel_dir: &str,
    content: &str,
    result: &mut ProjectDiscoveryResult,
    seen_project_ids: &mut FxHashSet<String>,
    seen_workload_ids: &mut FxHashSet<String>,
    seen_packages: &mut FxHashSet<String>,
) {
    let proj_id = ids::project_id(rel_dir);
    if seen_project_ids.contains(&proj_id) {
        return;
    }

    let name = extract_swift_package_name(content).unwrap_or_else(|| {
        let b = dir_basename(rel_dir);
        if b.is_empty() { "swift-package".to_owned() } else { b.to_owned() }
    });

    let is_exec = content.contains(".executableTarget(") || content.contains(".executable(");
    let is_server = content.contains("vapor") || content.contains("hummingbird");
    let role = if is_server {
        NodeKind::Service
    } else if is_exec {
        NodeKind::App
    } else {
        NodeKind::Library
    };
    let workload_id = workload_id_for_project(role, rel_dir, &name);

    register_project(
        DiscoveredProject {
            id: proj_id.clone(),
            workload_id: workload_id.clone(),
            name: name.clone(),
            package_name: Some(name),
            rel_dir: rel_dir.to_owned(),
            manifest_path: rel_path.to_owned(),
            project_type: "swiftpm".to_owned(),
            language: "swift".to_owned(),
            role,
        },
        result,
        seen_project_ids,
        seen_workload_ids,
    );

    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if trimmed.contains(".package(")
            && let Some(url_idx) = trimmed.find("url:")
            && let Some(url) = extract_first_quoted(&trimmed[url_idx + 4..])
        {
            let pkg_name = url
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or(url)
                .trim_end_matches(".git");
            if !pkg_name.is_empty() {
                add_package_dep(
                    &proj_id,
                    Some(&workload_id),
                    "swiftpm",
                    pkg_name,
                    None,
                    Some("runtime"),
                    result,
                    seen_packages,
                );
            }
        }
    }
}

pub(super) fn parse_build_sbt(
    rel_path: &str,
    rel_dir: &str,
    content: &str,
    result: &mut ProjectDiscoveryResult,
    seen_project_ids: &mut FxHashSet<String>,
    seen_workload_ids: &mut FxHashSet<String>,
    seen_packages: &mut FxHashSet<String>,
) {
    let proj_id = ids::project_id(rel_dir);
    if seen_project_ids.contains(&proj_id) {
        return;
    }

    let name = extract_sbt_name(content).unwrap_or_else(|| {
        let b = dir_basename(rel_dir);
        if b.is_empty() { "scala-project".to_owned() } else { b.to_owned() }
    });

    let lower = content.to_ascii_lowercase();
    let is_service = lower.contains("akka-http")
        || lower.contains("play-server")
        || lower.contains("http4s")
        || lower.contains("tapir");
    let role = if is_service {
        NodeKind::Service
    } else {
        NodeKind::Library
    };
    let workload_id = workload_id_for_project(role, rel_dir, &name);

    register_project(
        DiscoveredProject {
            id: proj_id.clone(),
            workload_id: workload_id.clone(),
            name: name.clone(),
            package_name: Some(name),
            rel_dir: rel_dir.to_owned(),
            manifest_path: rel_path.to_owned(),
            project_type: "sbt".to_owned(),
            language: "scala".to_owned(),
            role,
        },
        result,
        seen_project_ids,
        seen_workload_ids,
    );

    // Extract `"org" %% "artifact" % "version"` dependencies
    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if trimmed.contains("%%") || trimmed.contains(" % ") {
            let parts: Vec<&str> = trimmed.split('"').collect();
            if parts.len() >= 5 {
                let org = parts[1].trim();
                let art = parts[3].trim();
                if !org.is_empty() && !art.is_empty() && org.contains('.') {
                    let pkg = format!("{org}:{art}");
                    add_package_dep(
                        &proj_id,
                        Some(&workload_id),
                        "maven",
                        &pkg,
                        None,
                        Some("runtime"),
                        result,
                        seen_packages,
                    );
                }
            }
        }
    }
}

fn extract_cmake_project_name(content: &str) -> Option<String> {
    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with('#') {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("project") {
            let orig_rest = &trimmed[trimmed.len() - rest.len()..];
            if let Some(inner) = orig_rest.trim_start().strip_prefix('(') {
                let tok = inner
                    .split(|c: char| c.is_whitespace() || c == ')')
                    .next()
                    .unwrap_or("")
                    .trim_matches('"');
                if !tok.is_empty() && !tok.starts_with('$') {
                    return Some(tok.to_owned());
                }
            }
        }
    }
    None
}

fn extract_swift_package_name(content: &str) -> Option<String> {
    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if let Some(idx) = trimmed.find("name:")
            && let Some(val) = extract_first_quoted(&trimmed[idx + 5..])
        {
            return Some(val.to_owned());
        }
    }
    None
}

fn extract_sbt_name(content: &str) -> Option<String> {
    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with("name")
            && let Some((_, rhs)) = trimmed.split_once(":=")
            && let Some(val) = extract_first_quoted(rhs)
        {
            return Some(val.to_owned());
        }
    }
    None
}

fn extract_first_quoted(s: &str) -> Option<&str> {
    let s = s.trim();
    for q in ['"', '\''] {
        if let Some(start) = s.find(q) {
            let rest = &s[start + 1..];
            if let Some(end) = rest.find(q) {
                let inner = rest[..end].trim();
                if !inner.is_empty() {
                    return Some(inner);
                }
            }
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
pub(super) fn parse_pubspec_yaml(
    rel_path: &str,
    rel_dir: &str,
    content: &str,
    result: &mut ProjectDiscoveryResult,
    seen_project_ids: &mut FxHashSet<String>,
    seen_workload_ids: &mut FxHashSet<String>,
    seen_packages: &mut FxHashSet<String>,
) {
    let proj_id = ids::project_id(rel_dir);
    if seen_project_ids.contains(&proj_id) {
        return;
    }

    let mut name: Option<String> = None;
    let mut section: Option<&str> = None;
    let mut deps: Vec<(String, Option<String>, &'static str)> = Vec::new();
    let mut is_flutter = false;
    let mut is_server = false;

    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = raw_line.len() - raw_line.trim_start().len();
        if indent == 0 {
            if let Some(val) = trimmed.strip_prefix("name:") {
                let n = val.trim().trim_matches(|c| c == '"' || c == '\'');
                if !n.is_empty() {
                    name = Some(n.to_owned());
                }
                section = None;
            } else if trimmed == "dependencies:" {
                section = Some("runtime");
            } else if trimmed == "dev_dependencies:" {
                section = Some("dev");
            } else if trimmed == "flutter:" {
                is_flutter = true;
                section = None;
            } else {
                section = None;
            }
        } else if indent == 2
            && let Some(scope) = section
            && let Some((pkg_raw, ver_raw)) = trimmed.split_once(':')
        {
            let pkg = pkg_raw.trim();
            if !pkg.is_empty() && !pkg.starts_with('#') && pkg != "sdk" {
                if pkg == "flutter" {
                    is_flutter = true;
                } else if matches!(pkg, "shelf" | "shelf_router" | "dart_frog" | "serverpod") {
                    is_server = true;
                }
                let ver = ver_raw
                    .trim()
                    .trim_matches(|c| c == '"' || c == '\'')
                    .to_owned();
                let ver_opt = (!ver.is_empty() && !ver.starts_with('{')).then_some(ver);
                deps.push((pkg.to_owned(), ver_opt, scope));
            }
        }
    }

    let name = name.unwrap_or_else(|| {
        let b = dir_basename(rel_dir);
        if b.is_empty() {
            "dart-app".to_owned()
        } else {
            b.to_owned()
        }
    });
    let role = if is_flutter {
        NodeKind::App
    } else if is_server {
        NodeKind::Service
    } else {
        NodeKind::Library
    };
    let workload_id = workload_id_for_project(role, rel_dir, &name);

    register_project(
        DiscoveredProject {
            id: proj_id.clone(),
            workload_id: workload_id.clone(),
            name: name.clone(),
            package_name: Some(name),
            rel_dir: rel_dir.to_owned(),
            manifest_path: rel_path.to_owned(),
            project_type: "pub".to_owned(),
            language: "dart".to_owned(),
            role,
        },
        result,
        seen_project_ids,
        seen_workload_ids,
    );

    for (pkg, ver, scope) in deps {
        add_package_dep(
            &proj_id,
            Some(&workload_id),
            "pub",
            &pkg,
            ver.as_deref(),
            Some(scope),
            result,
            seen_packages,
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn parse_mix_exs(
    rel_path: &str,
    rel_dir: &str,
    content: &str,
    result: &mut ProjectDiscoveryResult,
    seen_project_ids: &mut FxHashSet<String>,
    seen_workload_ids: &mut FxHashSet<String>,
    seen_packages: &mut FxHashSet<String>,
) {
    let proj_id = ids::project_id(rel_dir);
    if seen_project_ids.contains(&proj_id) {
        return;
    }

    let mut name: Option<String> = None;
    let mut deps: Vec<(String, Option<String>)> = Vec::new();
    let mut is_web = false;

    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with('#') {
            continue;
        }
        if name.is_none()
            && let Some(idx) = trimmed.find("app:")
        {
            let rest = trimmed[idx + 4..].trim();
            if let Some(atom) = rest.strip_prefix(':') {
                let n = atom
                    .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .next()
                    .unwrap_or("");
                if !n.is_empty() {
                    name = Some(n.to_owned());
                }
            }
        }
        if let Some(rest) = trimmed.strip_prefix("{:") {
            let pkg = rest
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()
                .unwrap_or("");
            if !pkg.is_empty() {
                if matches!(pkg, "phoenix" | "plug" | "bandit" | "cowboy") {
                    is_web = true;
                }
                let ver = extract_first_quoted(rest).map(str::to_owned);
                deps.push((pkg.to_owned(), ver));
            }
        }
    }

    let name = name.unwrap_or_else(|| {
        let b = dir_basename(rel_dir);
        if b.is_empty() {
            "elixir-app".to_owned()
        } else {
            b.to_owned()
        }
    });
    let role = if is_web {
        NodeKind::Service
    } else {
        NodeKind::Library
    };
    let workload_id = workload_id_for_project(role, rel_dir, &name);

    register_project(
        DiscoveredProject {
            id: proj_id.clone(),
            workload_id: workload_id.clone(),
            name: name.clone(),
            package_name: Some(name),
            rel_dir: rel_dir.to_owned(),
            manifest_path: rel_path.to_owned(),
            project_type: "mix".to_owned(),
            language: "elixir".to_owned(),
            role,
        },
        result,
        seen_project_ids,
        seen_workload_ids,
    );

    for (pkg, ver) in deps {
        add_package_dep(
            &proj_id,
            Some(&workload_id),
            "hex",
            &pkg,
            ver.as_deref(),
            Some("runtime"),
            result,
            seen_packages,
        );
    }
}
