//! Built-in starter Semantic Invariant Gate catalog (`ce gate init`) and violation grouping.

use std::collections::BTreeMap;
use std::path::Path;

use crate::error::GateResult;
use crate::models::{GateCheckReport, SemanticGate};
use crate::repository::FileGateRepository;
use crate::serializer::GateSerializer;

const STARTER_GATES_YAML: &str = include_str!("starter_gates.yaml");

/// Returns all built-in starter Semantic Invariant Gates shipped with CodeExplorer.
pub fn starter_gate_catalog() -> Vec<SemanticGate> {
    GateSerializer::deserialize_gates(STARTER_GATES_YAML, "BuiltIn").unwrap_or_default()
}

/// Scaffolds starter `.yaml` gates into `.ce/gates/`, optionally filtered by `platform`.
/// Returns `(written_paths, skipped_existing_count)`.
pub fn init_starter_gates(
    workspace_root: &Path,
    platform_filter: Option<&str>,
    overwrite: bool,
) -> GateResult<(Vec<String>, usize)> {
    let repo = FileGateRepository::new(workspace_root);
    std::fs::create_dir_all(repo.gates_dir()).map_err(|source| crate::error::GateError::Io {
        path: repo.gates_dir().to_path_buf(),
        source,
    })?;
    std::fs::create_dir_all(repo.baselines_dir()).map_err(|source| {
        crate::error::GateError::Io {
            path: repo.baselines_dir().to_path_buf(),
            source,
        }
    })?;
    let existing = repo.get_all_gates().unwrap_or_default();
    let existing_ids: Vec<String> = existing.into_iter().map(|g| g.id.to_ascii_lowercase()).collect();

    let mut written = Vec::new();
    let mut skipped = 0usize;

    for gate in starter_gate_catalog() {
        if let Some(pf) = platform_filter.map(str::trim).filter(|s| !s.is_empty())
            && !gate.platform.eq_ignore_ascii_case("agnostic")
            && !gate.platform.eq_ignore_ascii_case(pf)
        {
            continue;
        }
        if !overwrite && existing_ids.contains(&gate.id.to_ascii_lowercase()) {
            skipped += 1;
            continue;
        }
        let rel = repo.save_gate(&gate, None)?;
        written.push(rel);
    }

    Ok((written, skipped))
}

/// Groups active gate violations by `"file"`, `"symbol"`, or `"callee"`/`"target"`.
pub fn group_report_violations(
    report: &GateCheckReport,
    group_by: &str,
    include_tolerated: bool,
) -> BTreeMap<String, usize> {
    #[derive(Clone, Copy)]
    enum GroupKey {
        File,
        Symbol,
        Target,
    }

    let mode = if group_by.eq_ignore_ascii_case("symbol") {
        GroupKey::Symbol
    } else if group_by.eq_ignore_ascii_case("callee") || group_by.eq_ignore_ascii_case("target") {
        GroupKey::Target
    } else {
        GroupKey::File
    };

    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for res in &report.results {
        let iter = res.new_violations.iter().chain(
            include_tolerated
                .then_some(res.tolerated_violations.iter())
                .into_iter()
                .flatten(),
        );
        for v in iter {
            let key = match mode {
                GroupKey::File => v.file.as_deref().unwrap_or("<unknown>"),
                GroupKey::Symbol => v.symbol.as_deref().unwrap_or("<unknown>"),
                GroupKey::Target => v.target.as_deref().unwrap_or("<unknown>"),
            };
            *counts.entry(key.to_owned()).or_insert(0) += 1;
        }
    }
    counts
}
