//! Stage 4 (`Follow`): guides and enforces implementation fidelity via
//! [`blueprint_status`], [`next_work_unit`], and [`verify_blueprint`].

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use ce_gates::GateExecutionEngine;
use ce_ontology::NodeKind;
use ce_storage::{BlueprintGraphSnapshot, GraphStore, RawSymbolRow};
use serde::{Deserialize, Serialize};

use crate::error::{BlueprintError, Result};
use crate::models::{
    ConceptSpineEntry, EndpointContract, LayerBoundaryRule, ParityItemStatus, PublicSymbolContract,
    ServiceBlueprint, UnitStatus, WorkUnit,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlueprintStatusReport {
    pub progress_percent: f64,
    pub units_total: usize,
    pub units_verified: usize,
    pub units_pending: usize,
    pub spine_required: usize,
    pub spine_verified: usize,
    pub endpoints_active: usize,
    pub endpoints_verified: usize,
    pub symbols_active: usize,
    pub symbols_verified: usize,
    pub symbols_dropped: usize,
    pub next_unit_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NextUnitBrief {
    pub unit: WorkUnit,
    pub target_language: String,
    pub module_rel_dir: String,
    pub allowed_deps: Vec<String>,
    pub spine_requirements: Vec<ConceptSpineEntry>,
    pub endpoint_contracts: Vec<EndpointContract>,
    pub symbol_contracts: Vec<PublicSymbolContract>,
    pub layer_rules: Vec<LayerBoundaryRule>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParityIssueKind {
    ConceptMissing,
    ConceptBypassed,
    EndpointMissing,
    ContractLineageLost,
    EntryPointMissing,
    DataStoreMissing,
    SymbolMissing,
    ParameterMismatch,
    SuspectedStub,
    UnimplementedStubMarker,
    AbstractionLeak,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParityIssue {
    pub kind: ParityIssueKind,
    pub module: String,
    pub item: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyReport {
    pub passed: bool,
    pub checked_unit: Option<String>,
    pub verified_units: usize,
    pub total_units: usize,
    pub issues: Vec<ParityIssue>,
}

/// Summarizes overall blueprint progress and identifies the next unblocked [`WorkUnit`].
pub fn blueprint_status(bp: &ServiceBlueprint) -> BlueprintStatusReport {
    let active_units: Vec<&WorkUnit> = bp
        .units
        .iter()
        .filter(|u| u.status != UnitStatus::Dropped)
        .collect();
    let units_total = active_units.len();
    let units_verified = active_units
        .iter()
        .filter(|u| u.status == UnitStatus::Verified)
        .count();
    let units_pending = units_total.saturating_sub(units_verified);

    let spine_required = bp.spine.iter().filter(|s| s.required).count();
    let spine_verified = bp
        .spine
        .iter()
        .filter(|s| s.required && s.status == ParityItemStatus::Verified)
        .count();

    let endpoints_active = bp
        .contracts
        .endpoints
        .iter()
        .filter(|e| e.status != ParityItemStatus::Dropped)
        .count();
    let endpoints_verified = bp
        .contracts
        .endpoints
        .iter()
        .filter(|e| e.status == ParityItemStatus::Verified)
        .count();

    let symbols_dropped = bp
        .contracts
        .public_symbols
        .iter()
        .filter(|s| s.status == ParityItemStatus::Dropped)
        .count();
    let symbols_active = bp.contracts.public_symbols.len().saturating_sub(symbols_dropped);
    let symbols_verified = bp
        .contracts
        .public_symbols
        .iter()
        .filter(|s| s.status == ParityItemStatus::Verified)
        .count();

    let progress_percent = if units_total == 0 {
        100.0
    } else {
        (units_verified as f64 / units_total as f64) * 100.0
    };

    let next_unit_id = next_work_unit(bp).map(|b| b.unit.id);

    BlueprintStatusReport {
        progress_percent,
        units_total,
        units_verified,
        units_pending,
        spine_required,
        spine_verified,
        endpoints_active,
        endpoints_verified,
        symbols_active,
        symbols_verified,
        symbols_dropped,
        next_unit_id,
    }
}

/// Returns the next bottom-up [`WorkUnit`] whose prerequisite units are all `Verified`.
pub fn next_work_unit(bp: &ServiceBlueprint) -> Option<NextUnitBrief> {
    let verified_ids: BTreeSet<&str> = bp
        .units
        .iter()
        .filter(|u| matches!(u.status, UnitStatus::Verified | UnitStatus::Dropped))
        .map(|u| u.id.as_str())
        .collect();

    let mut candidates: Vec<&WorkUnit> = bp
        .units
        .iter()
        .filter(|u| !matches!(u.status, UnitStatus::Verified | UnitStatus::Dropped))
        .filter(|u| u.depends_on.iter().all(|d| verified_ids.contains(d.as_str())))
        .collect();
    candidates.sort_by_key(|u| u.order);

    let unit = (*candidates.first()?).clone();
    let mod_meta = bp.modules.iter().find(|m| m.name == unit.module);
    let module_rel_dir = mod_meta
        .map_or_else(|| unit.module.clone(), |m| m.rel_dir.clone());
    let allowed_deps = mod_meta
        .map(|m| m.allowed_deps.clone())
        .unwrap_or_default();

    let unit_sym_set: BTreeSet<&str> = unit.symbols.iter().map(String::as_str).collect();
    let symbol_contracts: Vec<PublicSymbolContract> = bp
        .contracts
        .public_symbols
        .iter()
        .filter(|s| {
            s.module == unit.module
                && s.status != ParityItemStatus::Dropped
                && (unit_sym_set.is_empty() || unit_sym_set.contains(s.name.as_str()))
        })
        .cloned()
        .collect();

    let endpoint_contracts: Vec<EndpointContract> = bp
        .contracts
        .endpoints
        .iter()
        .filter(|e| e.module == unit.module && e.status != ParityItemStatus::Dropped)
        .cloned()
        .collect();

    let spine_requirements: Vec<ConceptSpineEntry> = bp
        .spine
        .iter()
        .filter(|s| s.required && s.module == unit.module)
        .cloned()
        .collect();

    let layer_rules: Vec<LayerBoundaryRule> = bp
        .layer_rules
        .iter()
        .filter(|r| r.from_module == unit.module)
        .cloned()
        .collect();

    Some(NextUnitBrief {
        unit,
        target_language: bp.target.language.clone(),
        module_rel_dir,
        allowed_deps,
        spine_requirements,
        endpoint_contracts,
        symbol_contracts,
        layer_rules,
    })
}

/// Verifies `target_store` (and optional `target_dir` SIG gates & files) against `bp`.
///
/// When `unit_filter` is `Some(unit_id)`, checks only that unit's contracts, module spine,
/// and abstraction boundaries; when `None`, verifies the entire service blueprint.
pub fn verify_blueprint(
    bp: &mut ServiceBlueprint,
    target_store: &GraphStore,
    target_dir: Option<&Path>,
    unit_filter: Option<&str>,
) -> Result<VerifyReport> {
    let scope_module: Option<String> = if let Some(uid) = unit_filter {
        let u = bp
            .units
            .iter()
            .find(|u| u.id == uid)
            .ok_or_else(|| BlueprintError::UnitNotFound(uid.to_owned()))?;
        Some(u.module.clone())
    } else {
        None
    };

    let target_snap = target_store.query_blueprint_snapshot()?;
    let mut issues: Vec<ParityIssue> = Vec::new();

    // 1. Run SIG architectural boundary & anti-leak gates if `.codeexplorer/gates` exists
    if let Some(tdir) = target_dir {
        run_target_sig_gates(tdir, target_store, scope_module.as_deref(), &mut issues);
        check_stub_markers(bp, tdir, scope_module.as_deref(), &mut issues);
    }

    // Build normalized target symbol lookup: canonical_ident -> Vec<&RawSymbolRow>
    let mut tgt_symbols_by_norm: BTreeMap<String, Vec<&RawSymbolRow>> = BTreeMap::new();
    for s in &target_snap.symbols {
        tgt_symbols_by_norm
            .entry(normalize_cross_lang_ident(&s.name))
            .or_default()
            .push(s);
    }

    // 2. Concept Spine Liveness Check (prevents dropping/bypassing concepts like UAST)
    verify_concept_spine(bp, &target_snap, &tgt_symbols_by_norm, scope_module.as_deref(), &mut issues);

    // 3. Endpoint & Downstream Lineage Check
    verify_endpoints(bp, &target_snap, scope_module.as_deref(), &mut issues);

    // 4. EntryPoints & Data Stores (full verification only, or module-owned entry points)
    verify_entry_points_and_data(bp, &target_snap, scope_module.as_deref(), &mut issues);

    // 5. Public Symbols, Parameter Counts & Anti-Stub Complexity Ratio
    let unit_sym_filter: Option<BTreeSet<String>> = unit_filter.and_then(|uid| {
        bp.units
            .iter()
            .find(|u| u.id == uid)
            .map(|u| u.symbols.iter().cloned().collect())
    });
    verify_public_symbols(
        bp,
        &tgt_symbols_by_norm,
        scope_module.as_deref(),
        unit_sym_filter.as_ref(),
        &mut issues,
    );

    // 6. Update WorkUnit statuses based on verified symbols/endpoints & absence of module issues
    let mod_has_issues: BTreeSet<String> = issues.iter().map(|i| i.module.clone()).collect();
    for u in &mut bp.units {
        if u.status == UnitStatus::Dropped {
            continue;
        }
        if let Some(uid) = unit_filter
            && u.id != uid
        {
            continue;
        }
        if mod_has_issues.contains(&u.module) {
            continue;
        }
        let all_syms_ok = u.symbols.iter().all(|sname| {
            bp.contracts
                .public_symbols
                .iter()
                .filter(|s| s.module == u.module && &s.name == sname)
                .all(|s| matches!(s.status, ParityItemStatus::Verified | ParityItemStatus::Dropped))
        });
        let all_eps_ok = bp
            .contracts
            .endpoints
            .iter()
            .filter(|e| e.module == u.module)
            .all(|e| matches!(e.status, ParityItemStatus::Verified | ParityItemStatus::Dropped));

        if all_syms_ok && all_eps_ok {
            u.status = UnitStatus::Verified;
        }
    }

    let verified_units = bp
        .units
        .iter()
        .filter(|u| u.status == UnitStatus::Verified)
        .count();
    let total_units = bp
        .units
        .iter()
        .filter(|u| u.status != UnitStatus::Dropped)
        .count();

    Ok(VerifyReport {
        passed: issues.is_empty(),
        checked_unit: unit_filter.map(str::to_owned),
        verified_units,
        total_units,
        issues,
    })
}

fn run_target_sig_gates(
    target_dir: &Path,
    target_store: &GraphStore,
    scope_module: Option<&str>,
    issues: &mut Vec<ParityIssue>,
) {
    let Ok(report) = GateExecutionEngine::check_all(target_store, target_dir) else {
        return;
    };
    for res in report.results {
        if res.status.is_failed() {
            if res.new_violations.is_empty() {
                if let Some(err) = res.error_message {
                    issues.push(ParityIssue {
                        kind: ParityIssueKind::AbstractionLeak,
                        module: scope_module.unwrap_or("workspace").to_owned(),
                        item: res.gate.id.clone(),
                        detail: err,
                    });
                }
            } else {
                for v in res.new_violations {
                    let mod_name = scope_module.unwrap_or("workspace").to_owned();
                    issues.push(ParityIssue {
                        kind: ParityIssueKind::AbstractionLeak,
                        module: mod_name,
                        item: res.gate.id.clone(),
                        detail: v
                            .message
                            .unwrap_or_else(|| format!("SIG violation on {}", res.gate.id)),
                    });
                }
            }
        }
    }
}

fn check_stub_markers(
    bp: &ServiceBlueprint,
    target_dir: &Path,
    scope_module: Option<&str>,
    issues: &mut Vec<ParityIssue>,
) {
    for m in &bp.modules {
        if let Some(sm) = scope_module
            && m.name != sm
        {
            continue;
        }
        let mod_dir = target_dir.join(&m.rel_dir);
        if !mod_dir.exists() {
            continue;
        }
        scan_dir_for_stub_marker(&mod_dir, &m.name, issues);
    }
}

fn scan_dir_for_stub_marker(dir: &Path, mod_name: &str, issues: &mut Vec<ParityIssue>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            scan_dir_for_stub_marker(&p, mod_name, issues);
        } else if let Ok(content) = fs::read_to_string(&p)
            && (content.contains("UNIMPLEMENTED_BLUEPRINT_STUB")
                || content.contains("todo!(\"blueprint:"))
        {
            issues.push(ParityIssue {
                kind: ParityIssueKind::UnimplementedStubMarker,
                module: mod_name.to_owned(),
                item: p.display().to_string(),
                detail: "File still contains unimplemented blueprint stub marker".to_owned(),
            });
        }
    }
}

fn verify_concept_spine(
    bp: &mut ServiceBlueprint,
    target_snap: &BlueprintGraphSnapshot,
    tgt_symbols_by_norm: &BTreeMap<String, Vec<&RawSymbolRow>>,
    scope_module: Option<&str>,
    issues: &mut Vec<ParityIssue>,
) {
    for sp in &mut bp.spine {
        if !sp.required {
            continue;
        }
        if let Some(sm) = scope_module
            && sp.module != sm
        {
            continue;
        }

        if sp.kind == "Module" {
            let sp_norm = normalize_cross_lang_ident(&sp.name);
            let proj_exists = target_snap
                .projects
                .iter()
                .any(|p| normalize_cross_lang_ident(&p.name) == sp_norm);
            let mod_dir = bp
                .modules
                .iter()
                .find(|m| m.name == sp.module)
                .map(|m| m.rel_dir.replace('\\', "/"))
                .unwrap_or_default();

            let mod_syms: Vec<&RawSymbolRow> = target_snap
                .symbols
                .iter()
                .filter(|s| {
                    !mod_dir.is_empty()
                        && s.file_path.replace('\\', "/").contains(&mod_dir)
                })
                .collect();

            if !proj_exists && mod_syms.is_empty() {
                sp.status = ParityItemStatus::Drifted;
                issues.push(ParityIssue {
                    kind: ParityIssueKind::ConceptMissing,
                    module: sp.module.clone(),
                    item: sp.name.clone(),
                    detail: format!(
                        "Required spine module '{}' is missing or has 0 symbols in target graph",
                        sp.name
                    ),
                });
                continue;
            }

            // When verifying the whole service, ensure upstream modules actually route through this spine module
            if scope_module.is_none() && bp.modules.len() > 1 {
                let inbound_proj_deps = target_snap
                    .project_deps
                    .iter()
                    .filter(|(_, to)| normalize_cross_lang_ident(to) == sp_norm)
                    .count();
                let external_callers = mod_syms
                    .iter()
                    .flat_map(|s| &s.caller_files)
                    .filter(|fp| !mod_dir.is_empty() && !fp.replace('\\', "/").contains(&mod_dir))
                    .count();

                if inbound_proj_deps == 0 && external_callers == 0 && sp.source_fan_in > 0 {
                    sp.status = ParityItemStatus::Drifted;
                    issues.push(ParityIssue {
                        kind: ParityIssueKind::ConceptBypassed,
                        module: sp.module.clone(),
                        item: sp.name.clone(),
                        detail: format!(
                            "Architectural concept '{}' exists as an isolated dead stub (0 inbound cross-module dependencies/calls vs {} in source)",
                            sp.name, sp.source_fan_in
                        ),
                    });
                    continue;
                }
            }
            sp.status = ParityItemStatus::Verified;
        } else {
            let norm = normalize_cross_lang_ident(&sp.name);
            let Some(matches) = tgt_symbols_by_norm.get(&norm) else {
                sp.status = ParityItemStatus::Drifted;
                issues.push(ParityIssue {
                    kind: ParityIssueKind::ConceptMissing,
                    module: sp.module.clone(),
                    item: sp.name.clone(),
                    detail: format!("Required spine concept '{}' is missing in target graph", sp.name),
                });
                continue;
            };
            let max_fan_in = matches.iter().map(|s| s.fan_in_count).max().unwrap_or(0);
            if scope_module.is_none() && sp.source_fan_in >= 2 && max_fan_in == 0 {
                sp.status = ParityItemStatus::Drifted;
                issues.push(ParityIssue {
                    kind: ParityIssueKind::ConceptBypassed,
                    module: sp.module.clone(),
                    item: sp.name.clone(),
                    detail: format!(
                        "Spine type '{}' exists in target graph but is unused (fan-in 0 vs {} in source)",
                        sp.name, sp.source_fan_in
                    ),
                });
                continue;
            }
            sp.status = ParityItemStatus::Verified;
        }
    }
}

fn verify_endpoints(
    bp: &mut ServiceBlueprint,
    target_snap: &BlueprintGraphSnapshot,
    scope_module: Option<&str>,
    issues: &mut Vec<ParityIssue>,
) {
    for ep in &mut bp.contracts.endpoints {
        if ep.status == ParityItemStatus::Dropped {
            continue;
        }
        if let Some(sm) = scope_module
            && ep.module != sm
        {
            continue;
        }

        let want_route = normalize_route_key(&ep.route);
        let matched = target_snap.endpoints.iter().find(|tep| {
            let got_route = normalize_route_key(&tep.route);
            let verb_ok = ep.method.eq_ignore_ascii_case("ANY")
                || tep.method.eq_ignore_ascii_case("ANY")
                || ep.method.eq_ignore_ascii_case(&tep.method);
            verb_ok && got_route == want_route
        });

        let Some(tep) = matched else {
            ep.status = ParityItemStatus::Drifted;
            issues.push(ParityIssue {
                kind: ParityIssueKind::EndpointMissing,
                module: ep.module.clone(),
                item: format!("{} {}", ep.method, ep.route),
                detail: "Endpoint contract missing in target graph".to_owned(),
            });
            continue;
        };

        // Check downstream tables & topics preserved
        let tgt_tables: BTreeSet<String> = tep
            .tables
            .iter()
            .map(|t| t.to_ascii_lowercase())
            .collect();
        let mut lineage_ok = true;
        for tbl in &ep.tables {
            if !tgt_tables.contains(&tbl.to_ascii_lowercase()) {
                lineage_ok = false;
                issues.push(ParityIssue {
                    kind: ParityIssueKind::ContractLineageLost,
                    module: ep.module.clone(),
                    item: format!("{} {}", ep.method, ep.route),
                    detail: format!("Endpoint lost downstream data lineage to table '{tbl}'"),
                });
            }
        }
        let tgt_topics: BTreeSet<String> = tep
            .topics
            .iter()
            .map(|t| t.to_ascii_lowercase())
            .collect();
        for top in &ep.topics {
            if !tgt_topics.contains(&top.to_ascii_lowercase()) {
                lineage_ok = false;
                issues.push(ParityIssue {
                    kind: ParityIssueKind::ContractLineageLost,
                    module: ep.module.clone(),
                    item: format!("{} {}", ep.method, ep.route),
                    detail: format!("Endpoint lost downstream messaging lineage to topic '{top}'"),
                });
            }
        }

        ep.status = if lineage_ok {
            ParityItemStatus::Verified
        } else {
            ParityItemStatus::Drifted
        };
    }
}

fn verify_entry_points_and_data(
    bp: &mut ServiceBlueprint,
    target_snap: &BlueprintGraphSnapshot,
    scope_module: Option<&str>,
    issues: &mut Vec<ParityIssue>,
) {
    for entry in &mut bp.contracts.entry_points {
        if entry.status == ParityItemStatus::Dropped {
            continue;
        }
        if let Some(sm) = scope_module
            && entry.module != sm
        {
            continue;
        }
        let norm = normalize_cross_lang_ident(&entry.name);
        let found = target_snap
            .entry_points
            .iter()
            .any(|e| normalize_cross_lang_ident(&e.name) == norm);
        if found {
            entry.status = ParityItemStatus::Verified;
        } else {
            entry.status = ParityItemStatus::Drifted;
            issues.push(ParityIssue {
                kind: ParityIssueKind::EntryPointMissing,
                module: entry.module.clone(),
                item: entry.name.clone(),
                detail: format!("EntryPoint '{}' missing in target graph", entry.name),
            });
        }
    }

    if scope_module.is_some() {
        return;
    }

    let tgt_tables: BTreeSet<String> = target_snap
        .data_nodes
        .iter()
        .filter(|d| d.kind != NodeKind::Topic)
        .map(|d| d.name.to_ascii_lowercase())
        .collect();
    for tbl in &mut bp.contracts.tables {
        if tbl.status == ParityItemStatus::Dropped {
            continue;
        }
        if tgt_tables.contains(&tbl.name.to_ascii_lowercase()) {
            tbl.status = ParityItemStatus::Verified;
        } else {
            tbl.status = ParityItemStatus::Drifted;
            issues.push(ParityIssue {
                kind: ParityIssueKind::DataStoreMissing,
                module: "workspace".to_owned(),
                item: tbl.name.clone(),
                detail: format!("Database/Table contract '{}' missing in target graph", tbl.name),
            });
        }
    }

    let tgt_topics: BTreeSet<String> = target_snap
        .data_nodes
        .iter()
        .filter(|d| d.kind == NodeKind::Topic)
        .map(|d| d.name.to_ascii_lowercase())
        .collect();
    for top in &mut bp.contracts.topics {
        if top.status == ParityItemStatus::Dropped {
            continue;
        }
        if tgt_topics.contains(&top.name.to_ascii_lowercase()) {
            top.status = ParityItemStatus::Verified;
        } else {
            top.status = ParityItemStatus::Drifted;
            issues.push(ParityIssue {
                kind: ParityIssueKind::DataStoreMissing,
                module: "workspace".to_owned(),
                item: top.name.clone(),
                detail: format!("Messaging topic contract '{}' missing in target graph", top.name),
            });
        }
    }
}

fn verify_public_symbols(
    bp: &mut ServiceBlueprint,
    tgt_symbols_by_norm: &BTreeMap<String, Vec<&RawSymbolRow>>,
    scope_module: Option<&str>,
    unit_sym_filter: Option<&BTreeSet<String>>,
    issues: &mut Vec<ParityIssue>,
) {
    for sym in &mut bp.contracts.public_symbols {
        if sym.status == ParityItemStatus::Dropped {
            continue;
        }
        if let Some(sm) = scope_module
            && sym.module != sm
        {
            continue;
        }
        if let Some(uf) = unit_sym_filter
            && !uf.is_empty()
            && !uf.contains(&sym.name)
        {
            continue;
        }

        let lookup_name = sym.target_symbol.as_deref().unwrap_or(&sym.name);
        let norm = normalize_cross_lang_ident(lookup_name);
        let alt_no_async = norm.strip_suffix("async").unwrap_or(&norm);

        let candidates = tgt_symbols_by_norm
            .get(&norm)
            .or_else(|| tgt_symbols_by_norm.get(alt_no_async));

        let Some(matches) = candidates else {
            sym.status = ParityItemStatus::Drifted;
            issues.push(ParityIssue {
                kind: ParityIssueKind::SymbolMissing,
                module: sym.module.clone(),
                item: sym.name.clone(),
                detail: format!(
                    "Public {} '{}' is missing in target graph",
                    sym.kind, sym.name
                ),
            });
            continue;
        };

        // Pick best candidate (matching kind if possible)
        let best = matches
            .iter()
            .find(|c| c.kind.label().eq_ignore_ascii_case(&sym.kind))
            .copied()
            .unwrap_or(matches[0]);

        let mut sym_ok = true;

        // Parameter parity check for Functions (allow +1 in target for explicit `self`/`ctx` receiver)
        if sym.kind == "Function" && sym.parameter_count > 0 {
            let tgt_params = best
                .parameter_names
                .iter()
                .filter(|p| !matches!(p.as_str(), "self" | "&self" | "&mut self"))
                .count();
            if !best.parameter_names.is_empty() && tgt_params + 1 < sym.parameter_count {
                sym_ok = false;
                issues.push(ParityIssue {
                    kind: ParityIssueKind::ParameterMismatch,
                    module: sym.module.clone(),
                    item: sym.name.clone(),
                    detail: format!(
                        "Public method '{}' expected {} parameters ({:?}), found {} ({:?})",
                        sym.name,
                        sym.parameter_count,
                        sym.parameters,
                        tgt_params,
                        best.parameter_names
                    ),
                });
            }
        }

        // Anti-stub complexity / call-out guard
        if sym.kind == "Function"
            && sym.complexity >= 6
            && sym.call_out_count >= 2
            && best.complexity <= 1
            && best.call_out_count == 0
        {
            sym_ok = false;
            issues.push(ParityIssue {
                kind: ParityIssueKind::SuspectedStub,
                module: sym.module.clone(),
                item: sym.name.clone(),
                detail: format!(
                    "Function '{}' looks like a trivial stub (target CC={}, calls=0 vs source CC={}, calls={})",
                    sym.name, best.complexity, sym.complexity, sym.call_out_count
                ),
            });
        }

        sym.status = if sym_ok {
            ParityItemStatus::Verified
        } else {
            ParityItemStatus::Drifted
        };
    }
}

/// Normalizes identifiers across `PascalCase`, `camelCase`, `snake_case`, and `kebab-case`
/// (e.g. `GetOrderById` and `get_order_by_id` both normalize to `"getorderbyid"`).
pub fn normalize_cross_lang_ident(name: &str) -> String {
    let base = name.rsplit([':', '.', '/']).next().unwrap_or(name);
    base.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn normalize_route_key(route: &str) -> String {
    let trimmed = route.trim().trim_matches('/');
    let mut parts = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() {
            continue;
        }
        if (seg.starts_with('{') && seg.ends_with('}')) || seg.starts_with(':') {
            parts.push("{}");
        } else {
            parts.push(seg);
        }
    }
    format!("/{}", parts.join("/")).to_ascii_lowercase()
}
