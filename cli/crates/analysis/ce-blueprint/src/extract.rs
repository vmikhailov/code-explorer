//! Stage 1 (`Extract`): builds a [`ServiceBlueprint`] from a scanned `GraphStore`.

use std::collections::{BTreeMap, BTreeSet};

use ce_ontology::NodeKind;
use ce_storage::{BlueprintGraphSnapshot, GraphStore};

use crate::error::Result;
use crate::models::{
    BLUEPRINT_SCHEMA_VERSION, BlueprintContracts, BlueprintModule, BlueprintSourceMeta,
    BlueprintTargetMeta, ConceptSpineEntry, DataContract, EndpointContract, EntryPointContract,
    ParityItemStatus, PublicSymbolContract, ServiceBlueprint, UnitStatus, WorkUnit,
};

const MAX_SYMBOLS_PER_UNIT: usize = 12;

/// Options controlling [`extract_blueprint`].
#[derive(Debug, Clone)]
pub struct ExtractOptions {
    pub target_language: Option<String>,
    pub max_symbols_per_unit: usize,
    pub spine_min_fan_in: usize,
}

impl Default for ExtractOptions {
    fn default() -> Self {
        Self {
            target_language: None,
            max_symbols_per_unit: MAX_SYMBOLS_PER_UNIT,
            spine_min_fan_in: 3,
        }
    }
}

/// Extracts a complete [`ServiceBlueprint`] from an existing `source` [`GraphStore`].
pub fn extract_blueprint(store: &GraphStore, opts: &ExtractOptions) -> Result<ServiceBlueprint> {
    let snap = store.query_blueprint_snapshot()?;
    let db_path = store
        .db_path()
        .map_or_else(|| ":memory:".to_owned(), |p| p.display().to_string());
    Ok(extract_from_snapshot(&snap, &db_path, opts))
}

pub fn extract_from_snapshot(
    snap: &BlueprintGraphSnapshot,
    db_path: &str,
    opts: &ExtractOptions,
) -> ServiceBlueprint {
    let default_lang = snap
        .languages
        .first()
        .cloned()
        .unwrap_or_else(|| "rust".to_owned());
    let target_lang = opts
        .target_language
        .clone()
        .unwrap_or_else(|| default_lang.clone());

    // 1. Consolidate non-test modules (prefer concrete workload roles over generic Project at same path)
    let mut modules = build_initial_modules(snap, &target_lang);

    // Build path -> module_name lookup sorted longest-prefix first
    let mut prefix_table: Vec<(String, String)> = modules
        .iter()
        .map(|m| (normalize_rel(&m.rel_dir), m.name.clone()))
        .collect();
    prefix_table.sort_by_key(|a| std::cmp::Reverse(a.0.len()));
    let fallback_mod = modules
        .first()
        .map_or_else(|| "core".to_owned(), |m| m.name.clone());

    let owner_of = |file_path: &str| -> String {
        let norm = normalize_rel(file_path);
        for (prefix, mname) in &prefix_table {
            if prefix.is_empty() {
                continue;
            }
            if norm == *prefix || norm.starts_with(&format!("{prefix}/")) {
                return mname.clone();
            }
        }
        fallback_mod.clone()
    };

    // 2. Wire allowed_deps from explicit project deps + observed cross-module symbol calls
    let valid_mods: BTreeSet<String> = modules.iter().map(|m| m.name.clone()).collect();
    let mut dep_map: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (from_p, to_p) in &snap.project_deps {
        if from_p != to_p && valid_mods.contains(from_p) && valid_mods.contains(to_p) {
            dep_map
                .entry(from_p.clone())
                .or_default()
                .insert(to_p.clone());
        }
    }
    for sym in &snap.symbols {
        let sym_mod = owner_of(&sym.file_path);
        for callee_fp in &sym.callee_files {
            let callee_mod = owner_of(callee_fp);
            if sym_mod != callee_mod && valid_mods.contains(&callee_mod) {
                dep_map
                    .entry(sym_mod.clone())
                    .or_default()
                    .insert(callee_mod);
            }
        }
    }

    // Break any legacy back-edges so extracted allowed_deps form a valid DAG
    let dag_deps = break_legacy_cycles(&valid_mods, &dep_map);

    // 3. Extract external & public contracts
    let mut contracts = BlueprintContracts {
        external_services: snap.external_services.clone(),
        ..BlueprintContracts::default()
    };

    for ep in &snap.endpoints {
        contracts.endpoints.push(EndpointContract {
            method: ep.method.clone(),
            route: ep.route.clone(),
            module: owner_of(&ep.file_path),
            handler: ep.handler_name.clone(),
            tables: ep.tables.clone(),
            topics: ep.topics.clone(),
            external_services: ep.external_services.clone(),
            status: ParityItemStatus::Pending,
            drop_reason: None,
        });
    }

    for entry in &snap.entry_points {
        contracts.entry_points.push(EntryPointContract {
            name: entry.name.clone(),
            kind: entry.kind_label.clone(),
            module: owner_of(&entry.file_path),
            status: ParityItemStatus::Pending,
            drop_reason: None,
        });
    }

    for dn in &snap.data_nodes {
        let item = DataContract {
            name: dn.name.clone(),
            kind: dn.kind.label().to_owned(),
            writers: dn.writers,
            readers: dn.readers,
            status: ParityItemStatus::Pending,
            drop_reason: None,
        };
        if dn.kind == NodeKind::Topic {
            contracts.topics.push(item);
        } else {
            contracts.tables.push(item);
        }
    }

    let mut sym_count_by_mod: BTreeMap<String, usize> = BTreeMap::new();
    for sym in &snap.symbols {
        let vis = sym.visibility.to_ascii_lowercase();
        if matches!(vis.as_str(), "private" | "file") {
            continue;
        }
        let mod_name = owner_of(&sym.file_path);
        *sym_count_by_mod.entry(mod_name.clone()).or_insert(0) += 1;
        contracts.public_symbols.push(PublicSymbolContract {
            symbol_id: sym.id.clone(),
            name: sym.name.clone(),
            kind: sym.kind.label().to_owned(),
            module: mod_name,
            file_path: (!sym.file_path.is_empty()).then(|| sym.file_path.clone()),
            parameter_count: sym.parameter_names.len(),
            parameters: sym.parameter_names.clone(),
            complexity: sym.complexity,
            call_out_count: sym.call_out_count,
            target_symbol: None,
            status: ParityItemStatus::Pending,
            drop_reason: None,
        });
    }

    for m in &mut modules {
        m.symbol_count = sym_count_by_mod.get(&m.name).copied().unwrap_or(0);
        if let Some(deps) = dag_deps.get(&m.name) {
            m.allowed_deps = deps.iter().cloned().collect();
        }
    }

    // 4. Detect Conceptual Spine Hubs (core cross-module libraries & high-centrality types)
    let spine = detect_spine(snap, &modules, &owner_of, opts.spine_min_fan_in);

    // 5. Build bottom-up topologically sorted WorkUnits
    let units = build_topological_units(
        &modules,
        &contracts,
        opts.max_symbols_per_unit.max(1),
    );

    let ws_name = if snap.workspace_name.is_empty() {
        "service".to_owned()
    } else {
        snap.workspace_name.clone()
    };

    ServiceBlueprint {
        schema_version: BLUEPRINT_SCHEMA_VERSION,
        source: BlueprintSourceMeta {
            workspace_name: ws_name,
            db_path: db_path.to_owned(),
            languages: snap.languages.clone(),
            total_files: snap.total_files,
            total_nodes: snap.total_nodes,
            total_edges: snap.total_edges,
        },
        target: BlueprintTargetMeta {
            language: target_lang,
            workspace_path: None,
            notes: None,
        },
        modules,
        spine,
        contracts,
        layer_rules: Vec::new(),
        units,
    }
}

fn build_initial_modules(snap: &BlueprintGraphSnapshot, target_lang: &str) -> Vec<BlueprintModule> {
    let mut by_name: BTreeMap<String, BlueprintModule> = BTreeMap::new();
    for p in &snap.projects {
        if p.role.eq_ignore_ascii_case("TestSuite") || p.name.is_empty() {
            continue;
        }
        let norm_dir = normalize_rel_dir(&p.path);
        by_name
            .entry(p.name.clone())
            .and_modify(|existing| {
                // Upgrade generic Project role to concrete workload role (Service, Library, CliTool)
                if existing.role == "Project" && p.role != "Project" {
                    existing.role.clone_from(&p.role);
                }
            })
            .or_insert_with(|| BlueprintModule {
                name: p.name.clone(),
                role: if p.role == "Project" {
                    "Library".to_owned()
                } else {
                    p.role.clone()
                },
                language: target_lang.to_owned(),
                rel_dir: if norm_dir.is_empty() {
                    format!("crates/{}", slugify(&p.name))
                } else {
                    norm_dir
                },
                source_projects: vec![p.name.clone()],
                allowed_deps: Vec::new(),
                symbol_count: 0,
            });
    }

    if by_name.is_empty() {
        by_name.insert(
            "core".to_owned(),
            BlueprintModule {
                name: "core".to_owned(),
                role: "Service".to_owned(),
                language: target_lang.to_owned(),
                rel_dir: "src".to_owned(),
                source_projects: vec!["core".to_owned()],
                allowed_deps: Vec::new(),
                symbol_count: 0,
            },
        );
    }

    by_name.into_values().collect()
}

fn detect_spine<F>(
    snap: &BlueprintGraphSnapshot,
    modules: &[BlueprintModule],
    owner_of: &F,
    min_fan_in: usize,
) -> Vec<ConceptSpineEntry>
where
    F: Fn(&str) -> String,
{
    let mut spine = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();

    // A. Module-level hubs: internal modules depended on by >= 2 upstream modules
    let mut inbound_by_mod: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for m in modules {
        for dep in &m.allowed_deps {
            inbound_by_mod
                .entry(dep.clone())
                .or_default()
                .insert(m.name.clone());
        }
    }
    for m in modules {
        let upstreams: Vec<String> = inbound_by_mod
            .get(&m.name)
            .map(|s| s.iter().cloned().collect())
            .unwrap_or_default();
        if upstreams.len() >= 2 && seen.insert(m.name.clone()) {
            spine.push(ConceptSpineEntry {
                name: m.name.clone(),
                kind: "Module".to_owned(),
                module: m.name.clone(),
                source_fan_in: upstreams.len(),
                source_fan_out: m.allowed_deps.len(),
                upstream_modules: upstreams,
                downstream_modules: m.allowed_deps.clone(),
                required: true,
                status: ParityItemStatus::Pending,
            });
        }
    }

    // B. High-centrality Type concepts referenced across modules (or high fan-in >= min_fan_in)
    let mut candidates: Vec<&ce_storage::RawSymbolRow> = snap
        .symbols
        .iter()
        .filter(|s| s.kind == NodeKind::Type && s.fan_in_count >= min_fan_in)
        .collect();
    candidates.sort_by_key(|a| std::cmp::Reverse(a.fan_in_count));

    for sym in candidates.into_iter().take(15) {
        if !seen.insert(sym.name.clone()) {
            continue;
        }
        let mod_name = owner_of(&sym.file_path);
        let up_mods: BTreeSet<String> = sym
            .caller_files
            .iter()
            .map(|fp| owner_of(fp))
            .filter(|m| m != &mod_name)
            .collect();
        let down_mods: BTreeSet<String> = sym
            .callee_files
            .iter()
            .map(|fp| owner_of(fp))
            .filter(|m| m != &mod_name)
            .collect();
        spine.push(ConceptSpineEntry {
            name: sym.name.clone(),
            kind: "Type".to_owned(),
            module: mod_name,
            source_fan_in: sym.fan_in_count,
            source_fan_out: sym.fan_out_count,
            upstream_modules: up_mods.into_iter().collect(),
            downstream_modules: down_mods.into_iter().collect(),
            required: true,
            status: ParityItemStatus::Pending,
        });
    }

    spine
}

/// Computes bottom-up topological module order and slices each module's active contracts/symbols
/// into bounded [`WorkUnit`]s so leaf modules are always implemented before dependents.
pub(crate) fn build_topological_units(
    modules: &[BlueprintModule],
    contracts: &BlueprintContracts,
    max_per_unit: usize,
) -> Vec<WorkUnit> {
    let ordered_mods = topological_module_order(modules);
    let mod_map: BTreeMap<&str, &BlueprintModule> =
        modules.iter().map(|m| (m.name.as_str(), m)).collect();

    let mut last_units_by_mod: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut units = Vec::new();
    let mut order_counter = 1usize;

    for mod_name in ordered_mods {
        let Some(&m) = mod_map.get(mod_name.as_str()) else {
            continue;
        };

        let active_syms: Vec<&PublicSymbolContract> = contracts
            .public_symbols
            .iter()
            .filter(|s| s.module == mod_name && s.status != ParityItemStatus::Dropped)
            .collect();
        let active_eps: Vec<String> = contracts
            .endpoints
            .iter()
            .filter(|e| e.module == mod_name && e.status != ParityItemStatus::Dropped)
            .map(|e| format!("{} {}", e.method, e.route))
            .collect();

        // Prerequisite units: all units from allowed_deps modules
        let mut prereq_units: Vec<String> = Vec::new();
        for dep_mod in &m.allowed_deps {
            if let Some(dep_u) = last_units_by_mod.get(dep_mod) {
                for u in dep_u {
                    if !prereq_units.contains(u) {
                        prereq_units.push(u.clone());
                    }
                }
            }
        }

        let mut mod_unit_ids = Vec::new();
        if active_syms.is_empty() {
            let uid = format!("unit-{:03}-{}", order_counter, slugify(&mod_name));
            units.push(WorkUnit {
                id: uid.clone(),
                order: order_counter,
                module: mod_name.clone(),
                title: format!("Scaffold & contracts for module '{mod_name}'"),
                depends_on: prereq_units,
                symbols: Vec::new(),
                endpoints: active_eps,
                source_complexity: 1,
                source_calls: 0,
                status: UnitStatus::Pending,
            });
            mod_unit_ids.push(uid);
            order_counter += 1;
        } else {
            for (chunk_idx, chunk) in active_syms.chunks(max_per_unit).enumerate() {
                let uid = format!(
                    "unit-{:03}-{}-p{}",
                    order_counter,
                    slugify(&mod_name),
                    chunk_idx + 1
                );
                let deps = if chunk_idx == 0 {
                    prereq_units.clone()
                } else {
                    mod_unit_ids.last().cloned().into_iter().collect()
                };
                let syms: Vec<String> = chunk.iter().map(|s| s.name.clone()).collect();
                let comp: u32 = chunk.iter().map(|s| s.complexity).sum();
                let calls: usize = chunk.iter().map(|s| s.call_out_count).sum();
                let eps = if chunk_idx + 1 == active_syms.chunks(max_per_unit).len() {
                    active_eps.clone()
                } else {
                    Vec::new()
                };
                units.push(WorkUnit {
                    id: uid.clone(),
                    order: order_counter,
                    module: mod_name.clone(),
                    title: format!(
                        "Implement '{mod_name}' batch {} ({} symbols)",
                        chunk_idx + 1,
                        syms.len()
                    ),
                    depends_on: deps,
                    symbols: syms,
                    endpoints: eps,
                    source_complexity: comp,
                    source_calls: calls,
                    status: UnitStatus::Pending,
                });
                mod_unit_ids.push(uid);
                order_counter += 1;
            }
        }
        last_units_by_mod.insert(mod_name, mod_unit_ids);
    }

    units
}

/// Post-order DFS over `allowed_deps` so dependencies appear BEFORE dependents.
pub(crate) fn topological_module_order(modules: &[BlueprintModule]) -> Vec<String> {
    let deps_by_mod: BTreeMap<&str, &[String]> = modules
        .iter()
        .map(|m| (m.name.as_str(), m.allowed_deps.as_slice()))
        .collect();
    let mut visited: BTreeSet<String> = BTreeSet::new();
    let mut order: Vec<String> = Vec::new();

    fn dfs(
        cur: &str,
        deps_by_mod: &BTreeMap<&str, &[String]>,
        visited: &mut BTreeSet<String>,
        order: &mut Vec<String>,
    ) {
        if !visited.insert(cur.to_owned()) {
            return;
        }
        if let Some(&deps) = deps_by_mod.get(cur) {
            for dep in deps {
                if deps_by_mod.contains_key(dep.as_str()) {
                    dfs(dep, deps_by_mod, visited, order);
                }
            }
        }
        order.push(cur.to_owned());
    }

    for m in modules {
        dfs(&m.name, &deps_by_mod, &mut visited, &mut order);
    }
    order
}

fn break_legacy_cycles(
    nodes: &BTreeSet<String>,
    raw_deps: &BTreeMap<String, BTreeSet<String>>,
) -> BTreeMap<String, BTreeSet<String>> {
    // Greedy DAG construction in deterministic order (leaf-heavy modules first)
    let mut sorted_nodes: Vec<&String> = nodes.iter().collect();
    sorted_nodes.sort_by_key(|n| raw_deps.get(*n).map_or(0, BTreeSet::len));

    let mut dag: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for &u in &sorted_nodes {
        if let Some(targets) = raw_deps.get(u) {
            for v in targets {
                if !can_reach(v, u, &dag) {
                    dag.entry(u.clone()).or_default().insert(v.clone());
                }
            }
        }
    }
    dag
}

pub(crate) fn can_reach(
    start: &str,
    goal: &str,
    adj: &BTreeMap<String, BTreeSet<String>>,
) -> bool {
    if start == goal {
        return true;
    }
    let mut seen = BTreeSet::new();
    let mut stack = vec![start];
    while let Some(cur) = stack.pop() {
        if !seen.insert(cur) {
            continue;
        }
        if let Some(nexts) = adj.get(cur) {
            for nxt in nexts {
                if nxt == goal {
                    return true;
                }
                stack.push(nxt.as_str());
            }
        }
    }
    false
}

pub(crate) fn normalize_rel(p: &str) -> String {
    p.replace('\\', "/").trim_matches('/').to_owned()
}

fn normalize_rel_dir(p: &str) -> String {
    let norm = normalize_rel(p);
    // Strip manifest filename if path points to a file (e.g. `src/Api/Api.csproj`)
    if let Some((dir, tail)) = norm.rsplit_once('/') {
        if tail.contains('.') {
            return dir.to_owned();
        }
    } else if norm.contains('.') {
        return String::new();
    }
    norm
}

pub(crate) fn slugify(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut prev_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_end_matches('-').to_owned()
}
