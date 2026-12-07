//! Declarative Layer 4 custom YAML detectors (`.codeexplorer/detectors/*.yaml` & `.ce/detectors/*.yaml`),
//! mirroring C# `WorkspaceDetectorLoader.cs` + `DeclarativeDetectorSchemaGenerator.cs`.

use std::path::{Path, PathBuf};

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{ExtractedEdge, ExtractedNode, UnresolvedRef, ids};
use rustc_hash::FxHashSet;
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

/// Evaluates workspace YAML detectors during Layer 4 semantic enrichment.
pub fn apply_workspace_detectors(
    workspace_root: &Path,
    nodes: &mut Vec<ExtractedNode>,
    edges: &mut Vec<ExtractedEdge>,
    unresolved: &[UnresolvedRef],
) -> usize {
    let (specs, _) = load_workspace_detectors(workspace_root);
    if specs.is_empty() {
        return 0;
    }

    let mut existing_ids: FxHashSet<String> = nodes.iter().map(|n| n.id.clone()).collect();
    let mut node_meta: std::collections::HashMap<String, (String, String)> =
        std::collections::HashMap::with_capacity(nodes.len());
    for n in nodes.iter() {
        let fp = n
            .file_path
            .as_deref()
            .or(n.path.as_deref())
            .unwrap_or("")
            .to_owned();
        let lang = n
            .prop("language")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        node_meta.insert(n.id.clone(), (fp, lang));
    }

    let mut emitted = 0usize;
    let mut new_nodes = Vec::new();

    for spec in &specs {
        let Some(nk) = NodeKind::from_label(&spec.emit_node_kind) else {
            continue;
        };
        let Some(rk) = RelationshipKind::from_label(&spec.emit_rel_kind) else {
            continue;
        };

        // 1. Callee matches over `unresolved` Call references
        if !spec.match_callees.is_empty() {
            for uref in unresolved {
                if uref.kind != RelationshipKind::Calls {
                    continue;
                }
                let Some((fp, lang)) = node_meta.get(&uref.from_id) else {
                    continue;
                };
                if !applies_to_lang(&spec.languages, lang) {
                    continue;
                }
                let matched = spec.match_callees.iter().find(|pat| {
                    uref.target_name.eq_ignore_ascii_case(pat)
                        || uref.target_name.ends_with(&format!(".{pat}"))
                });
                let Some(pat) = matched else {
                    continue;
                };
                let target_name = format!("{}:{}", spec.id, pat);
                let tid = format!("ws:det:{}:{target_name}", nk.label().to_ascii_lowercase());
                if existing_ids.insert(tid.clone()) {
                    new_nodes.push(
                        ExtractedNode::new(&tid, nk, &target_name)
                            .with_path(fp)
                            .with_file_path(fp)
                            .with_prop("detector_id", json!(spec.id))
                            .with_prop("is_semantic_entity", json!(true)),
                    );
                    if !fp.is_empty() {
                        edges.push(ExtractedEdge::new(
                            &tid,
                            ids::file_id(fp),
                            RelationshipKind::DeclaredIn,
                        ));
                    }
                    emitted += 1;
                }
                edges.push(ExtractedEdge::new(&uref.from_id, &tid, rk));
            }
        }

        // 2. Decorator / attribute matches on `Function` & `Type` nodes
        if !spec.match_decorators.is_empty() {
            for n in nodes.iter() {
                if !matches!(n.kind, NodeKind::Function | NodeKind::Type) {
                    continue;
                }
                let lang = n.prop("language").and_then(Value::as_str).unwrap_or("");
                if !applies_to_lang(&spec.languages, lang) {
                    continue;
                }
                let fp = n.file_path.as_deref().or(n.path.as_deref()).unwrap_or("");
                for key in ["attributes", "decorators"] {
                    let Some(arr) = n.prop(key).and_then(Value::as_array) else {
                        continue;
                    };
                    for item in arr.iter().filter_map(Value::as_str) {
                        let clean = item.trim().trim_start_matches('@');
                        if spec
                            .match_decorators
                            .iter()
                            .any(|d| clean.starts_with(d.as_str()))
                        {
                            let target_name = format!("{}:{}", spec.id, n.name);
                            let tid =
                                format!("ws:det:{}:{target_name}", nk.label().to_ascii_lowercase());
                            if existing_ids.insert(tid.clone()) {
                                new_nodes.push(
                                    ExtractedNode::new(&tid, nk, &target_name)
                                        .with_path(fp)
                                        .with_file_path(fp)
                                        .with_prop("detector_id", json!(spec.id))
                                        .with_prop("is_semantic_entity", json!(true)),
                                );
                                emitted += 1;
                            }
                            edges.push(ExtractedEdge::new(&n.id, &tid, rk));
                        }
                    }
                }
            }
        }
    }

    nodes.append(&mut new_nodes);
    emitted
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

fn applies_to_lang(langs: &[String], lang: &str) -> bool {
    langs.is_empty()
        || langs
            .iter()
            .any(|l| l == "*" || l.eq_ignore_ascii_case(lang))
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
