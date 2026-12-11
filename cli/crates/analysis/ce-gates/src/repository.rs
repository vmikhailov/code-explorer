use std::fs;
use std::path::{Component, Path, PathBuf};

use rustc_hash::FxHashMap;

use crate::error::{GateError, GateResult};
use crate::models::{GateBaseline, SemanticGate};
use crate::serializer::GateSerializer;

/// File-based gate repository managing workspace gates in `.ce/gates/**/*.yaml`
/// and baselines in `.ce/baselines/{gate_id}.json` (or custom `ratchet.baseline`).
#[derive(Debug, Clone)]
pub struct FileGateRepository {
    workspace_root: PathBuf,
    gates_dir: PathBuf,
    baselines_dir: PathBuf,
}

impl FileGateRepository {
    pub fn new(workspace_root: impl AsRef<Path>) -> Self {
        let root = workspace_root.as_ref().to_path_buf();
        let ce_dir = ce_storage::resolve_ce_data_dir(&root);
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

    /// Discovers and loads all `.yaml`/`.yml` gates under `.ce/gates/`, sorted by gate ID.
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
                    eprintln!("[CE] warn: Failed to load gate from '{rel_path}': {err}");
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
                return ce_storage::resolve_ce_data_dir(&self.workspace_root)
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
                eprintln!("[CE] warn: Failed to load baseline from '{rel}': {err}");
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

        // Strictly confine gate writes inside `<workspace_root>/.ce/gates/` to prevent path traversal.
        let normalized_gates_dir = normalize_lexical_path(&self.gates_dir);
        let normalized_target = normalize_lexical_path(&full_path);
        let is_yaml = normalized_target
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("yaml") || e.eq_ignore_ascii_case("yml"));
        if !is_yaml
            || !path_is_within_dir(&normalized_target, &normalized_gates_dir)
            || normalized_target == normalized_gates_dir
        {
            return Err(GateError::Validation(format!(
                "Refusing to write gate outside workspace gates directory: {}",
                full_path.display()
            )));
        }

        if let Some(parent) = normalized_target.parent() {
            fs::create_dir_all(parent).map_err(|source| GateError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
            // Re-verify canonicalized directory containment to defend against symlink escapes.
            if let (Ok(canon_gates), Ok(canon_parent)) =
                (fs::canonicalize(&self.gates_dir), fs::canonicalize(parent))
                && !canon_parent.starts_with(&canon_gates)
            {
                return Err(GateError::Validation(format!(
                    "Refusing to write gate through symlink escaping gates directory: {}",
                    full_path.display()
                )));
            }
        }

        if normalized_target.exists()
            && let (Ok(canon_gates), Ok(canon_target)) = (
                fs::canonicalize(&self.gates_dir),
                fs::canonicalize(&normalized_target),
            )
            && !canon_target.starts_with(&canon_gates)
        {
            return Err(GateError::Validation(format!(
                "Refusing to overwrite symlink escaping gates directory: {}",
                full_path.display()
            )));
        }

        let yaml = GateSerializer::serialize_gate(gate)?;
        fs::write(&normalized_target, yaml).map_err(|source| GateError::Io {
            path: normalized_target.clone(),
            source,
        })?;

        Ok(normalized_target
            .strip_prefix(&self.workspace_root)
            .unwrap_or(&normalized_target)
            .to_string_lossy()
            .replace('\\', "/"))
    }

    /// Deletes the workspace gate YAML file matching `gate_id` (case-insensitive).
    pub fn delete_gate(&self, gate_id: &str) -> GateResult<bool> {
        let needle = gate_id.trim();
        if needle.is_empty() || !self.gates_dir.is_dir() {
            return Ok(false);
        }

        let mut yaml_files = Vec::new();
        collect_yaml_files(&self.gates_dir, &mut yaml_files)?;
        yaml_files.sort();

        for file in yaml_files {
            let Ok(content) = fs::read_to_string(&file) else {
                continue;
            };
            let rel_path = file
                .strip_prefix(&self.workspace_root)
                .unwrap_or(&file)
                .to_string_lossy()
                .replace('\\', "/");
            if let Ok(gates) = GateSerializer::deserialize_gates(&content, &rel_path)
                && gates.len() == 1
                && gates[0].id.eq_ignore_ascii_case(needle)
            {
                fs::remove_file(&file).map_err(|source| GateError::Io {
                    path: file.clone(),
                    source,
                })?;
                return Ok(true);
            }
        }

        Ok(false)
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

fn normalize_lexical_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => out.push(p.as_os_str()),
            Component::RootDir => out.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else {
                    out.push(comp.as_os_str());
                }
            }
            Component::Normal(seg) => out.push(seg),
        }
    }
    out
}

fn path_is_within_dir(target: &Path, dir: &Path) -> bool {
    if target
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return false;
    }
    #[cfg(windows)]
    {
        let mut t_comps = target.components();
        for d_comp in dir.components() {
            let Some(t_comp) = t_comps.next() else {
                return false;
            };
            let matches = match (d_comp, t_comp) {
                (Component::Normal(a), Component::Normal(b)) => a
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&b.to_string_lossy()),
                (a, b) => a == b,
            };
            if !matches {
                return false;
            }
        }
        true
    }
    #[cfg(not(windows))]
    {
        target.starts_with(dir)
    }
}
