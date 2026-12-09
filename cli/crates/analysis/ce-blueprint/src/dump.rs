//! Stage 3 (`Dump`): materializes the target workspace skeleton, compiler-enforced module
//! manifests, SIG architectural boundary gates, `.codeexplorer/blueprint.yaml`, and
//! `BLUEPRINT_MAP.md`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use ce_gates::{
    GateCategory, GateRatchetSettings, GateSerializer, GateSeverity, InvariantDimension,
    InvariantScope, SemanticGate,
};

use crate::error::Result;
use crate::extract::slugify;
use crate::models::{BlueprintModule, ParityItemStatus, ServiceBlueprint};

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct DumpSummary {
    pub blueprint_yaml_path: String,
    pub map_markdown_path: String,
    pub generated_gates: Vec<String>,
    pub scaffolded_files: Vec<String>,
}

/// Writes `.codeexplorer/blueprint.yaml`, auto-generated SIG gates, `BLUEPRINT_MAP.md`,
/// and per-module build manifests & contract checklists into `target_dir`.
pub fn dump_blueprint_structure(
    bp: &mut ServiceBlueprint,
    target_dir: &Path,
    overwrite_stubs: bool,
) -> Result<DumpSummary> {
    fs::create_dir_all(target_dir)?;
    bp.target.workspace_path = Some(target_dir.display().to_string());

    let ce_dir = target_dir.join(".codeexplorer");
    let gates_dir = ce_dir.join("gates").join("architectural");
    fs::create_dir_all(&gates_dir)?;

    let mut summary = DumpSummary::default();

    // 1. Persist `.codeexplorer/blueprint.yaml`
    let bp_path = ce_dir.join("blueprint.yaml");
    save_blueprint_file(bp, &bp_path)?;
    summary.blueprint_yaml_path = bp_path.display().to_string();

    // 2. Generate SIG architectural boundary & anti-leak gates
    for gate in build_sig_gates(bp) {
        let fname = format!("{}.yaml", slugify(&gate.id));
        let gpath = gates_dir.join(fname);
        let yaml = GateSerializer::serialize_gate(&gate)?;
        fs::write(&gpath, yaml)?;
        summary.generated_gates.push(gpath.display().to_string());
    }

    // 3. Render `BLUEPRINT_MAP.md`
    let map_path = target_dir.join("BLUEPRINT_MAP.md");
    fs::write(&map_path, render_blueprint_markdown(bp))?;
    summary.map_markdown_path = map_path.display().to_string();

    // 4. Scaffold target language workspace & module skeletons
    let lang = bp.target.language.to_ascii_lowercase();
    match lang.as_str() {
        "rust" | "rs" => scaffold_rust_workspace(bp, target_dir, overwrite_stubs, &mut summary)?,
        "csharp" | "c#" | "cs" => {
            scaffold_csharp_workspace(bp, target_dir, overwrite_stubs, &mut summary)?;
        }
        _ => scaffold_generic_workspace(bp, target_dir, overwrite_stubs, &mut summary)?,
    }

    Ok(summary)
}

pub fn save_blueprint_file(bp: &ServiceBlueprint, path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let yaml = serde_yaml::to_string(bp)?;
    fs::write(path, yaml)?;
    Ok(())
}

pub fn load_blueprint_file(path: &Path) -> Result<ServiceBlueprint> {
    let raw = fs::read_to_string(path)?;
    Ok(serde_yaml::from_str(&raw)?)
}

fn build_sig_gates(bp: &ServiceBlueprint) -> Vec<SemanticGate> {
    let mut gates = Vec::new();

    for rule in &bp.layer_rules {
        if !rule.forbidden_to_modules.is_empty() {
            let list = rule
                .forbidden_to_modules
                .iter()
                .map(|m| format!("'{}'", m.to_ascii_lowercase().replace('\'', "")))
                .collect::<Vec<_>>()
                .join(", ");
            let from_low = rule.from_module.to_ascii_lowercase().replace('\'', "");
            let query = format!(
                "MATCH (src:Project)-[r:DEPENDS_ON]->(tgt:Project) \
                 WHERE toLower(src.name) = '{from_low}' AND toLower(tgt.name) IN [{list}] \
                 RETURN src, r, tgt"
            );
            gates.push(SemanticGate {
                id: format!("SIG-BP-{}", rule.id.to_ascii_uppercase()),
                category: GateCategory::Architectural,
                platform: "All".to_owned(),
                scope: InvariantScope::Module,
                dimension: InvariantDimension::Boundaries,
                name: format!("Layer boundary: {}", rule.id),
                severity: GateSeverity::Error,
                description: Some(rule.rationale.clone()),
                remediation: Some(format!(
                    "Route '{}' through an approved abstraction instead of depending on {:?}.",
                    rule.from_module, rule.forbidden_to_modules
                )),
                message: Some(format!(
                    "Forbidden dependency from '{}' to '{{tgt.name}}': {}",
                    rule.from_module, rule.rationale
                )),
                target: None,
                thresholds: None,
                query,
                ratchet: GateRatchetSettings {
                    enabled: false,
                    baseline: None,
                },
                parameters: BTreeMap::new(),
                source: "Blueprint".to_owned(),
            });
        }

        for (idx, pat) in rule.forbidden_symbol_patterns.iter().enumerate() {
            let pat_clean = pat.to_ascii_lowercase().replace('\'', "");
            let from_dir = bp
                .modules
                .iter()
                .find(|m| m.name.eq_ignore_ascii_case(&rule.from_module))
                .map_or_else(
                    || rule.from_module.to_ascii_lowercase(),
                    |m| m.rel_dir.to_ascii_lowercase(),
                )
                .replace('\'', "");
            let query = format!(
                "MATCH (s:Function) \
                 WHERE toLower(s.file_path) CONTAINS '{from_dir}' \
                   AND toLower(s.name) CONTAINS '{pat_clean}' \
                 RETURN s"
            );
            gates.push(SemanticGate {
                id: format!("SIG-BP-{}-LEAK-{}", rule.id.to_ascii_uppercase(), idx + 1),
                category: GateCategory::Architectural,
                platform: "All".to_owned(),
                scope: InvariantScope::Class,
                dimension: InvariantDimension::Boundaries,
                name: format!("Anti-abstraction-leak: {} ({pat})", rule.id),
                severity: GateSeverity::Error,
                description: Some(rule.rationale.clone()),
                remediation: Some(format!(
                    "Move '{pat}' handling out of '{}' into the dedicated extension contract.",
                    rule.from_module
                )),
                message: Some(format!(
                    "Abstraction leak '{{s.name}}' inside '{}': {}",
                    rule.from_module, rule.rationale
                )),
                target: None,
                thresholds: None,
                query,
                ratchet: GateRatchetSettings {
                    enabled: false,
                    baseline: None,
                },
                parameters: BTreeMap::new(),
                source: "Blueprint".to_owned(),
            });
        }
    }

    gates
}

fn scaffold_rust_workspace(
    bp: &ServiceBlueprint,
    target_dir: &Path,
    overwrite_stubs: bool,
    summary: &mut DumpSummary,
) -> Result<()> {
    let root_cargo = target_dir.join("Cargo.toml");
    if !root_cargo.exists() || overwrite_stubs {
        let members = bp
            .modules
            .iter()
            .map(|m| format!("    \"{}\",", m.rel_dir.replace('\\', "/")))
            .collect::<Vec<_>>()
            .join("\n");
        let content = format!(
            "[workspace]\nresolver = \"2\"\nmembers = [\n{members}\n]\n\n\
             [workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n"
        );
        fs::write(&root_cargo, content)?;
        summary.scaffolded_files.push(root_cargo.display().to_string());
    }

    let mod_by_name: BTreeMap<&str, &BlueprintModule> =
        bp.modules.iter().map(|m| (m.name.as_str(), m)).collect();

    for m in &bp.modules {
        let mod_dir = target_dir.join(&m.rel_dir);
        let src_dir = mod_dir.join("src");
        fs::create_dir_all(&src_dir)?;

        let cargo_path = mod_dir.join("Cargo.toml");
        if !cargo_path.exists() || overwrite_stubs {
            let pkg_name = slugify(&m.name);
            let mut deps_block = String::new();
            for dep in &m.allowed_deps {
                if let Some(&dep_mod) = mod_by_name.get(dep.as_str()) {
                    let dep_pkg = slugify(&dep_mod.name);
                    let rel = compute_rel_path(&m.rel_dir, &dep_mod.rel_dir);
                    let _ = writeln!(deps_block, "{dep_pkg} = {{ path = \"{rel}\" }}");
                }
            }
            let cargo_toml = format!(
                "[package]\nname = \"{pkg_name}\"\nversion.workspace = true\nedition.workspace = true\n\n\
                 [dependencies]\n{deps_block}"
            );
            fs::write(&cargo_path, cargo_toml)?;
            summary.scaffolded_files.push(cargo_path.display().to_string());
        }

        let is_bin = matches!(m.role.as_str(), "CliTool" | "Service" | "App" | "Worker");
        let entry_file = src_dir.join(if is_bin { "main.rs" } else { "lib.rs" });
        if !entry_file.exists() || overwrite_stubs {
            let mut stub = render_module_checklist_comment(bp, m, "//!");
            if is_bin {
                stub.push_str("\nfn main() {\n    // UNIMPLEMENTED_BLUEPRINT_STUB\n}\n");
            } else {
                stub.push_str("\n// UNIMPLEMENTED_BLUEPRINT_STUB\n");
            }
            fs::write(&entry_file, stub)?;
            summary.scaffolded_files.push(entry_file.display().to_string());
        }
    }

    Ok(())
}

fn scaffold_csharp_workspace(
    bp: &ServiceBlueprint,
    target_dir: &Path,
    overwrite_stubs: bool,
    summary: &mut DumpSummary,
) -> Result<()> {
    let mod_by_name: BTreeMap<&str, &BlueprintModule> =
        bp.modules.iter().map(|m| (m.name.as_str(), m)).collect();

    for m in &bp.modules {
        let mod_dir = target_dir.join(&m.rel_dir);
        fs::create_dir_all(&mod_dir)?;
        let csproj = mod_dir.join(format!("{}.csproj", m.name));
        if !csproj.exists() || overwrite_stubs {
            let sdk = if m.role == "Service" {
                "Microsoft.NET.Sdk.Web"
            } else {
                "Microsoft.NET.Sdk"
            };
            let mut refs = String::new();
            for dep in &m.allowed_deps {
                if let Some(&dep_mod) = mod_by_name.get(dep.as_str()) {
                    let rel = compute_rel_path(&m.rel_dir, &dep_mod.rel_dir);
                    let _ = writeln!(
                        refs,
                        "    <ProjectReference Include=\"{rel}/{}.csproj\" />",
                        dep_mod.name
                    );
                }
            }
            let xml = format!(
                "<Project Sdk=\"{sdk}\">\n  <PropertyGroup>\n    <TargetFramework>net9.0</TargetFramework>\n  </PropertyGroup>\n  <ItemGroup>\n{refs}  </ItemGroup>\n</Project>\n"
            );
            fs::write(&csproj, xml)?;
            summary.scaffolded_files.push(csproj.display().to_string());
        }

        let stub_cs = mod_dir.join("BlueprintContracts.cs");
        if !stub_cs.exists() || overwrite_stubs {
            let mut stub = render_module_checklist_comment(bp, m, "//");
            stub.push_str("\n// UNIMPLEMENTED_BLUEPRINT_STUB\n");
            fs::write(&stub_cs, stub)?;
            summary.scaffolded_files.push(stub_cs.display().to_string());
        }
    }
    Ok(())
}

fn scaffold_generic_workspace(
    bp: &ServiceBlueprint,
    target_dir: &Path,
    overwrite_stubs: bool,
    summary: &mut DumpSummary,
) -> Result<()> {
    for m in &bp.modules {
        let mod_dir = target_dir.join(&m.rel_dir);
        fs::create_dir_all(&mod_dir)?;
        let checklist = mod_dir.join("BLUEPRINT_UNIT.md");
        if !checklist.exists() || overwrite_stubs {
            let body = render_module_checklist_comment(bp, m, "#");
            fs::write(&checklist, body)?;
            summary.scaffolded_files.push(checklist.display().to_string());
        }
    }
    Ok(())
}

fn render_module_checklist_comment(
    bp: &ServiceBlueprint,
    m: &BlueprintModule,
    prefix: &str,
) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{prefix} Module: {} (role: {}, allowed_deps: {:?})",
        m.name, m.role, m.allowed_deps
    );
    let mod_units: Vec<&str> = bp
        .units
        .iter()
        .filter(|u| u.module == m.name)
        .map(|u| u.id.as_str())
        .collect();
    let _ = writeln!(out, "{prefix} WorkUnits: {mod_units:?}");

    for ep in bp
        .contracts
        .endpoints
        .iter()
        .filter(|e| e.module == m.name && e.status != ParityItemStatus::Dropped)
    {
        let _ = writeln!(
            out,
            "{prefix} ENDPOINT CONTRACT: {} {} (tables={:?}, topics={:?})",
            ep.method, ep.route, ep.tables, ep.topics
        );
    }
    for sym in bp
        .contracts
        .public_symbols
        .iter()
        .filter(|s| s.module == m.name && s.status != ParityItemStatus::Dropped)
        .take(40)
    {
        let _ = writeln!(
            out,
            "{prefix} SYMBOL CONTRACT: {} {} (params={}, cc={}, calls={})",
            sym.kind, sym.name, sym.parameter_count, sym.complexity, sym.call_out_count
        );
    }
    out
}

pub fn render_blueprint_markdown(bp: &ServiceBlueprint) -> String {
    let mut md = String::with_capacity(4096);
    let _ = writeln!(
        md,
        "# Service Blueprint: `{}` -> `{}`\n",
        bp.source.workspace_name, bp.target.language
    );
    let _ = writeln!(
        md,
        "- **Source**: `{}` ({} files, {} nodes, {} edges)",
        bp.source.db_path, bp.source.total_files, bp.source.total_nodes, bp.source.total_edges
    );
    let _ = writeln!(md, "- **Target Modules**: {}", bp.modules.len());
    let _ = writeln!(md, "- **Spine Concepts (Must Not Drop/Bypass)**: {}", bp.spine.len());
    let _ = writeln!(
        md,
        "- **Contracts**: {} endpoints, {} entry points, {} tables, {} topics, {} public symbols",
        bp.contracts.endpoints.len(),
        bp.contracts.entry_points.len(),
        bp.contracts.tables.len(),
        bp.contracts.topics.len(),
        bp.contracts.public_symbols.len()
    );
    let _ = writeln!(md, "- **Topological Work Units**: {}\n", bp.units.len());

    let _ = writeln!(md, "## Module Architecture DAG\n\n```mermaid\nflowchart TD");
    for m in &bp.modules {
        let id = slugify(&m.name);
        let _ = writeln!(md, "    {id}[\"{} ({})\"]", m.name, m.role);
        for dep in &m.allowed_deps {
            let dep_id = slugify(dep);
            let _ = writeln!(md, "    {id} --> {dep_id}");
        }
    }
    let _ = writeln!(md, "```\n");

    if !bp.spine.is_empty() {
        let _ = writeln!(
            md,
            "## Conceptual Spine (Mandatory Architectural Hubs)\n\n\
             | Concept | Kind | Target Module | Source Fan-In | Source Fan-Out | Status |\n\
             |---|---|---|---:|---:|---|"
        );
        for s in &bp.spine {
            let _ = writeln!(
                md,
                "| `{}` | {} | `{}` | {} | {} | `{:?}` |",
                s.name, s.kind, s.module, s.source_fan_in, s.source_fan_out, s.status
            );
        }
        md.push('\n');
    }

    let _ = writeln!(
        md,
        "## Bottom-Up Implementation Queue (`Work Units`)\n\n\
         | Order | Unit ID | Module | Symbols | Complexity | Prerequisites | Status |\n\
         |---:|---|---|---:|---:|---|---|"
    );
    for u in &bp.units {
        let deps = if u.depends_on.is_empty() {
            "-".to_owned()
        } else {
            u.depends_on.join(", ")
        };
        let _ = writeln!(
            md,
            "| {} | `{}` | `{}` | {} | {} | {} | `{:?}` |",
            u.order,
            u.id,
            u.module,
            u.symbols.len(),
            u.source_complexity,
            deps,
            u.status
        );
    }

    md
}

fn compute_rel_path(from_dir: &str, to_dir: &str) -> String {
    let from_parts: Vec<&str> = from_dir
        .split(['/', '\\'])
        .filter(|s| !s.is_empty())
        .collect();
    let to_parts: Vec<&str> = to_dir
        .split(['/', '\\'])
        .filter(|s| !s.is_empty())
        .collect();
    let mut common = 0;
    while common < from_parts.len()
        && common < to_parts.len()
        && from_parts[common] == to_parts[common]
    {
        common += 1;
    }
    let mut rel = vec![".."; from_parts.len() - common];
    for &p in &to_parts[common..] {
        rel.push(p);
    }
    if rel.is_empty() {
        ".".to_owned()
    } else {
        rel.join("/")
    }
}
