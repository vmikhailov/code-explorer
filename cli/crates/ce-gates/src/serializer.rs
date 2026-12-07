use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::{GateError, GateResult};
use crate::models::{
    GateBaseline, GateCategory, GateRatchetSettings, GateSeverity, GateThresholdSettings,
    InvariantDimension, InvariantScope, SemanticGate,
};

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct RawGateDefinition {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    platform: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    dimension: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    severity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    remediation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    message_template: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    target_template: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    thresholds: Option<GateThresholdSettings>,
    #[serde(default)]
    query: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ratchet: Option<GateRatchetSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parameters: Option<BTreeMap<String, String>>,
}

/// Handles YAML serialization/deserialization for Semantic Gates and JSON for Baselines.
pub struct GateSerializer;

impl GateSerializer {
    /// Deserializes a single Semantic Gate from YAML.
    pub fn deserialize_gate(yaml_content: &str, source: &str) -> GateResult<SemanticGate> {
        let raw: RawGateDefinition =
            serde_yaml::from_str(yaml_content).map_err(|e| GateError::Yaml {
                source_name: source.to_owned(),
                message: e.to_string(),
            })?;
        map_raw_gate(raw, source)
    }

    /// Deserializes one or more Semantic Gates from a (possibly multi-document `---`) YAML file.
    pub fn deserialize_gates(yaml_content: &str, source: &str) -> GateResult<Vec<SemanticGate>> {
        let mut gates = Vec::new();
        for doc in serde_yaml::Deserializer::from_str(yaml_content) {
            let value = serde_yaml::Value::deserialize(doc).map_err(|e| GateError::Yaml {
                source_name: source.to_owned(),
                message: e.to_string(),
            })?;
            if value.is_null() {
                continue;
            }
            let raw: RawGateDefinition =
                serde_yaml::from_value(value).map_err(|e| GateError::Yaml {
                    source_name: source.to_owned(),
                    message: e.to_string(),
                })?;
            gates.push(map_raw_gate(raw, source)?);
        }
        Ok(gates)
    }

    /// Serializes a Semantic Gate to camelCase YAML.
    pub fn serialize_gate(gate: &SemanticGate) -> GateResult<String> {
        let raw = RawGateDefinition {
            id: Some(gate.id.clone()),
            category: Some(gate.category.as_str().to_owned()),
            platform: Some(gate.platform.clone()),
            scope: Some(gate.scope.as_str().to_owned()),
            dimension: Some(gate.dimension.as_str().to_owned()),
            name: Some(gate.name.clone()),
            severity: Some(gate.severity.as_str().to_owned()),
            description: gate.description.clone(),
            remediation: gate.remediation.clone(),
            message: gate.message.clone(),
            message_template: None,
            target: gate.target.clone(),
            target_template: None,
            thresholds: gate.thresholds.clone(),
            query: Some(gate.query.clone()),
            ratchet: Some(gate.ratchet.clone()),
            parameters: if gate.parameters.is_empty() {
                None
            } else {
                Some(gate.parameters.clone())
            },
        };
        serde_yaml::to_string(&raw).map_err(|e| GateError::Yaml {
            source_name: gate.id.clone(),
            message: e.to_string(),
        })
    }

    /// Deserializes a gate baseline from camelCase JSON.
    pub fn deserialize_baseline(json_content: &str) -> GateResult<GateBaseline> {
        Ok(serde_json::from_str(json_content)?)
    }

    /// Serializes a gate baseline to pretty-printed camelCase JSON.
    pub fn serialize_baseline(baseline: &GateBaseline) -> GateResult<String> {
        Ok(serde_json::to_string_pretty(baseline)?)
    }
}

fn map_raw_gate(raw: RawGateDefinition, source: &str) -> GateResult<SemanticGate> {
    let id = raw
        .id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            GateError::Validation(format!(
                "Gate definition in '{source}' must contain an 'id' field."
            ))
        })?
        .to_owned();

    let query = raw
        .query
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            GateError::Validation(format!("Gate '{id}' must contain a 'query' field."))
        })?
        .to_owned();

    let category = raw
        .category
        .as_deref()
        .map(GateCategory::from_lenient)
        .unwrap_or_default();

    let platform = raw
        .platform
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .unwrap_or_else(|| "agnostic".to_owned());

    let scope = raw
        .scope
        .as_deref()
        .map(InvariantScope::from_lenient)
        .unwrap_or_default();

    let dimension = raw
        .dimension
        .as_deref()
        .map(InvariantDimension::from_lenient)
        .unwrap_or_default();

    let severity = raw
        .severity
        .as_deref()
        .map(GateSeverity::from_lenient)
        .unwrap_or_default();

    let name = raw
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&id)
        .to_owned();

    let message = raw
        .message
        .or(raw.message_template)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    let target = raw
        .target
        .or(raw.target_template)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    let thresholds = raw
        .thresholds
        .filter(|t| t.warning.is_some() || t.error.is_some());

    Ok(SemanticGate {
        id,
        category,
        platform,
        scope,
        dimension,
        name,
        severity,
        description: raw.description.map(|s| s.trim().to_owned()),
        remediation: raw.remediation.map(|s| s.trim().to_owned()),
        message,
        target,
        thresholds,
        query,
        ratchet: raw.ratchet.unwrap_or_default(),
        parameters: raw.parameters.unwrap_or_default(),
        source: source.to_owned(),
    })
}
