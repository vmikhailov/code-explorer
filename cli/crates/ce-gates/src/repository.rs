use std::fs;
use std::path::{Path, PathBuf};

use rustc_hash::FxHashMap;

use crate::error::{GateError, GateResult};
use crate::models::{GateBaseline, SemanticGate};
use crate::serializer::GateSerializer;

/// File-based gate repository managing workspace gates in `.codeexplorer/gates/**/*.yaml`
/// and baselines in `.codeexplorer/baselines/{gate_id}.json` (or custom `ratchet.baseline`).
#[derive(Debug, Clone)]
pub struct FileGateRepository {
    workspace_root: PathBuf,
    gates_dir: PathBuf,
    baselines_dir: PathBuf,
}

impl FileGateRepository {
    pub fn new(workspace_root: impl AsRef<Path>) -> Self {
        let root = workspace_root.as_ref().to_path_buf();
        let ce_dir = root.join(".codeexplorer");
        Self {
            gates_dir: ce_dir.join("gates"),
            baselines_dir: ce_dir.join("baselines"),
            workspace_root: root,
        }
    }

    pub fn workspace_root(&self) -> &Path {
        &self.workspace_root
    }

    pub fn gates_dir(&self) -> &Path {
        &self.gates_dir
    }

    pub fn baselines_dir(&self) -> &Path {
        &self.baselines_dir
    }

    /// Discovers and loads all `.yaml`/`.yml` gates under `.codeexplorer/gates/`, sorted by gate ID.
    pub fn get_all_gates(&self) -> GateResult<Vec<SemanticGate>> {
        if !self.gates_dir.is_dir() {
            return Ok(Vec::new());
        }

        let mut yaml_files = Vec::new();
        collect_yaml_files(&self.gates_dir, &mut yaml_files)?;
        yaml_files.sort();

        let mut gates_by_id: FxHashMap<String, SemanticGate> = FxHashMap::default();

        for file in yaml_files {
            let rel_path = file
                .strip_prefix(&self.workspace_root)
                .unwrap_or(&file)
                .to_string_lossy()
                .replace('\\', "/");

            let content = fs::read_to_string(&file).map_err(|source| GateError::Io {
                path: file.clone(),
                source,
            })?;

            match GateSerializer::deserialize_gates(&content, &rel_path) {
                Ok(gates) => {
                    for gate in gates {
                        let key = gate.id.to_ascii_lowercase();
                        gates_by_id.insert(key, gate);
                    }
                }
                Err(err) => {
                    eprintln!("[Gate Warning] Failed to load gate from '{rel_path}': {err}");
                }
            }
        }

        let mut all: Vec<SemanticGate> = gates_by_id.into_values().collect();
        all.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(all)
    }

    /// Finds a single gate by ID (case-insensitive), falling back to the built-in catalog.
    pub fn get_gate_by_id(&self, gate_id: &str) -> GateResult<Option<SemanticGate>> {
        let needle = gate_id.trim();
        if needle.is_empty() {
            return Ok(None);
        }
        let all = self.get_all_gates()?;
        if let Some(found) = all.into_iter().find(|g| g.id.eq_ignore_ascii_case(needle)) {
            return Ok(Some(found));
        }
        Ok(crate::catalog::starter_gate_catalog()
            .into_iter()
            .find(|g| g.id.eq_ignore_ascii_case(needle)))
    }

    /// Resolves the baseline JSON path for a gate, matching C# `FileGateRepository.ResolveBaselinePath`.
    pub fn resolve_baseline_path(&self, gate: &SemanticGate) -> PathBuf {
        if let Some(ref custom) = gate.ratchet.baseline {
            let trimmed = custom.trim();
            if !trimmed.is_empty() {
                let normalized = trimmed.replace('\\', "/");
                let candidate = Path::new(&normalized);
                if candidate.is_absolute() {
                    return candidate.to_path_buf();
                }
                return self
                    .workspace_root
                    .join(".codeexplorer")
                    .join(normalized.trim_start_matches('/'));
            }
        }
        self.baselines_dir.join(format!("{}.json", gate.id))
    }

    /// Loads the baseline JSON for a gate if it exists; returns `Ok(None)` if absent.
    pub fn load_baseline(&self, gate: &SemanticGate) -> GateResult<Option<GateBaseline>> {
        let path = self.resolve_baseline_path(gate);
        if !path.is_file() {
            return Ok(None);
        }
        let json = fs::read_to_string(&path).map_err(|source| GateError::Io {
            path: path.clone(),
            source,
        })?;
        match GateSerializer::deserialize_baseline(&json) {
            Ok(baseline) => Ok(Some(baseline)),
            Err(err) => {
                let rel = path
                    .strip_prefix(&self.workspace_root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                eprintln!("[Gate Warning] Failed to load baseline from '{rel}': {err}");
                Ok(None)
            }
        }
    }

    /// Persists a gate baseline JSON file, creating parent directories if needed.
    pub fn save_baseline(&self, baseline: &GateBaseline, gate: &SemanticGate) -> GateResult<PathBuf> {
        let path = self.resolve_baseline_path(gate);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|source| GateError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let json = GateSerializer::serialize_baseline(baseline)?;
        fs::write(&path, json).map_err(|source| GateError::Io {
            path: path.clone(),
            source,
        })?;
        Ok(path)
    }

    /// Persists a gate YAML file and returns its workspace-relative path.
    pub fn save_gate(&self, gate: &SemanticGate, target_path: Option<&Path>) -> GateResult<String> {
        if gate.id.trim().is_empty() {
            return Err(GateError::Validation("Gate ID cannot be empty.".to_owned()));
        }

        let full_path = if let Some(tp) = target_path {
            if tp.is_absolute() {
                tp.to_path_buf()
            } else {
                self.workspace_root.join(tp)
            }
        } else if !gate.source.eq_ignore_ascii_case("BuiltIn")
            && (gate.source.ends_with(".yaml") || gate.source.ends_with(".yml"))
        {
            let p = Path::new(&gate.source);
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                self.workspace_root.join(gate.source.trim_start_matches(['/', '\\']))
            }
        } else {
            let category_subdir = gate.category.as_str().to_ascii_lowercase();
            let safe_id: String = gate
                .id
                .to_ascii_lowercase()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
                .collect();
            self.gates_dir
                .join(category_subdir)
                .join(format!("{safe_id}.yaml"))
        };

        if let Some(parent) = full_path.parent() {
            fs::create_dir_all(parent).map_err(|source| GateError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }

        let yaml = GateSerializer::serialize_gate(gate)?;
        fs::write(&full_path, yaml).map_err(|source| GateError::Io {
            path: full_path.clone(),
            source,
        })?;

        Ok(full_path
            .strip_prefix(&self.workspace_root)
            .unwrap_or(&full_path)
            .to_string_lossy()
            .replace('\\', "/"))
    }
}

fn collect_yaml_files(dir: &Path, out: &mut Vec<PathBuf>) -> GateResult<()> {
    let entries = fs::read_dir(dir).map_err(|source| GateError::Io {
        path: dir.to_path_buf(),
        source,
    })?;

    for entry in entries {
        let entry = entry.map_err(|source| GateError::Io {
            path: dir.to_path_buf(),
            source,
        })?;
        let path = entry.path();
        if path.is_dir() {
            collect_yaml_files(&path, out)?;
        } else if let Some(ext) = path.extension().and_then(|e| e.to_str())
            && (ext.eq_ignore_ascii_case("yaml") || ext.eq_ignore_ascii_case("yml")) {
                out.push(path);
            }
    }
    Ok(())
}
