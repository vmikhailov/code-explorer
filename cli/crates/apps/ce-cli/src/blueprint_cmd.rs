//! CLI handlers for `ce blueprint <extract | rearchitect | dump | status | next | verify>`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use ce_blueprint::{
    ExtractOptions, RearchitectSpec, blueprint_status, dump_blueprint_structure, extract_blueprint,
    load_blueprint_file, next_work_unit, rearchitect_blueprint, save_blueprint_file,
    verify_blueprint,
};
use ce_indexing::{IndexOptions, IndexerV2, ScanProfile, SemanticsRegistry};
use ce_server::resolve_workspace;
use ce_storage::GraphStore;
use serde_json::json;

use crate::cli::BlueprintCommand;
use crate::print_formatted;
use crate::workspace_init::{find_nearest_workspace, initialize_workspace};

pub fn cmd_blueprint(action: BlueprintCommand) -> Result<ExitCode, String> {
    match action {
        BlueprintCommand::Extract {
            dir,
            db,
            target_lang,
            max_symbols,
            spine_fan_in,
            output,
            format,
        } => {
            let paths = resolve_workspace(db.as_deref(), dir.as_deref())?;
            let store = GraphStore::open_read_only(&paths.db_path)
                .map_err(|e| format!("Failed to open {}: {e}", paths.db_path.display()))?;
            let opts = ExtractOptions {
                target_language: target_lang,
                max_symbols_per_unit: max_symbols,
                spine_min_fan_in: spine_fan_in,
            };
            let bp = extract_blueprint(&store, &opts).map_err(|e| e.to_string())?;
            let out_path = output.unwrap_or_else(|| {
                ce_storage::resolve_ce_data_dir(&paths.root).join("blueprint.yaml")
            });
            save_blueprint_file(&bp, &out_path).map_err(|e| e.to_string())?;

            let summary = json!({
                "blueprint_path": out_path.display().to_string(),
                "source_workspace": bp.source.workspace_name,
                "target_language": bp.target.language,
                "modules": bp.modules.len(),
                "spine_concepts": bp.spine.len(),
                "endpoints": bp.contracts.endpoints.len(),
                "entry_points": bp.contracts.entry_points.len(),
                "tables": bp.contracts.tables.len(),
                "topics": bp.contracts.topics.len(),
                "public_symbols": bp.contracts.public_symbols.len(),
                "work_units": bp.units.len(),
                "first_unit": bp.units.first().map(|u| &u.id),
            });
            print_formatted(&summary, format)?;
            Ok(ExitCode::SUCCESS)
        }

        BlueprintCommand::Rearchitect {
            blueprint,
            spec,
            target_lang,
            output,
            format,
        } => {
            let bp_path = resolve_blueprint_path(blueprint.as_deref())?;
            let mut bp = load_blueprint_file(&bp_path).map_err(|e| e.to_string())?;

            let spec_raw = fs::read_to_string(&spec)
                .map_err(|e| format!("Failed to read spec '{}': {e}", spec.display()))?;
            let mut re_spec: RearchitectSpec = serde_yaml::from_str(&spec_raw)
                .map_err(|e| format!("Invalid rearchitect spec YAML '{}': {e}", spec.display()))?;
            if target_lang.is_some() {
                re_spec.target_language = target_lang;
            }

            rearchitect_blueprint(&mut bp, &re_spec).map_err(|e| e.to_string())?;
            let out_path = output.unwrap_or(bp_path);
            save_blueprint_file(&bp, &out_path).map_err(|e| e.to_string())?;

            let status = blueprint_status(&bp);
            let summary = json!({
                "blueprint_path": out_path.display().to_string(),
                "target_language": bp.target.language,
                "modules": bp.modules.iter().map(|m| json!({
                    "name": m.name,
                    "role": m.role,
                    "rel_dir": m.rel_dir,
                    "allowed_deps": m.allowed_deps,
                    "symbols": m.symbol_count,
                })).collect::<Vec<_>>(),
                "spine_concepts": bp.spine.len(),
                "layer_rules": bp.layer_rules.len(),
                "status": status,
            });
            print_formatted(&summary, format)?;
            Ok(ExitCode::SUCCESS)
        }

        BlueprintCommand::Dump {
            blueprint,
            target,
            overwrite,
            format,
        } => {
            let bp_path = resolve_blueprint_path(blueprint.as_deref())?;
            let mut bp = load_blueprint_file(&bp_path).map_err(|e| e.to_string())?;
            let summary =
                dump_blueprint_structure(&mut bp, &target, overwrite).map_err(|e| e.to_string())?;
            print_formatted(&summary, format)?;
            Ok(ExitCode::SUCCESS)
        }

        BlueprintCommand::Status { blueprint, format } => {
            let bp_path = resolve_blueprint_path(blueprint.as_deref())?;
            let bp = load_blueprint_file(&bp_path).map_err(|e| e.to_string())?;
            let report = blueprint_status(&bp);
            print_formatted(&report, format)?;
            Ok(ExitCode::SUCCESS)
        }

        BlueprintCommand::Next { blueprint, format } => {
            let bp_path = resolve_blueprint_path(blueprint.as_deref())?;
            let bp = load_blueprint_file(&bp_path).map_err(|e| e.to_string())?;
            if let Some(brief) = next_work_unit(&bp) {
                print_formatted(&brief, format)?;
            } else {
                let done = json!({
                    "status": "complete",
                    "message": "All active WorkUnits in blueprint are verified.",
                });
                print_formatted(&done, format)?;
            }
            Ok(ExitCode::SUCCESS)
        }

        BlueprintCommand::Verify {
            blueprint,
            target,
            db,
            unit,
            scan,
            no_save,
            format,
        } => {
            let bp_path = resolve_blueprint_path(blueprint.as_deref())?;
            let mut bp = load_blueprint_file(&bp_path).map_err(|e| e.to_string())?;

            let inferred_target = target.or_else(|| {
                bp_path
                    .parent()
                    .and_then(|p| {
                        if p.file_name()
                            .is_some_and(|n| n.eq_ignore_ascii_case(ce_storage::CE_DIR))
                        {
                            p.parent()
                        } else {
                            Some(p)
                        }
                    })
                    .map(Path::to_path_buf)
            });

            if scan
                && let Some(ref tdir) = inferred_target
            {
                scan_target_workspace(tdir, db.as_deref())?;
            }

            let paths = resolve_workspace(db.as_deref(), inferred_target.as_deref())?;
            let store = GraphStore::open_read_only(&paths.db_path)
                .map_err(|e| format!("Failed to open target {}: {e}", paths.db_path.display()))?;

            let report = verify_blueprint(
                &mut bp,
                &store,
                Some(&paths.root),
                unit.as_deref(),
            )
            .map_err(|e| e.to_string())?;

            if !no_save {
                save_blueprint_file(&bp, &bp_path).map_err(|e| e.to_string())?;
            }

            print_formatted(&report, format)?;
            Ok(if report.passed {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            })
        }
    }
}

pub fn resolve_blueprint_path(explicit: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(p) = explicit {
        if p.is_file() {
            return Ok(p.to_path_buf());
        }
        let candidate = ce_storage::resolve_ce_data_dir(p).join("blueprint.yaml");
        if candidate.is_file() {
            return Ok(candidate);
        }
        let direct = p.join("blueprint.yaml");
        if direct.is_file() {
            return Ok(direct);
        }
        return Err(format!(
            "Blueprint file not found at '{}' or '{}'",
            p.display(),
            candidate.display()
        ));
    }

    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let local_ce = ce_storage::resolve_ce_data_dir(&cwd).join("blueprint.yaml");
    if local_ce.is_file() {
        return Ok(local_ce);
    }
    let local_direct = cwd.join("blueprint.yaml");
    if local_direct.is_file() {
        return Ok(local_direct);
    }
    if let Some(ws_root) = find_nearest_workspace(&cwd) {
        let ws_bp = ce_storage::resolve_ce_data_dir(&ws_root).join("blueprint.yaml");
        if ws_bp.is_file() {
            return Ok(ws_bp);
        }
    }
    Err(
        "No blueprint.yaml found. Run 'ce blueprint extract' or pass a path to blueprint.yaml."
            .to_owned(),
    )
}

fn scan_target_workspace(target_dir: &Path, explicit_db: Option<&Path>) -> Result<(), String> {
    let db_path = if let Some(db) = explicit_db {
        db.to_path_buf()
    } else {
        let ce_db = ce_storage::resolve_ce_data_dir(target_dir).join(ce_storage::GRAPH_DB_FILE);
        if !ce_db.exists() {
            let name = target_dir
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("target");
            let init = initialize_workspace(target_dir, name)?;
            init.db_path
        } else {
            ce_db
        }
    };

    let opts = IndexOptions::new(target_dir, &db_path)
        .with_clear(true)
        .with_profile(ScanProfile::Full);

    let sdk_registry = crate::platform_wiring::build_sdk_registry();
    let semantics = SemanticsRegistry::with_all_platforms();
    let indexer = IndexerV2::new(&sdk_registry, &semantics);
    indexer
        .scan(&opts)
        .map(|_| ())
        .map_err(|e| format!("Target workspace scan failed: {e}"))
}
