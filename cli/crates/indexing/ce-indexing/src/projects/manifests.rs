use std::path::Path;

use ce_ontology::NodeKind;
use rustc_hash::FxHashMap;

use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn parse_csproj(
    rel_path: &str,
    rel_dir: &str,
    filename: &str,
    content: &str,
    result: &mut ProjectDiscoveryResult,
    seen_project_ids: &mut FxHashSet<String>,
    seen_workload_ids: &mut FxHashSet<String>,
    seen_packages: &mut FxHashSet<String>,
    pending_deps: &mut Vec<PendingProjectDep>,
) {
    let lower_fn = filename.to_ascii_lowercase();
    let lang = if lower_fn.ends_with(".fsproj") {
        "fsharp"
    } else if lower_fn.ends_with(".vbproj") {
        "vbnet"
    } else {
        "csharp"
    };
    let name = filename
        .strip_suffix(".csproj")
        .or_else(|| filename.strip_suffix(".CSPROJ"))
        .or_else(|| filename.strip_suffix(".fsproj"))
        .or_else(|| filename.strip_suffix(".FSPROJ"))
        .or_else(|| filename.strip_suffix(".vbproj"))
        .or_else(|| filename.strip_suffix(".VBPROJ"))
        .unwrap_or(filename)
        .to_owned();
    let proj_id = ids::project_id(rel_dir);

    let is_test = content.contains("<IsTestProject>true</IsTestProject>")
        || name.to_ascii_lowercase().contains("test");
    let is_exe = content.contains("<OutputType>Exe</OutputType>");
    let is_web = content.contains("Microsoft.NET.Sdk.Web");
    let role = if is_test {
        NodeKind::TestSuite
    } else if is_web {
        NodeKind::Service
    } else if is_exe {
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
            project_type: lang.to_owned(),
            language: lang.to_owned(),
            role,
        },
        result,
        seen_project_ids,
        seen_workload_ids,
    );

    // Scan XML tags for <ProjectReference ...> and <PackageReference ...>
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.contains("<ProjectReference") {
            if let Some(inc) = extract_xml_attr(trimmed, "Include") {
                let target_dir = resolve_relative_dir(rel_dir, parent_dir(&ids::normalize_path(inc)));
                pending_deps.push(PendingProjectDep {
                    from_id: proj_id.clone(),
                    target: target_dir,
                    reason: "local_project_ref",
                    source_dep: inc.to_owned(),
                });
            }
        } else if (trimmed.contains("<PackageReference") || trimmed.contains("<FrameworkReference"))
            && let Some(inc) = extract_xml_attr(trimmed, "Include") {
                let ver = extract_xml_attr(trimmed, "Version");
                let scope = if is_test { Some("test") } else { Some("runtime") };
                add_package_dep(
                    &proj_id,
                    Some(&workload_id),
                    "nuget",
                    inc,
                    ver,
                    scope,
                    result,
                    seen_packages,
                );
            }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn parse_cargo_toml(
    rel_path: &str,
    rel_dir: &str,
    content: &str,
    result: &mut ProjectDiscoveryResult,
    seen_project_ids: &mut FxHashSet<String>,
    seen_workload_ids: &mut FxHashSet<String>,
    seen_packages: &mut FxHashSet<String>,
    pending_deps: &mut Vec<PendingProjectDep>,
    produced_pkg_names: &mut Vec<(String, String)>,
) {
    let Ok(val) = content.parse::<toml::Value>() else {
        result
            .warnings
            .push(format!("failed to parse Cargo.toml '{rel_path}'"));
        return;
    };

    let Some(pkg) = val.get("package").and_then(|v| v.as_table()) else {
        // Workspace root Cargo.toml without [package]
        return;
    };

    let pkg_name = pkg
        .get("name")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let pkg_version = pkg
        .get("version")
        .and_then(|v| v.as_str())
        .filter(|v| !v.is_empty())
        .map(str::to_owned);
    let name = pkg_name
        .clone()
        .unwrap_or_else(|| dir_basename(rel_dir).to_owned());
    let proj_id = ids::project_id(rel_dir);

    let role = if val.get("bin").is_some() {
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
            package_name: pkg_name.clone(),
            rel_dir: rel_dir.to_owned(),
            manifest_path: rel_path.to_owned(),
            project_type: "rust".to_owned(),
            language: "rust".to_owned(),
            role,
        },
        result,
        seen_project_ids,
        seen_workload_ids,
    );
    if let Some(ref pn) = pkg_name {
        produced_pkg_names.push((pn.clone(), proj_id.clone()));
    }
    if let Some(ref ver) = pkg_version {
        for n in &mut result.nodes {
            if n.id == proj_id {
                n.set_prop("package_version", ver.as_str());
            } else if n.kind == NodeKind::Package
                && pkg_name.as_deref().is_some_and(|p| n.name == p)
            {
                n.set_prop("version", ver.as_str());
            }
        }
    }

    for (section, scope) in [
        ("dependencies", "runtime"),
        ("dev-dependencies", "dev"),
        ("build-dependencies", "build"),
    ] {
        if let Some(table) = val.get(section).and_then(|v| v.as_table()) {
            for (dep_name, dep_val) in table {
                if let Some(path_str) = dep_val.get("path").and_then(|v| v.as_str()) {
                    let target_dir = resolve_relative_dir(rel_dir, path_str);
                    pending_deps.push(PendingProjectDep {
                        from_id: proj_id.clone(),
                        target: target_dir,
                        reason: "local_project_ref",
                        source_dep: path_str.to_owned(),
                    });
                } else {
                    let version = dep_val
                        .as_str()
                        .or_else(|| dep_val.get("version").and_then(|v| v.as_str()));
                    add_package_dep(
                        &proj_id,
                        Some(&workload_id),
                        "rust",
                        dep_name,
                        version,
                        Some(scope),
                        result,
                        seen_packages,
                    );
                    pending_deps.push(PendingProjectDep {
                        from_id: proj_id.clone(),
                        target: dep_name.clone(),
                        reason: "package_dep",
                        source_dep: dep_name.clone(),
                    });
                }
            }
        }
    }
}


#[allow(clippy::too_many_arguments)]
pub(super) fn parse_package_json(
    workspace_root: &Path,
    rel_path: &str,
    rel_dir: &str,
    content: &str,
    has_wrangler_config: bool,
    has_ng_package_file: bool,
    has_nested_workers: bool,
    has_index_html: bool,
    wrangler_dirs: &FxHashSet<&str>,
    package_json_dirs: &FxHashSet<&str>,
    dir_files: &FxHashMap<&str, Vec<&str>>,
    ts_js_files_ci: &FxHashMap<String, &str>,
    result: &mut ProjectDiscoveryResult,
    seen_project_ids: &mut FxHashSet<String>,
    seen_workload_ids: &mut FxHashSet<String>,
    seen_packages: &mut FxHashSet<String>,
    pending_deps: &mut Vec<PendingProjectDep>,
    produced_pkg_names: &mut Vec<(String, String)>,
) {
    // Exclude absorbed `workers-site` directories inside a Cloudflare Worker and vendored frontend assets
    // (C# `TypeScriptProjectParser.IsProjectDirectory`).
    if is_absorbed_workers_site_dir(rel_dir, wrangler_dirs)
        || is_vendored_frontend_asset_dir(rel_dir)
    {
        return;
    }

    let Ok(val) = serde_json::from_str::<serde_json::Value>(content) else {
        return;
    };

    // Exclude subpath entry-point `package.json` files (e.g. Angular secondary entry points under `src/lib/*/package.json`)
    // and nested TS/JS `package.json` inside `<parent>/src/...` or `<parent>/templates/...`.
    if is_subpath_entry_point_package_json(&val, rel_dir, package_json_dirs, workspace_root)
        || is_nested_under_parent_src_or_templates(rel_dir, package_json_dirs, workspace_root)
    {
        return;
    }

    let raw_pkg_name = val
        .get("name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let name = if rel_dir.is_empty() {
        workspace_root
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .or(raw_pkg_name)
            .unwrap_or("root")
            .to_owned()
    } else if let Some(norm) = raw_pkg_name.and_then(normalize_ts_manifest_name) {
        norm
    } else {
        dir_basename(rel_dir).to_owned()
    };
    let proj_id = ids::project_id(rel_dir);

    if let Some(raw) = raw_pkg_name {
        produced_pkg_names.push((raw.to_ascii_lowercase(), proj_id.clone()));
    }

    let has_ts_files_or_config = has_ng_package_file
        || has_wrangler_config
        || has_nested_workers
        || dir_files.get(rel_dir).is_some_and(|files| {
            files.iter().any(|f| {
                let lower = f.to_ascii_lowercase();
                lower.ends_with(".ts")
                    || lower.ends_with(".tsx")
                    || lower.contains("tsconfig")
            })
        })
        || {
            let prefix = if rel_dir.is_empty() {
                String::new()
            } else {
                format!("{rel_dir}/")
            };
            dir_files.iter().any(|(d, files)| {
                d.starts_with(prefix.as_str())
                    && files.iter().any(|f| {
                        let lower = f.to_ascii_lowercase();
                        lower.ends_with(".ts") || lower.ends_with(".tsx")
                    })
            })
        };
    let has_ts = has_ts_files_or_config
        || val
            .get("devDependencies")
            .and_then(|d| d.get("typescript"))
            .is_some()
        || val
            .get("dependencies")
            .and_then(|d| d.get("typescript"))
            .is_some();
    let language = if has_ts { "typescript" } else { "javascript" };
    let classify_name = raw_pkg_name.unwrap_or(name.as_str());
    let role = classify_js_project_with_context(
        classify_name,
        rel_dir,
        &val,
        has_wrangler_config,
        has_ng_package_file,
        has_nested_workers,
        has_index_html,
    );
    let workload_id = workload_id_for_project(role, rel_dir, &name);

    register_project(
        DiscoveredProject {
            id: proj_id.clone(),
            workload_id: workload_id.clone(),
            name: name.clone(),
            package_name: raw_pkg_name.map(str::to_owned),
            rel_dir: rel_dir.to_owned(),
            manifest_path: rel_path.to_owned(),
            project_type: language.to_owned(),
            language: language.to_owned(),
            role,
        },
        result,
        seen_project_ids,
        seen_workload_ids,
    );
    if let Some(ver) = val.get("version").and_then(|v| v.as_str())
        && !ver.is_empty()
    {
        for n in &mut result.nodes {
            if n.id == proj_id {
                n.set_prop("package_version", ver);
            } else if n.kind == NodeKind::Package
                && raw_pkg_name.is_some_and(|p| n.name == p)
            {
                n.set_prop("version", ver);
            }
        }
    }
    if let Some(fw) = detect_js_framework(&val) {
        set_project_framework(&mut result.nodes, &proj_id, &workload_id, fw);
    }

    emit_package_json_hooks(&val, rel_dir, &proj_id, result);
    emit_package_json_exports(&val, rel_dir, &proj_id, ts_js_files_ci, result);

    for (section, scope) in [
        ("dependencies", "runtime"),
        ("devDependencies", "dev"),
    ] {
        if let Some(obj) = val.get(section).and_then(|v| v.as_object()) {
            for (dep_name, dep_ver) in obj {
                let ver_str = dep_ver.as_str();
                if let Some(v) = ver_str
                    && let Some(rel_target) = v
                        .strip_prefix("file:")
                        .or_else(|| v.strip_prefix("workspace:"))
                {
                    if matches!(section, "dependencies" | "optionalDependencies")
                        || role == NodeKind::TestSuite
                    {
                        if rel_target.starts_with('.') || rel_target.starts_with('/') {
                            let target_dir = resolve_relative_dir(rel_dir, rel_target);
                            pending_deps.push(PendingProjectDep {
                                from_id: proj_id.clone(),
                                target: target_dir,
                                reason: "local_project_ref",
                                source_dep: rel_target.to_owned(),
                            });
                        }
                        pending_deps.push(PendingProjectDep {
                            from_id: proj_id.clone(),
                            target: dep_name.clone(),
                            reason: "package_dep",
                            source_dep: dep_name.clone(),
                        });
                    }
                    continue;
                }
                // Record runtime/optional dependencies (and dev/peer for test suites) as candidate local project deps.
                if matches!(section, "dependencies" | "optionalDependencies")
                    || role == NodeKind::TestSuite
                {
                    pending_deps.push(PendingProjectDep {
                        from_id: proj_id.clone(),
                        target: dep_name.clone(),
                        reason: "package_dep",
                        source_dep: dep_name.clone(),
                    });
                }
                add_package_dep(
                    &proj_id,
                    Some(&workload_id),
                    "npm",
                    dep_name,
                    ver_str,
                    Some(scope),
                    result,
                    seen_packages,
                );
            }
        }
    }

    // If a sibling `composer.json` exists (e.g. Laravel project with npm asset pipeline),
    // also ingest its Composer packages.
    let composer_path = workspace_root.join(rel_dir).join("composer.json");
    if composer_path.is_file()
        && let Ok(comp_text) = std::fs::read_to_string(&composer_path)
            && let Ok(comp_val) = serde_json::from_str::<serde_json::Value>(&comp_text) {
                for (section, scope) in [("require", "runtime"), ("require-dev", "dev")] {
                    if let Some(obj) = comp_val.get(section).and_then(|v| v.as_object()) {
                        for (dep_name, dep_ver) in obj {
                            if dep_name == "php" || dep_name.starts_with("ext-") {
                                continue;
                            }
                            add_package_dep(
                                &proj_id,
                                Some(&workload_id),
                                "composer",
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
}

#[allow(clippy::too_many_arguments)]
pub(super) fn parse_go_mod(
    workspace_root: &Path,
    rel_path: &str,
    rel_dir: &str,
    content: &str,
    dir_files: &FxHashMap<&str, Vec<&str>>,
    result: &mut ProjectDiscoveryResult,
    seen_project_ids: &mut FxHashSet<String>,
    seen_workload_ids: &mut FxHashSet<String>,
    seen_packages: &mut FxHashSet<String>,
    pending_deps: &mut Vec<PendingProjectDep>,
) {
    let mut module_name = dir_basename(rel_dir).to_owned();
    let mut in_require_block = false;
    let mut in_replace_block = false;
    let mut requires: Vec<(String, String)> = Vec::new();
    let mut local_replaces: Vec<String> = Vec::new();

    let push_local_replace = |rhs: &str, out: &mut Vec<String>| {
        if let Some(target_tok) = rhs.split_whitespace().next()
            && (target_tok.starts_with("./")
                || target_tok.starts_with("../")
                || target_tok == "."
                || target_tok == "..")
        {
            out.push(target_tok.to_owned());
        }
    };

    for raw_line in content.lines() {
        let line = raw_line.split("//").next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("module ") {
            module_name = rest.trim().to_owned();
        } else if line.starts_with("require (") || line == "require(" {
            in_require_block = true;
        } else if in_require_block && line == ")" {
            in_require_block = false;
        } else if line.starts_with("replace (") || line == "replace(" {
            in_replace_block = true;
        } else if in_replace_block && line == ")" {
            in_replace_block = false;
        } else if in_replace_block {
            if let Some((_, rhs)) = line.split_once("=>") {
                push_local_replace(rhs, &mut local_replaces);
            }
        } else if let Some(rest) = line.strip_prefix("replace ") {
            if let Some((_, rhs)) = rest.split_once("=>") {
                push_local_replace(rhs, &mut local_replaces);
            }
        } else if in_require_block {
            let mut parts = line.split_whitespace();
            if let (Some(pkg), Some(ver)) = (parts.next(), parts.next()) {
                requires.push((pkg.to_owned(), ver.to_owned()));
            }
        } else if let Some(rest) = line.strip_prefix("require ") {
            let mut parts = rest.split_whitespace();
            if let (Some(pkg), Some(ver)) = (parts.next(), parts.next()) {
                requires.push((pkg.to_owned(), ver.to_owned()));
            }
        }
    }

    let proj_id = ids::project_id(rel_dir);
    let proj_name = dir_basename_or_workspace(workspace_root, rel_dir);
    let role = classify_go_project(workspace_root, rel_dir, &proj_name, &requires, dir_files);
    let workload_id = workload_id_for_project(role, rel_dir, &proj_name);
    register_project(
        DiscoveredProject {
            id: proj_id.clone(),
            workload_id: workload_id.clone(),
            name: proj_name,
            package_name: Some(module_name.clone()),
            rel_dir: rel_dir.to_owned(),
            manifest_path: rel_path.to_owned(),
            project_type: "go".to_owned(),
            language: "go".to_owned(),
            role,
        },
        result,
        seen_project_ids,
        seen_workload_ids,
    );
    if let Some(fw) = detect_go_framework(&requires, role) {
        set_project_framework(&mut result.nodes, &proj_id, &workload_id, fw);
    }
    for rel_rep in local_replaces {
        let target_dir = resolve_relative_dir(rel_dir, &rel_rep);
        pending_deps.push(PendingProjectDep {
            from_id: proj_id.clone(),
            target: target_dir,
            reason: "local_project_ref",
            source_dep: rel_rep,
        });
    }

    for (pkg, ver) in requires {
        pending_deps.push(PendingProjectDep {
            from_id: proj_id.clone(),
            target: pkg.clone(),
            reason: "package_dep",
            source_dep: pkg.clone(),
        });
        add_package_dep(
            &proj_id,
            Some(&workload_id),
            "go",
            &pkg,
            Some(&ver),
            Some("runtime"),
            result,
            seen_packages,
        );
    }

    // C# `GoProjectParser.GetAdditionalProjects`: detect secondary `package main` + `func main()`
    // entry-point sub-projects inside a Go module (e.g. `cmd/*`, `scratch/calc_check.go`).
    let _ = &module_name;
    discover_go_additional_projects(
        workspace_root,
        rel_dir,
        &proj_id,
        dir_files,
        result,
        seen_project_ids,
        seen_workload_ids,
        pending_deps,
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn parse_pyproject_toml(
    workspace_root: &Path,
    rel_path: &str,
    rel_dir: &str,
    content: &str,
    result: &mut ProjectDiscoveryResult,
    seen_project_ids: &mut FxHashSet<String>,
    seen_workload_ids: &mut FxHashSet<String>,
    seen_packages: &mut FxHashSet<String>,
) {
    let Ok(val) = content.parse::<toml::Value>() else {
        return;
    };
    let raw_pkg_name = val
        .get("project")
        .and_then(|p| p.get("name"))
        .and_then(|v| v.as_str())
        .or_else(|| {
            val.get("tool")
                .and_then(|t| t.get("poetry"))
                .and_then(|p| p.get("name"))
                .and_then(|v| v.as_str())
        });
    let raw_pkg_ver = val
        .get("project")
        .and_then(|p| p.get("version"))
        .and_then(|v| v.as_str())
        .or_else(|| {
            val.get("tool")
                .and_then(|t| t.get("poetry"))
                .and_then(|p| p.get("version"))
                .and_then(|v| v.as_str())
        });
    let name = dir_basename_or_workspace(workspace_root, rel_dir);

    let proj_id = ids::project_id(rel_dir);
    let mut combined_lower = content.to_ascii_lowercase();
    let proj_dir_abs = if rel_dir.is_empty() {
        workspace_root.to_path_buf()
    } else {
        workspace_root.join(rel_dir)
    };
    for sibling in ["setup.py", "setup.cfg", "requirements.txt", "Pipfile"] {
        let sib_path = proj_dir_abs.join(sibling);
        if let Ok(text) = std::fs::read_to_string(&sib_path) {
            combined_lower.push('\n');
            combined_lower.push_str(&text.to_ascii_lowercase());
        }
    }
    let role = if combined_lower.contains("fastapi")
        || combined_lower.contains("flask")
        || combined_lower.contains("django")
        || combined_lower.contains("uvicorn")
        || combined_lower.contains("gunicorn")
        || combined_lower.contains("tornado")
        || combined_lower.contains("sanic")
        || combined_lower.contains("grpcio")
        || combined_lower.contains("grpc")
    {
        NodeKind::Service
    } else if combined_lower.contains("celery")
        || combined_lower.contains("dramatiq")
        || combined_lower.contains("huey")
    {
        NodeKind::Worker
    } else if combined_lower.contains("[project.scripts]")
        || combined_lower.contains("click")
        || combined_lower.contains("typer")
        || combined_lower.contains("argparse")
    {
        NodeKind::CliTool
    } else {
        NodeKind::Library
    };
    let workload_id = workload_id_for_project(role, rel_dir, &name);
    register_project(
        DiscoveredProject {
            id: proj_id.clone(),
            workload_id: workload_id.clone(),
            name: name.clone(),
            package_name: raw_pkg_name.map(str::to_owned),
            rel_dir: rel_dir.to_owned(),
            manifest_path: rel_path.to_owned(),
            project_type: "python".to_owned(),
            language: "python".to_owned(),
            role,
        },
        result,
        seen_project_ids,
        seen_workload_ids,
    );
    let eff_ver = raw_pkg_ver
        .filter(|v| !v.is_empty())
        .or_else(|| raw_pkg_name.map(|_| "1.0.0"));
    if let Some(ver) = eff_ver {
        for n in &mut result.nodes {
            if n.id == proj_id {
                n.set_prop("package_version", ver);
            } else if n.kind == NodeKind::Package
                && raw_pkg_name.is_some_and(|p| n.name == p)
            {
                n.set_prop("version", ver);
            }
        }
    }

    let mut add_py_dep_array = |arr: &[toml::Value], scope: &str| {
        for dep in arr {
            if let Some(spec) = dep.as_str() {
                let no_marker = spec.split(';').next().unwrap_or(spec).trim();
                let split_idx = no_marker
                    .find(['=', '>', '<', '~', '!', '[', ' '])
                    .unwrap_or(no_marker.len());
                let pkg = no_marker[..split_idx].trim();
                let rest = no_marker[split_idx..].trim();
                let ver_part = if let Some(after_bracket) = rest.strip_prefix('[') {
                    after_bracket
                        .split_once(']')
                        .map(|(_, v)| v.trim())
                        .unwrap_or("")
                } else {
                    rest
                };
                let ver_opt = (!ver_part.is_empty()).then_some(ver_part);
                if !pkg.is_empty() {
                    add_package_dep(
                        &proj_id,
                        Some(&workload_id),
                        "pip",
                        pkg,
                        ver_opt,
                        Some(scope),
                        result,
                        seen_packages,
                    );
                }
            }
        }
    };

    if let Some(deps) = val
        .get("project")
        .and_then(|p| p.get("dependencies"))
        .and_then(|d| d.as_array())
    {
        add_py_dep_array(deps, "runtime");
    }
    if let Some(opt) = val
        .get("project")
        .and_then(|p| p.get("optional-dependencies"))
        .and_then(|t| t.as_table())
    {
        for arr in opt.values().filter_map(|v| v.as_array()) {
            add_py_dep_array(arr, "runtime");
        }
    }
    if let Some(groups) = val.get("dependency-groups").and_then(|t| t.as_table()) {
        for arr in groups.values().filter_map(|v| v.as_array()) {
            add_py_dep_array(arr, "runtime");
        }
    }
}

fn strip_xml_blocks(xml: &str, tag: &str) -> String {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(s) = rest.find(&open) {
        out.push_str(&rest[..s]);
        let after = &rest[s..];
        if let Some(e) = after.find(&close) {
            rest = &after[e + close.len()..];
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}

#[allow(clippy::too_many_arguments)]
pub(super) fn parse_requirements_txt(
    workspace_root: &Path,
    rel_path: &str,
    rel_dir: &str,
    content: &str,
    result: &mut ProjectDiscoveryResult,
    seen_project_ids: &mut FxHashSet<String>,
    seen_workload_ids: &mut FxHashSet<String>,
    seen_packages: &mut FxHashSet<String>,
) {
    let proj_id = ids::project_id(rel_dir);
    let name = dir_basename_or_workspace(workspace_root, rel_dir);
    let role = NodeKind::Library;
    let workload_id = workload_id_for_project(role, rel_dir, &name);
    register_project(
        DiscoveredProject {
            id: proj_id.clone(),
            workload_id: workload_id.clone(),
            name,
            package_name: None,
            rel_dir: rel_dir.to_owned(),
            manifest_path: rel_path.to_owned(),
            project_type: "python".to_owned(),
            language: "python".to_owned(),
            role,
        },
        result,
        seen_project_ids,
        seen_workload_ids,
    );
    for raw_line in content.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() || line.starts_with('-') || line.starts_with('.') || line.starts_with('/') {
            continue;
        }
        let pkg = line
            .split(['=', '>', '<', '~', '!', ';', '[', ' '])
            .next()
            .unwrap_or("")
            .trim();
        if !pkg.is_empty() {
            add_package_dep(
                &proj_id,
                Some(&workload_id),
                "pip",
                pkg,
                None,
                Some("runtime"),
                result,
                seen_packages,
            );
        }
    }
}

pub(super) fn parse_pom_xml(
    rel_path: &str,
    rel_dir: &str,
    content: &str,
    result: &mut ProjectDiscoveryResult,
    seen_project_ids: &mut FxHashSet<String>,
    seen_workload_ids: &mut FxHashSet<String>,
    seen_packages: &mut FxHashSet<String>,
) {
    let parent_group = content.find("<parent>").and_then(|s| {
        let sub = &content[s..];
        let e = sub.find("</parent>")?;
        extract_first_xml_tag(&sub[..e], "groupId")
    });
    let header_xml = strip_xml_blocks(
        &strip_xml_blocks(
            &strip_xml_blocks(&strip_xml_blocks(content, "parent"), "dependencies"),
            "dependencyManagement",
        ),
        "build",
    );
    let artifact = extract_first_xml_tag(&header_xml, "artifactId");
    let group = extract_first_xml_tag(&header_xml, "groupId").or(parent_group);
    let name = artifact
        .unwrap_or_else(|| dir_basename(rel_dir))
        .to_owned();
    let full_pkg_name = match (group, artifact) {
        (Some(g), Some(a)) if !g.is_empty() && !a.is_empty() => Some(format!("{g}:{a}")),
        (_, Some(a)) if !a.is_empty() => Some(a.to_owned()),
        _ => None,
    };
    let proj_id = ids::project_id(rel_dir);
    let packaging = extract_first_xml_tag(&header_xml, "packaging").unwrap_or("jar");
    let is_web_service = packaging != "pom"
        && (content.contains("spring-boot-starter-web")
            || content.contains("spring-boot-starter-webflux")
            || content.contains("spring-cloud-starter-gateway")
            || content.contains("spring-cloud-starter-netflix-eureka-server")
            || content.contains("spring-cloud-config-server")
            || content.contains("spring-boot-admin-starter-server")
            || content.contains("quarkus-resteasy")
            || content.contains("micronaut-http-server"));
    let role = if is_web_service {
        NodeKind::Service
    } else {
        NodeKind::Library
    };
    let workload_id = workload_id_for_project(role, rel_dir, &name);
    register_project(
        DiscoveredProject {
            id: proj_id.clone(),
            workload_id: workload_id.clone(),
            name,
            package_name: full_pkg_name,
            rel_dir: rel_dir.to_owned(),
            manifest_path: rel_path.to_owned(),
            project_type: "maven".to_owned(),
            language: "java".to_owned(),
            role,
        },
        result,
        seen_project_ids,
        seen_workload_ids,
    );

    // Extract <dependency> blocks outside <dependencyManagement> and <build>
    let deps_xml = strip_xml_blocks(&strip_xml_blocks(content, "dependencyManagement"), "build");
    let mut rest = deps_xml.as_str();
    while let Some(start) = rest.find("<dependency>") {
        rest = &rest[start + 12..];
        let Some(end) = rest.find("</dependency>") else {
            break;
        };
        let block = &rest[..end];
        rest = &rest[end + 13..];

        let group = extract_first_xml_tag(block, "groupId").unwrap_or("");
        let artifact = extract_first_xml_tag(block, "artifactId").unwrap_or("");
        let version = extract_first_xml_tag(block, "version");
        let scope = extract_first_xml_tag(block, "scope").or(Some("runtime"));
        if !artifact.is_empty() {
            let full = if group.is_empty() {
                artifact.to_owned()
            } else {
                format!("{group}:{artifact}")
            };
            add_package_dep(
                &proj_id,
                Some(&workload_id),
                "maven",
                &full,
                version,
                scope,
                result,
                seen_packages,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn parse_gradle(
    workspace_root: &Path,
    rel_path: &str,
    rel_dir: &str,
    content: &str,
    result: &mut ProjectDiscoveryResult,
    seen_project_ids: &mut FxHashSet<String>,
    seen_workload_ids: &mut FxHashSet<String>,
    seen_packages: &mut FxHashSet<String>,
) {
    let name = dir_basename_or_workspace(workspace_root, rel_dir);
    let language = if rel_path.ends_with(".kts") {
        "kotlin"
    } else {
        "java"
    };
    let proj_id = ids::project_id(rel_dir);
    let is_web_service = content.contains("spring-boot-starter-web")
        || content.contains("spring-boot-starter-webflux")
        || content.contains("quarkus-resteasy")
        || content.contains("micronaut-http-server");
    let role = if is_web_service {
        NodeKind::Service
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
            project_type: "gradle".to_owned(),
            language: language.to_owned(),
            role,
        },
        result,
        seen_project_ids,
        seen_workload_ids,
    );

    for raw_line in content.lines() {
        let line = raw_line.trim();
        let scope = if line.starts_with("testImplementation") {
            Some("test")
        } else if line.starts_with("implementation") || line.starts_with("api") {
            Some("runtime")
        } else {
            None
        };
        if let Some(sc) = scope
            && !line.contains("project(")
            && let Some(quoted) = extract_quoted_string(line) {
                let mut parts = quoted.splitn(3, ':');
                if let (Some(g), Some(a)) = (parts.next(), parts.next())
                    && !g.is_empty()
                    && !a.is_empty()
                {
                    let ver = parts.next();
                    let full = format!("{g}:{a}");
                    add_package_dep(
                        &proj_id,
                        Some(&workload_id),
                        "gradle",
                        &full,
                        ver,
                        Some(sc),
                        result,
                        seen_packages,
                    );
                }
            }
    }
}

pub(super) fn emit_package_json_hooks(
    val: &serde_json::Value,
    rel_dir: &str,
    proj_id: &str,
    result: &mut ProjectDiscoveryResult,
) {
    const INSTALL_HOOKS: &[&str] = &[
        "preinstall",
        "install",
        "postinstall",
        "preuninstall",
        "postuninstall",
        "prepublish",
    ];
    const BUILD_HOOKS: &[&str] = &["build", "prepare", "prepack", "compile"];

    let Some(scripts) = val.get("scripts").and_then(|v| v.as_object()) else {
        return;
    };
    let norm_proj = rel_dir.trim_matches(['/', '.']);
    let rel_manifest_path = if norm_proj.is_empty() {
        "package.json".to_owned()
    } else {
        format!("{norm_proj}/package.json")
    };

    for (script_name, cmd_val) in scripts {
        let is_install = INSTALL_HOOKS
            .iter()
            .any(|h| h.eq_ignore_ascii_case(script_name));
        let is_build = !is_install
            && BUILD_HOOKS
                .iter()
                .any(|h| h.eq_ignore_ascii_case(script_name));
        if !is_install && !is_build {
            continue;
        }
        let (entry_type, hook_kind) = if is_install {
            ("lifecycle-hook", "install")
        } else {
            ("build-hook", "build")
        };
        let cmd_str = cmd_val.as_str().unwrap_or("");
        let ep_id = format!(
            "{}:entry:{entry_type}:{rel_dir}:{script_name}",
            ids::workspace_id()
        );
        result.nodes.push(
            ExtractedNode::new(&ep_id, NodeKind::EntryPoint, script_name)
                .with_path(&rel_manifest_path)
                .with_prop("entry_type", entry_type)
                .with_prop("hook_kind", hook_kind)
                .with_prop("command", cmd_str),
        );
        result.edges.push(ExtractedEdge::new(
            proj_id,
            &ep_id,
            RelationshipKind::Contains,
        ));
        result.edges.push(ExtractedEdge::new(
            proj_id,
            &ep_id,
            RelationshipKind::HasEntrypoint,
        ));
        result.edges.push(ExtractedEdge::new(
            &ep_id,
            proj_id,
            RelationshipKind::BelongsTo,
        ));
    }
}

fn collect_export_targets(elem: &serde_json::Value, out: &mut Vec<String>) {
    match elem {
        serde_json::Value::String(s) => {
            let trimmed = s.trim();
            if !trimmed.is_empty()
                && !trimmed.to_ascii_lowercase().ends_with(".d.ts")
                && !out.iter().any(|x| x.eq_ignore_ascii_case(trimmed))
            {
                out.push(trimmed.to_owned());
            }
        }
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                if k.eq_ignore_ascii_case("types") {
                    continue;
                }
                collect_export_targets(v, out);
            }
        }
        serde_json::Value::Array(arr) => {
            for item in arr {
                collect_export_targets(item, out);
            }
        }
        _ => {}
    }
}

fn try_match_project_file<'a>(
    rel_dir: &str,
    rel_candidate: &str,
    ts_js_files_ci: &FxHashMap<String, &'a str>,
) -> Option<&'a str> {
    let mut clean = rel_candidate.replace('\\', "/");
    let mut slice = clean.trim();
    while let Some(rest) = slice.strip_prefix("./") {
        slice = rest;
    }
    clean = slice.trim_matches('/').to_owned();
    if clean.is_empty() {
        return None;
    }
    let norm_proj = rel_dir.trim_matches(['/', '.']);
    let full_rel = if norm_proj.is_empty() {
        clean
    } else {
        format!("{norm_proj}/{clean}")
    };
    let lower = full_rel.to_ascii_lowercase();
    if let Some(&direct) = ts_js_files_ci.get(&lower) {
        return Some(direct);
    }
    for ext in [".js", ".ts", ".mjs", ".cjs", "/index.js", "/index.ts"] {
        let cand = format!("{lower}{ext}");
        if let Some(&matched) = ts_js_files_ci.get(&cand) {
            return Some(matched);
        }
    }
    None
}

fn emit_package_json_exports(
    val: &serde_json::Value,
    rel_dir: &str,
    proj_id: &str,
    ts_js_files_ci: &FxHashMap<String, &str>,
    result: &mut ProjectDiscoveryResult,
) {
    if rel_dir == ".." || rel_dir.starts_with("../") {
        return;
    }
    let mut targets: Vec<String> = Vec::new();
    for field in ["main", "module"] {
        if let Some(s) = val.get(field).and_then(|v| v.as_str()) {
            let trimmed = s.trim();
            if !trimmed.is_empty() && !targets.iter().any(|x| x.eq_ignore_ascii_case(trimmed)) {
                targets.push(trimmed.to_owned());
            }
        }
    }
    if let Some(exp) = val.get("exports") {
        collect_export_targets(exp, &mut targets);
    }
    if targets.is_empty() {
        return;
    }
    let mut seen_resolved: FxHashSet<String> = FxHashSet::default();
    for target_rel in targets {
        if let Some(resolved_path) = try_match_project_file(rel_dir, &target_rel, ts_js_files_ci)
            && seen_resolved.insert(resolved_path.to_ascii_lowercase())
        {
            let ep_id = format!("{}:entry:package-export:{resolved_path}", ids::workspace_id());
            let fname = resolved_path.rsplit('/').next().unwrap_or(resolved_path);
            let fid = ids::file_id(resolved_path);
            result.nodes.push(
                ExtractedNode::new(&ep_id, NodeKind::EntryPoint, fname)
                    .with_path(resolved_path)
                    .with_prop("entry_type", "package-export"),
            );
            result.edges.push(ExtractedEdge::new(
                proj_id,
                &ep_id,
                RelationshipKind::Contains,
            ));
            result.edges.push(ExtractedEdge::new(
                proj_id,
                &ep_id,
                RelationshipKind::HasEntrypoint,
            ));
            result.edges.push(ExtractedEdge::new(
                &ep_id,
                &fid,
                RelationshipKind::DeclaredIn,
            ));
        }
    }
}

fn set_project_framework(
    nodes: &mut [ExtractedNode],
    proj_id: &str,
    _workload_id: &str,
    framework: &str,
) {
    for n in nodes.iter_mut().rev().take(6) {
        if n.id == proj_id {
            n.set_prop("framework", framework);
        }
    }
}

fn detect_js_framework(val: &serde_json::Value) -> Option<&'static str> {
    let has = |pkg: &str| {
        ["dependencies", "devDependencies", "peerDependencies"]
            .iter()
            .any(|sec| val.get(*sec).and_then(|d| d.get(pkg)).is_some())
    };
    if has("@nestjs/core") {
        Some("NestJS")
    } else if has("@angular/core") {
        Some("Angular")
    } else if has("next") {
        Some("Next.js")
    } else if has("nuxt") {
        Some("Nuxt")
    } else if has("@sveltejs/kit") || has("svelte") {
        Some("Svelte")
    } else if has("vue") {
        Some("Vue")
    } else if has("react") || has("react-dom") {
        Some("React")
    } else if has("fastify") {
        Some("Fastify")
    } else if has("hono") {
        Some("Hono")
    } else if has("koa") {
        Some("Koa")
    } else if has("express") {
        Some("Express")
    } else if has("@nestjs/common") {
        Some("NestJS")
    } else if has("vite") {
        Some("Vite")
    } else {
        None
    }
}

fn detect_go_framework(requires: &[(String, String)], role: NodeKind) -> Option<&'static str> {
    for (pkg, _) in requires {
        if pkg.contains("gin-gonic/gin") {
            return Some("Gin");
        }
        if pkg.contains("go-chi/chi") {
            return Some("Chi");
        }
        if pkg.contains("labstack/echo") {
            return Some("Echo");
        }
        if pkg.contains("gofiber/fiber") {
            return Some("Fiber");
        }
        if pkg.contains("gorilla/mux") {
            return Some("Gorilla Mux");
        }
    }
    if role == NodeKind::Service {
        Some("net/http")
    } else {
        None
    }
}

/// Returns `true` if `name` is an ORM/driver library name rather than a real database or engine.
pub(crate) fn is_orm_placeholder_db_name(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "typeorm"
            | "sequelize"
            | "prisma"
            | "mongoose"
            | "drizzle"
            | "knex"
            | "hibernate"
            | "entityframework"
            | "entityframeworkcore"
            | "dapper"
            | "gorm"
            | "sqlalchemy"
            | "eloquent"
            | "doctrine"
            | "database"
    )
}

/// Returns `true` if `schema` is a synthetic default SQL schema placeholder (`dbo`, `default`, `main`, `dataset`, `information_schema`, `sys`).
pub(crate) fn is_default_sql_schema_placeholder(schema: &str) -> bool {
    matches!(
        schema.trim().to_ascii_lowercase().as_str(),
        "dbo" | "default" | "main" | "dataset" | "information_schema" | "sys"
    )
}

/// Infers a project's canonical message broker (`BrokerKind`) from a `Package` dependency ID or name.
pub(crate) fn infer_broker_from_package_id(pkg_id_or_name: &str) -> Option<ce_ontology::BrokerKind> {
    use ce_ontology::BrokerKind;
    let lower = pkg_id_or_name.to_ascii_lowercase();
    if lower.contains("pubsub") {
        Some(BrokerKind::Gcp)
    } else if lower.contains("amqplib")
        || lower.contains("amqp091")
        || lower.contains("rabbitmq")
        || lower.contains(":pika")
        || lower.contains(":lapin")
    {
        Some(BrokerKind::RabbitMq)
    } else if lower.contains("kafkajs")
        || lower.contains("kafka-go")
        || lower.contains("sarama")
        || lower.contains("confluent-kafka")
        || lower.contains("rdkafka")
    {
        Some(BrokerKind::Kafka)
    } else if lower.contains(":nats") || lower.ends_with("/nats") || lower.ends_with("/nats.go") {
        Some(BrokerKind::Nats)
    } else if lower.contains("client-sqs") || lower.ends_with(":sqs") {
        Some(BrokerKind::Sqs)
    } else {
        None
    }
}

/// Infers a database engine (`"PostgreSQL"`, `"MySQL"`, `"Redis"`, `"MongoDB"`, `"ClickHouse"`,
/// `"BigQuery"`, `"SQLite"`, `"SQL Server"`, `"Snowflake"`, or `"relational_orm"`) from a `Package` ID.
pub(crate) fn infer_db_engine_from_package_id(pkg_id_or_name: &str) -> Option<&'static str> {
    let lower = pkg_id_or_name.to_ascii_lowercase();
    if lower.contains("npgsql")
        || lower.contains("postgres")
        || lower.ends_with(":pg")
        || lower.contains("/pgx")
        || lower.contains("lib/pq")
        || lower.contains("marten")
    {
        Some("PostgreSQL")
    } else if lower.contains("mysql") || lower.contains("mariadb") || lower.contains("pomelo") {
        Some("MySQL")
    } else if lower.contains("redis") || lower.contains("valkey") || lower.contains("stackexchange")
    {
        Some("Redis")
    } else if lower.contains("mongo") {
        Some("MongoDB")
    } else if lower.contains("clickhouse") {
        Some("ClickHouse")
    } else if lower.contains("bigquery") {
        Some("BigQuery")
    } else if lower.contains("sqlite") {
        Some("SQLite")
    } else if lower.contains("sqlclient") || lower.contains("sqlserver") || lower.contains("mssql")
    {
        Some("SQL Server")
    } else if lower.contains("snowflake") {
        Some("Snowflake")
    } else if lower.contains("typeorm")
        || lower.contains("sequelize")
        || lower.contains("prisma")
        || lower.contains("entityframework")
        || lower.contains("dapper")
        || lower.contains("gorm")
        || lower.contains("sqlalchemy")
    {
        Some("relational_orm")
    } else {
        None
    }
}



