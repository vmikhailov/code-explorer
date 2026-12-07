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
    pending_deps: &mut Vec<(String, String)>,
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
                pending_deps.push((proj_id.clone(), target_dir));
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
    pending_deps: &mut Vec<(String, String)>,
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
            package_name: pkg_name,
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

    for (section, scope) in [
        ("dependencies", "runtime"),
        ("dev-dependencies", "dev"),
        ("build-dependencies", "build"),
    ] {
        if let Some(table) = val.get(section).and_then(|v| v.as_table()) {
            for (dep_name, dep_val) in table {
                if let Some(path_str) = dep_val.get("path").and_then(|v| v.as_str()) {
                    let target_dir = resolve_relative_dir(rel_dir, path_str);
                    pending_deps.push((proj_id.clone(), target_dir));
                } else {
                    let version = dep_val
                        .as_str()
                        .or_else(|| dep_val.get("version").and_then(|v| v.as_str()));
                    add_package_dep(
                        &proj_id,
                        Some(&workload_id),
                        "cargo",
                        dep_name,
                        version,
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
    result: &mut ProjectDiscoveryResult,
    seen_project_ids: &mut FxHashSet<String>,
    seen_workload_ids: &mut FxHashSet<String>,
    seen_packages: &mut FxHashSet<String>,
    pending_deps: &mut Vec<(String, String)>,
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

    let has_ts = val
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
    if let Some(fw) = detect_js_framework(&val) {
        set_project_framework(&mut result.nodes, &proj_id, &workload_id, fw);
    }

    // Materialize build/lifecycle script EntryPoints from `package.json` `"scripts"` (matching C# `TypeScriptProjectParser.Manifest.cs`).
    if let Some(scripts) = val.get("scripts").and_then(|v| v.as_object()) {
        for script_name in ["postinstall", "preinstall", "prepare", "build", "compile"] {
            if scripts.contains_key(script_name) {
                let ep_id = ids::entrypoint_id(&proj_id, "script", script_name);
                result.nodes.push(
                    ExtractedNode::new(&ep_id, NodeKind::EntryPoint, script_name)
                        .with_path(rel_path)
                        .with_file_path(rel_path)
                        .with_prop("entrypoint_kind", "npm_script"),
                );
                result.edges.push(ExtractedEdge::new(
                    &proj_id,
                    &ep_id,
                    RelationshipKind::HasEntrypoint,
                ));
                break;
            }
        }
    }

    // Materialize project-scoped `Database` nodes for projects declaring database driver/ORM dependencies
    // (matching C# `PostIndexAnalyzer.Databases`).
    let has_dep_matching = |pred: fn(&str) -> bool| {
        ["dependencies", "devDependencies"].iter().any(|sec| {
            val.get(*sec)
                .and_then(|v| v.as_object())
                .is_some_and(|m| m.keys().any(|k| pred(k)))
        })
    };
    let db_engine: Option<&str> = if has_dep_matching(|k| {
        k == "pg"
            || k == "typeorm"
            || k == "@nestjs/typeorm"
            || k.ends_with("-typeorm")
            || k.ends_with("-database")
    }) {
        Some("PostgreSQL")
    } else if has_dep_matching(|k| k == "mysql2" || k == "mysql") {
        Some("MySQL")
    } else if has_dep_matching(|k| k == "@google-cloud/bigquery") {
        Some("BigQuery")
    } else {
        None
    };
    if let Some(engine) = db_engine {
        let db_name = format!("{engine}.{name}");
        let db_id = ids::database_id(engine, &name);
        result.nodes.push(
            ExtractedNode::new(&db_id, NodeKind::Database, &db_name)
                .with_prop("engine", engine)
                .with_prop("schema", name.as_str())
                .with_prop("from_manifest", true),
        );
        result.edges.push(ExtractedEdge::new(
            &proj_id,
            &db_id,
            RelationshipKind::UsesDb,
        ));
    }

    for (section, scope) in [
        ("dependencies", "runtime"),
        ("devDependencies", "dev"),
        ("peerDependencies", "peer"),
        ("optionalDependencies", "optional"),
    ] {
        if let Some(obj) = val.get(section).and_then(|v| v.as_object()) {
            for (dep_name, dep_ver) in obj {
                let ver_str = dep_ver.as_str();
                if let Some(v) = ver_str
                    && let Some(rel_target) = v
                        .strip_prefix("file:")
                        .or_else(|| v.strip_prefix("workspace:"))
                    {
                        if rel_target.starts_with('.') || rel_target.starts_with('/') {
                            let target_dir = resolve_relative_dir(rel_dir, rel_target);
                            pending_deps.push((proj_id.clone(), target_dir));
                        } else {
                            pending_deps.push((proj_id.clone(), dep_name.clone()));
                        }
                        continue;
                    }
                // Record runtime/optional dependencies (and dev/peer for test suites) as candidate local project deps.
                if matches!(section, "dependencies" | "optionalDependencies")
                    || role == NodeKind::TestSuite
                {
                    pending_deps.push((proj_id.clone(), dep_name.clone()));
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
    pending_deps: &mut Vec<(String, String)>,
) {
    let mut module_name = dir_basename(rel_dir).to_owned();
    let mut in_require_block = false;
    let mut requires: Vec<(String, String)> = Vec::new();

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

    for (pkg, ver) in requires {
        pending_deps.push((proj_id.clone(), pkg.clone()));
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

pub(super) fn parse_pyproject_toml(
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
    let name = raw_pkg_name
        .unwrap_or_else(|| dir_basename(rel_dir))
        .to_owned();

    let proj_id = ids::project_id(rel_dir);
    let role = NodeKind::Library;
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

    let mut add_py_dep_array = |arr: &[toml::Value], scope: &str| {
        for dep in arr {
            if let Some(spec) = dep.as_str() {
                let pkg = spec
                    .split(['=', '>', '<', '~', '!', ';', '[', ' '])
                    .next()
                    .unwrap_or("")
                    .trim();
                if !pkg.is_empty() {
                    add_package_dep(
                        &proj_id,
                        Some(&workload_id),
                        "pypi",
                        pkg,
                        None,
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
            add_py_dep_array(arr, "optional");
        }
    }
    if let Some(groups) = val.get("dependency-groups").and_then(|t| t.as_table()) {
        for arr in groups.values().filter_map(|v| v.as_array()) {
            add_py_dep_array(arr, "dev");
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

pub(super) fn parse_gradle(
    rel_path: &str,
    rel_dir: &str,
    content: &str,
    result: &mut ProjectDiscoveryResult,
    seen_project_ids: &mut FxHashSet<String>,
    seen_workload_ids: &mut FxHashSet<String>,
    seen_packages: &mut FxHashSet<String>,
) {
    let name = dir_basename(rel_dir).to_owned();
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
            && let Some(quoted) = extract_quoted_string(line) {
                let mut parts = quoted.splitn(3, ':');
                if let (Some(g), Some(a)) = (parts.next(), parts.next()) {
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

fn set_project_framework(
    nodes: &mut [ExtractedNode],
    proj_id: &str,
    workload_id: &str,
    framework: &str,
) {
    for n in nodes.iter_mut().rev().take(6) {
        if n.id == proj_id || n.id == workload_id {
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
    if has("@nestjs/core") || has("@nestjs/common") {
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



