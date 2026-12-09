//! Declarative Layer 4 custom YAML detector schema & workspace validator
//! (`.codeexplorer/detectors/*.yaml` & `.ce/detectors/*.yaml`).

use std::path::{Path, PathBuf};

use ce_ontology::{NodeKind, RelationshipKind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct YamlDetectorSpec {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub languages: Vec<String>,
    #[serde(default)]
    pub domain: String,
    #[serde(default)]
    pub match_callees: Vec<String>,
    #[serde(default)]
    pub match_decorators: Vec<String>,
    #[serde(default = "default_node_kind")]
    pub emit_node_kind: String,
    #[serde(default = "default_rel_kind")]
    pub emit_rel_kind: String,
    #[serde(skip)]
    pub source_path: String,
}

fn default_node_kind() -> String {
    "ExternalService".to_owned()
}

fn default_rel_kind() -> String {
    "SERVICE_CALL".to_owned()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectorValidationIssue {
    pub file_path: String,
    pub message: String,
}

/// Discovers and parses all `.yaml` / `.yml` custom detectors in `.codeexplorer/detectors/` and `.ce/detectors/`.
pub fn load_workspace_detectors(
    workspace_root: &Path,
) -> (Vec<YamlDetectorSpec>, Vec<DetectorValidationIssue>) {
    let mut specs = Vec::new();
    let mut issues = Vec::new();
    let mut files: Vec<PathBuf> = Vec::new();

    for dir_rel in [".codeexplorer/detectors", ".ce/detectors"] {
        let dir = workspace_root.join(dir_rel);
        if dir.is_dir() {
            collect_yaml_files(&dir, &mut files);
        }
    }
    files.sort();

    for file in files {
        let rel = file
            .strip_prefix(workspace_root)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        let raw = match std::fs::read_to_string(&file) {
            Ok(s) => s,
            Err(e) => {
                issues.push(DetectorValidationIssue {
                    file_path: rel,
                    message: format!("IO error: {e}"),
                });
                continue;
            }
        };

        for doc in serde_yaml::Deserializer::from_str(&raw) {
            match YamlDetectorSpec::deserialize(doc) {
                Ok(mut spec) => {
                    spec.source_path = rel.clone();
                    if let Some(msg) = validate_spec(&spec) {
                        issues.push(DetectorValidationIssue {
                            file_path: rel.clone(),
                            message: msg,
                        });
                    } else {
                        specs.push(spec);
                    }
                }
                Err(e) => {
                    issues.push(DetectorValidationIssue {
                        file_path: rel.clone(),
                        message: format!("YAML parse error: {e}"),
                    });
                    break;
                }
            }
        }
    }

    (specs, issues)
}

fn validate_spec(spec: &YamlDetectorSpec) -> Option<String> {
    if spec.id.trim().is_empty() {
        return Some("Detector 'id' must not be empty.".to_owned());
    }
    if spec.name.trim().is_empty() {
        return Some(format!("Detector '{}': 'name' must not be empty.", spec.id));
    }
    if spec.match_callees.is_empty() && spec.match_decorators.is_empty() {
        return Some(format!(
            "Detector '{}': specify at least one entry in 'match_callees' or 'match_decorators'.",
            spec.id
        ));
    }
    if NodeKind::from_label(&spec.emit_node_kind).is_none() {
        return Some(format!(
            "Detector '{}': unknown emit_node_kind '{}'.",
            spec.id, spec.emit_node_kind
        ));
    }
    if RelationshipKind::from_label(&spec.emit_rel_kind).is_none() {
        return Some(format!(
            "Detector '{}': unknown emit_rel_kind '{}'.",
            spec.id, spec.emit_rel_kind
        ));
    }
    None
}

/// Returns the JSON Schema for `.codeexplorer/detectors/*.yaml`.
pub fn detector_json_schema() -> Value {
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "CodeExplorer Declarative YAML Detector",
        "type": "object",
        "required": ["id", "name"],
        "properties": {
            "id": { "type": "string", "description": "Unique detector identifier" },
            "name": { "type": "string", "description": "Human-readable detector title" },
            "languages": {
                "type": "array",
                "items": { "type": "string" },
                "description": "Target languages (e.g. ['typescript', 'csharp'] or ['*'])"
            },
            "domain": { "type": "string", "description": "Semantic extension domain (http, db, messaging, cache, job)" },
            "match_callees": {
                "type": "array",
                "items": { "type": "string" },
                "description": "Method or qualified callee names to match"
            },
            "match_decorators": {
                "type": "array",
                "items": { "type": "string" },
                "description": "Attributes or decorators to match"
            },
            "emit_node_kind": { "type": "string", "default": "ExternalService" },
            "emit_rel_kind": { "type": "string", "default": "SERVICE_CALL" }
        }
    })
}

fn collect_yaml_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_yaml_files(&p, out);
        } else if let Some(ext) = p.extension().and_then(|e| e.to_str())
            && (ext.eq_ignore_ascii_case("yaml") || ext.eq_ignore_ascii_case("yml"))
        {
            out.push(p);
        }
    }
}
