//! Stage 2 (`Rearchitect`): reshapes a [`ServiceBlueprint`] using a declarative
//! [`RearchitectSpec`] while enforcing 100% contract/symbol accounting and DAG acyclicity.

use std::collections::{BTreeMap, BTreeSet};

use crate::error::{BlueprintError, Result};
use crate::extract::{build_topological_units, can_reach, slugify};
use crate::models::{
    BlueprintModule, ConceptSpineEntry, ParityItemStatus, RearchitectSpec, ServiceBlueprint,
};

/// Applies `spec` to `bp`, validating that:
/// 1. No symbol or contract is silently lost (`active + dropped == original_total`).
/// 2. Every explicit drop rule provides a non-empty `reason`.
/// 3. The resulting target module dependency graph is strictly acyclic (DAG).
pub fn rearchitect_blueprint(bp: &mut ServiceBlueprint, spec: &RearchitectSpec) -> Result<()> {
    let orig_symbol_count = bp.contracts.public_symbols.len();
    let orig_endpoint_count = bp.contracts.endpoints.len();

    // Validate drop rules require non-empty human rationale
    for dr in &spec.drop_symbols {
        if dr.pattern.trim().is_empty() || dr.reason.trim().is_empty() {
            return Err(BlueprintError::AccountingViolation(
                "drop_symbols rules must specify both non-empty 'pattern' and 'reason'".to_owned(),
            ));
        }
    }

    if let Some(ref lang) = spec.target_language {
        bp.target.language.clone_from(lang);
        for m in &mut bp.modules {
            m.language.clone_from(lang);
        }
    }
    if let Some(ref notes) = spec.notes {
        bp.target.notes = Some(notes.clone());
    }

    // 1. Direct module renames
    if !spec.rename_modules.is_empty() {
        for m in &mut bp.modules {
            if let Some(new_name) = spec.rename_modules.get(&m.name) {
                m.name.clone_from(new_name);
                m.rel_dir = default_module_dir(&bp.target.language, new_name);
            }
            m.allowed_deps = m
                .allowed_deps
                .iter()
                .map(|d| spec.rename_modules.get(d).cloned().unwrap_or_else(|| d.clone()))
                .collect();
        }
        remap_owner_names(bp, &spec.rename_modules);
    }

    // 2. Module merges (`[A, B] -> C`)
    for merge in &spec.merge_modules {
        let mut merge_map = BTreeMap::new();
        let mut combined_deps = BTreeSet::new();
        let mut combined_sources = BTreeSet::new();
        for src in &merge.sources {
            merge_map.insert(src.clone(), merge.into.clone());
        }
        bp.modules.retain(|m| {
            if merge.sources.contains(&m.name) && m.name != merge.into {
                for sp in &m.source_projects {
                    combined_sources.insert(sp.clone());
                }
                for d in &m.allowed_deps {
                    let mapped = merge_map.get(d).cloned().unwrap_or_else(|| d.clone());
                    if mapped != merge.into {
                        combined_deps.insert(mapped);
                    }
                }
                false
            } else {
                true
            }
        });
        if let Some(existing) = bp.modules.iter_mut().find(|m| m.name == merge.into) {
            for sp in combined_sources {
                if !existing.source_projects.contains(&sp) {
                    existing.source_projects.push(sp);
                }
            }
            for d in combined_deps {
                if !existing.allowed_deps.contains(&d) && d != existing.name {
                    existing.allowed_deps.push(d);
                }
            }
        } else {
            bp.modules.push(BlueprintModule {
                name: merge.into.clone(),
                role: merge.role.clone().unwrap_or_else(|| "Library".to_owned()),
                language: bp.target.language.clone(),
                rel_dir: merge
                    .rel_dir
                    .clone()
                    .unwrap_or_else(|| default_module_dir(&bp.target.language, &merge.into)),
                source_projects: combined_sources.into_iter().collect(),
                allowed_deps: combined_deps.into_iter().collect(),
                symbol_count: 0,
            });
        }
        remap_owner_names(bp, &merge_map);
    }

    // 3. Module splits (e.g. `parsers -> [ce-parsers-oop, ce-parsers-procedural, ...]`)
    for split in &spec.split_modules {
        let orig_deps = bp
            .modules
            .iter()
            .find(|m| m.name == split.source)
            .map(|m| m.allowed_deps.clone())
            .unwrap_or_default();

        // Ensure all destination modules exist
        let mut dest_mods: Vec<(String, Option<String>)> = split
            .routes
            .iter()
            .map(|r| (r.target_module.clone(), r.role.clone()))
            .collect();
        dest_mods.push((split.fallback_module.clone(), None));

        for (dname, drole) in dest_mods {
            if !bp.modules.iter().any(|m| m.name == dname) {
                bp.modules.push(BlueprintModule {
                    name: dname.clone(),
                    role: drole.unwrap_or_else(|| "Library".to_owned()),
                    language: bp.target.language.clone(),
                    rel_dir: default_module_dir(&bp.target.language, &dname),
                    source_projects: vec![split.source.clone()],
                    allowed_deps: orig_deps
                        .iter()
                        .filter(|&d| d != &split.source && d != &dname)
                        .cloned()
                        .collect(),
                    symbol_count: 0,
                });
            }
        }

        // Route symbols, endpoints, entry_points, and spine items out of `split.source`
        for sym in &mut bp.contracts.public_symbols {
            if sym.module == split.source {
                sym.module = route_split_item(
                    sym.file_path.as_deref().unwrap_or(""),
                    &sym.name,
                    split,
                );
            }
        }
        for ep in &mut bp.contracts.endpoints {
            if ep.module == split.source {
                ep.module = route_split_item(&ep.route, ep.handler.as_deref().unwrap_or(""), split);
            }
        }
        for entry in &mut bp.contracts.entry_points {
            if entry.module == split.source {
                entry.module = route_split_item("", &entry.name, split);
            }
        }
        for sp in &mut bp.spine {
            if sp.module == split.source {
                sp.module = route_split_item("", &sp.name, split);
            }
        }

        // Remove original split source if distinct from fallback/targets
        let keep_source = split.fallback_module == split.source
            || split.routes.iter().any(|r| r.target_module == split.source);
        if !keep_source {
            bp.modules.retain(|m| m.name != split.source);
            for m in &mut bp.modules {
                m.allowed_deps.retain(|d| d != &split.source);
            }
        }
    }

    // 4. Add net-new architectural modules / mandatory spine concepts (e.g. `ce-uast`)
    for added in &spec.add_modules {
        if let Some(existing) = bp.modules.iter_mut().find(|m| m.name == added.name) {
            existing.role.clone_from(&added.role);
            existing.rel_dir.clone_from(&added.rel_dir);
            if !added.allowed_deps.is_empty() {
                existing.allowed_deps.clone_from(&added.allowed_deps);
            }
        } else {
            bp.modules.push(BlueprintModule {
                name: added.name.clone(),
                role: added.role.clone(),
                language: bp.target.language.clone(),
                rel_dir: added.rel_dir.clone(),
                source_projects: Vec::new(),
                allowed_deps: added.allowed_deps.clone(),
                symbol_count: 0,
            });
        }
        if added.required_in_spine && !bp.spine.iter().any(|s| s.name == added.name) {
            bp.spine.push(ConceptSpineEntry {
                name: added.name.clone(),
                kind: "Module".to_owned(),
                module: added.name.clone(),
                source_fan_in: 1,
                source_fan_out: added.allowed_deps.len(),
                upstream_modules: Vec::new(),
                downstream_modules: added.allowed_deps.clone(),
                required: true,
                status: ParityItemStatus::Pending,
            });
        }
    }

    // 5. Override allowed_deps & append layer_rules
    for (mod_name, deps) in &spec.allowed_deps {
        if let Some(m) = bp.modules.iter_mut().find(|m| &m.name == mod_name) {
            m.allowed_deps = deps.iter().filter(|&d| d != mod_name).cloned().collect();
        }
    }
    for rule in &spec.layer_rules {
        if !bp.layer_rules.iter().any(|r| r.id == rule.id) {
            bp.layer_rules.push(rule.clone());
        }
    }

    // 6. Apply explicit documented symbol/endpoint drops
    for dr in &spec.drop_symbols {
        let pat = dr.pattern.to_ascii_lowercase();
        for sym in &mut bp.contracts.public_symbols {
            if sym.name.to_ascii_lowercase().contains(&pat)
                || sym.symbol_id.to_ascii_lowercase().contains(&pat)
            {
                sym.status = ParityItemStatus::Dropped;
                sym.drop_reason = Some(dr.reason.clone());
            }
        }
        for ep in &mut bp.contracts.endpoints {
            if ep.route.to_ascii_lowercase().contains(&pat) {
                ep.status = ParityItemStatus::Dropped;
                ep.drop_reason = Some(dr.reason.clone());
            }
        }
    }

    // 7. Recompute per-module symbol counts & verify 100% accounting invariant
    let valid_mod_names: BTreeSet<String> = bp.modules.iter().map(|m| m.name.clone()).collect();
    for sym in &bp.contracts.public_symbols {
        if sym.status != ParityItemStatus::Dropped && !valid_mod_names.contains(&sym.module) {
            return Err(BlueprintError::AccountingViolation(format!(
                "symbol '{}' assigned to non-existent target module '{}'",
                sym.name, sym.module
            )));
        }
    }
    if bp.contracts.public_symbols.len() != orig_symbol_count
        || bp.contracts.endpoints.len() != orig_endpoint_count
    {
        return Err(BlueprintError::AccountingViolation(
            "contract count changed during rearchitecting".to_owned(),
        ));
    }

    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for sym in &bp.contracts.public_symbols {
        if sym.status != ParityItemStatus::Dropped {
            *counts.entry(sym.module.clone()).or_insert(0) += 1;
        }
    }
    for m in &mut bp.modules {
        m.symbol_count = counts.get(&m.name).copied().unwrap_or(0);
    }

    // 8. Verify target module graph is strictly acyclic (DAG)
    verify_module_dag(&bp.modules)?;

    // 9. Rebuild bottom-up WorkUnits on the new target architecture
    bp.units = build_topological_units(&bp.modules, &bp.contracts, 12);
    Ok(())
}

fn verify_module_dag(modules: &[BlueprintModule]) -> Result<()> {
    let mut adj: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for m in modules {
        for dep in &m.allowed_deps {
            if can_reach(dep, &m.name, &adj) {
                return Err(BlueprintError::ModuleCycle(format!(
                    "{} -> {} creates a circular dependency",
                    m.name, dep
                )));
            }
            adj.entry(m.name.clone()).or_default().insert(dep.clone());
        }
    }
    Ok(())
}

fn remap_owner_names(bp: &mut ServiceBlueprint, map: &BTreeMap<String, String>) {
    for m in &mut bp.modules {
        m.allowed_deps = m
            .allowed_deps
            .iter()
            .map(|d| map.get(d).cloned().unwrap_or_else(|| d.clone()))
            .filter(|d| d != &m.name)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
    }
    for sym in &mut bp.contracts.public_symbols {
        if let Some(n) = map.get(&sym.module) {
            sym.module.clone_from(n);
        }
    }
    for ep in &mut bp.contracts.endpoints {
        if let Some(n) = map.get(&ep.module) {
            ep.module.clone_from(n);
        }
    }
    for entry in &mut bp.contracts.entry_points {
        if let Some(n) = map.get(&entry.module) {
            entry.module.clone_from(n);
        }
    }
    for sp in &mut bp.spine {
        if let Some(n) = map.get(&sp.module) {
            sp.module.clone_from(n);
        }
        if sp.kind == "Module"
            && let Some(n) = map.get(&sp.name)
        {
            sp.name.clone_from(n);
        }
    }
}

fn route_split_item(path: &str, symbol: &str, split: &crate::models::ModuleSplitRule) -> String {
    let p_low = path.to_ascii_lowercase();
    let s_low = symbol.to_ascii_lowercase();
    for r in &split.routes {
        let path_ok = r
            .path_contains
            .as_ref()
            .is_some_and(|pat| p_low.contains(&pat.to_ascii_lowercase()));
        let sym_ok = r
            .symbol_contains
            .as_ref()
            .is_some_and(|pat| s_low.contains(&pat.to_ascii_lowercase()));
        if path_ok || sym_ok {
            return r.target_module.clone();
        }
    }
    split.fallback_module.clone()
}

pub(crate) fn default_module_dir(target_lang: &str, mod_name: &str) -> String {
    let slug = slugify(mod_name);
    match target_lang.to_ascii_lowercase().as_str() {
        "rust" | "rs" => format!("crates/{slug}"),
        "csharp" | "c#" | "cs" => format!("src/{mod_name}"),
        "go" | "golang" => format!("internal/{slug}"),
        "typescript" | "ts" => format!("packages/{slug}"),
        "python" | "py" => format!("src/{}", slug.replace('-', "_")),
        _ => format!("modules/{slug}"),
    }
}
