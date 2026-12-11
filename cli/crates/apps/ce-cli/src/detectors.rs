//! Declarative Layer 4 custom YAML detector schema & workspace validator
//! (`.ce/detectors/*.yaml`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ce_ontology::{EndpointVerb, NodeKind, RelationshipKind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AnnotationEndpointRuleSpec {
    #[serde(default)]
    pub annotation_to_http_method: BTreeMap<String, String>,
    #[serde(default)]
    pub route_prefix_annotation_names: Vec<String>,
    #[serde(default)]
    pub protocol: Option<String>,
    #[serde(default)]
    pub framework: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OrmTableRuleSpec {
    #[serde(default)]
    pub table_annotation_names: Vec<String>,
    #[serde(default)]
    pub table_name_arg_names: Vec<String>,
    #[serde(default)]
    pub entity_base_types: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MessagingBrokerRuleSpec {
    #[serde(default)]
    pub protocol: String,
    #[serde(default)]
    pub listener_annotation_names: Vec<String>,
    #[serde(default)]
    pub publish_method_names: Vec<String>,
    #[serde(default)]
    pub publish_receiver_substrings: Vec<String>,
    #[serde(default)]
    pub subscribe_method_names: Vec<String>,
    #[serde(default)]
    pub topic_arg_index: Option<usize>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ClassHierarchySinkRuleSpec {
    #[serde(default, alias = "base_types")]
    pub base_type_names: Vec<String>,
    #[serde(default)]
    pub method_names: Vec<String>,
    #[serde(default = "default_node_kind")]
    pub target_node_kind: String,
    #[serde(default = "default_rel_kind")]
    pub target_relation: String,
    #[serde(default)]
    pub target_name: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AnnotationSinkRuleSpec {
    #[serde(default)]
    pub annotation_names: Vec<String>,
    #[serde(default = "default_node_kind")]
    pub target_node_kind: String,
    #[serde(default = "default_rel_kind")]
    pub target_relation: String,
    #[serde(default)]
    pub target_name: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct YamlDetectorSpec {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub languages: Vec<String>,
    #[serde(default, rename = "type")]
    pub detector_type: String,
    #[serde(default)]
    pub library_role: String,
    #[serde(default)]
    pub domain: String,
    #[serde(default)]
    pub supported_patterns: Vec<String>,
    #[serde(default)]
    pub match_callees: Vec<String>,
    #[serde(default)]
    pub match_decorators: Vec<String>,
    #[serde(default = "default_node_kind")]
    pub emit_node_kind: String,
    #[serde(default = "default_rel_kind")]
    pub emit_rel_kind: String,
    #[serde(default)]
    pub annotation_endpoints: Vec<AnnotationEndpointRuleSpec>,
    #[serde(default)]
    pub orm_tables: Vec<OrmTableRuleSpec>,
    #[serde(default)]
    pub messaging_brokers: Vec<MessagingBrokerRuleSpec>,
    #[serde(default)]
    pub class_hierarchy_sinks: Vec<ClassHierarchySinkRuleSpec>,
    #[serde(default)]
    pub annotation_sinks: Vec<AnnotationSinkRuleSpec>,
    #[serde(skip)]
    pub source_path: String,
}

fn default_schema_version() -> u32 {
    1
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

/// Discovers and parses all `.yaml` / `.yml` custom detectors in `.ce/detectors/`.
pub fn load_workspace_detectors(
    workspace_root: &Path,
) -> (Vec<YamlDetectorSpec>, Vec<DetectorValidationIssue>) {
    let mut specs = Vec::new();
    let mut issues = Vec::new();
    let mut files: Vec<PathBuf> = Vec::new();

    let dir = ce_storage::resolve_ce_data_dir(workspace_root).join("detectors");
    if dir.is_dir() {
        collect_yaml_files(&dir, &mut files);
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
    let has_any_rule = !spec.match_callees.is_empty()
        || !spec.match_decorators.is_empty()
        || !spec.annotation_endpoints.is_empty()
        || !spec.orm_tables.is_empty()
        || !spec.messaging_brokers.is_empty()
        || !spec.class_hierarchy_sinks.is_empty()
        || !spec.annotation_sinks.is_empty();
    if !has_any_rule {
        return Some(format!(
            "Detector '{}': specify at least one rule in 'match_callees', 'match_decorators', 'annotation_endpoints', 'orm_tables', 'messaging_brokers', 'class_hierarchy_sinks', or 'annotation_sinks'.",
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
    for (idx, ep) in spec.annotation_endpoints.iter().enumerate() {
        if ep.annotation_to_http_method.is_empty() {
            return Some(format!(
                "Detector '{}': annotation_endpoints[{idx}] must define at least one annotation_to_http_method mapping.",
                spec.id
            ));
        }
        for (ann, verb) in &ep.annotation_to_http_method {
            if !verb.eq_ignore_ascii_case("ANY") && EndpointVerb::from_token_ci(verb).is_none() {
                return Some(format!(
                    "Detector '{}': annotation_endpoints[{idx}] maps '{ann}' to unknown HTTP/endpoint verb '{verb}'.",
                    spec.id
                ));
            }
        }
    }
    for (idx, orm) in spec.orm_tables.iter().enumerate() {
        if orm.table_annotation_names.is_empty() && orm.entity_base_types.is_empty() {
            return Some(format!(
                "Detector '{}': orm_tables[{idx}] must specify 'table_annotation_names' or 'entity_base_types'.",
                spec.id
            ));
        }
    }
    for (idx, broker) in spec.messaging_brokers.iter().enumerate() {
        if broker.protocol.trim().is_empty() {
            return Some(format!(
                "Detector '{}': messaging_brokers[{idx}] must specify non-empty 'protocol'.",
                spec.id
            ));
        }
        if broker.listener_annotation_names.is_empty()
            && broker.publish_method_names.is_empty()
            && broker.subscribe_method_names.is_empty()
        {
            return Some(format!(
                "Detector '{}': messaging_brokers[{idx}] must specify at least one listener annotation or publish/subscribe method.",
                spec.id
            ));
        }
    }
    for (idx, sink) in spec.class_hierarchy_sinks.iter().enumerate() {
        if sink.base_type_names.is_empty() {
            return Some(format!(
                "Detector '{}': class_hierarchy_sinks[{idx}] must specify 'base_type_names'.",
                spec.id
            ));
        }
        if NodeKind::from_label(&sink.target_node_kind).is_none() {
            return Some(format!(
                "Detector '{}': class_hierarchy_sinks[{idx}] has unknown target_node_kind '{}'.",
                spec.id, sink.target_node_kind
            ));
        }
        if RelationshipKind::from_label(&sink.target_relation).is_none() {
            return Some(format!(
                "Detector '{}': class_hierarchy_sinks[{idx}] has unknown ontology target_relation '{}'.",
                spec.id, sink.target_relation
            ));
        }
    }
    for (idx, sink) in spec.annotation_sinks.iter().enumerate() {
        if sink.annotation_names.is_empty() {
            return Some(format!(
                "Detector '{}': annotation_sinks[{idx}] must specify 'annotation_names'.",
                spec.id
            ));
        }
        if NodeKind::from_label(&sink.target_node_kind).is_none() {
            return Some(format!(
                "Detector '{}': annotation_sinks[{idx}] has unknown target_node_kind '{}'.",
                spec.id, sink.target_node_kind
            ));
        }
        if RelationshipKind::from_label(&sink.target_relation).is_none() {
            return Some(format!(
                "Detector '{}': annotation_sinks[{idx}] has unknown ontology target_relation '{}'.",
                spec.id, sink.target_relation
            ));
        }
    }
    None
}

/// Returns the JSON Schema for `.ce/detectors/*.yaml`.
pub fn detector_json_schema() -> Value {
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "CodeExplorer Declarative YAML Detector",
        "type": "object",
        "required": ["id", "name"],
        "properties": {
            "schema_version": { "type": "integer", "default": 1 },
            "id": { "type": "string", "description": "Unique detector identifier" },
            "name": { "type": "string", "description": "Human-readable detector title" },
            "languages": {
                "type": "array",
                "items": { "type": "string" },
                "description": "Target languages (e.g. ['typescript', 'csharp', 'java'] or ['*'])"
            },
            "type": { "type": "string", "description": "Extension category (e.g. framework, library, database)" },
            "library_role": { "type": "string", "description": "Semantic library role (e.g. web_service, orm, messaging)" },
            "domain": { "type": "string", "description": "Semantic extension domain (http, db, messaging, cache, job)" },
            "supported_patterns": {
                "type": "array",
                "items": { "type": "string" },
                "description": "Package/import wildcard patterns activating this detector"
            },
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
            "emit_rel_kind": { "type": "string", "default": "SERVICE_CALL" },
            "annotation_endpoints": {
                "type": "array",
                "description": "Declarative annotation-to-HTTP endpoint mappings",
                "items": {
                    "type": "object",
                    "required": ["annotation_to_http_method"],
                    "properties": {
                        "annotation_to_http_method": {
                            "type": "object",
                            "additionalProperties": { "type": "string" }
                        },
                        "route_prefix_annotation_names": {
                            "type": "array",
                            "items": { "type": "string" }
                        },
                        "protocol": { "type": "string" },
                        "framework": { "type": "string" }
                    }
                }
            },
            "orm_tables": {
                "type": "array",
                "description": "Declarative ORM entity-to-table mappings",
                "items": {
                    "type": "object",
                    "properties": {
                        "table_annotation_names": { "type": "array", "items": { "type": "string" } },
                        "table_name_arg_names": { "type": "array", "items": { "type": "string" } },
                        "entity_base_types": { "type": "array", "items": { "type": "string" } }
                    }
                }
            },
            "messaging_brokers": {
                "type": "array",
                "description": "Declarative messaging broker publish/subscribe rules",
                "items": {
                    "type": "object",
                    "required": ["protocol"],
                    "properties": {
                        "protocol": { "type": "string" },
                        "listener_annotation_names": { "type": "array", "items": { "type": "string" } },
                        "publish_method_names": { "type": "array", "items": { "type": "string" } },
                        "publish_receiver_substrings": { "type": "array", "items": { "type": "string" } },
                        "subscribe_method_names": { "type": "array", "items": { "type": "string" } },
                        "topic_arg_index": { "type": "integer", "minimum": 0 }
                    }
                }
            },
            "class_hierarchy_sinks": {
                "type": "array",
                "description": "Declarative base-type/inheritance sink rules",
                "items": {
                    "type": "object",
                    "required": ["base_type_names"],
                    "properties": {
                        "base_type_names": { "type": "array", "items": { "type": "string" } },
                        "method_names": { "type": "array", "items": { "type": "string" } },
                        "target_node_kind": { "type": "string", "default": "ExternalService" },
                        "target_relation": { "type": "string", "default": "SERVICE_CALL" },
                        "target_name": { "type": "string" }
                    }
                }
            },
            "annotation_sinks": {
                "type": "array",
                "description": "Declarative annotation sink rules",
                "items": {
                    "type": "object",
                    "required": ["annotation_names"],
                    "properties": {
                        "annotation_names": { "type": "array", "items": { "type": "string" } },
                        "target_node_kind": { "type": "string", "default": "ExternalService" },
                        "target_relation": { "type": "string", "default": "SERVICE_CALL" },
                        "target_name": { "type": "string" }
                    }
                }
            }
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
