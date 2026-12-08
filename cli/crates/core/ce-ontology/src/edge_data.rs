//! Strongly-typed edge property payloads (`EdgeData`) eliminating ad-hoc JSON maps on edges.

use serde::{Deserialize, Serialize, Serializer};

use crate::CallLiteralRole;

/// Compact typed payload attached to a graph edge.
///
/// Most structural edges carry [`EdgeData::None`] (persisted as SQL `NULL` in `edges.properties`
/// with zero heap allocation).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub enum EdgeData {
    #[default]
    None,
    Call(CallEdgeProps),
    Dependency(DependencyEdgeProps),
    LiteralArg(LiteralArgEdgeProps),
    DataAccess(DataAccessEdgeProps),
    Confidence(ConfidenceEdgeProps),
}

impl EdgeData {
    #[inline]
    pub const fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }

    /// Returns a view that serializes the inner struct fields as a flat JSON object (`{ ... }`),
    /// matching SQLite `edges.properties` JSONB storage without an outer enum wrapper tag.
    #[inline]
    pub const fn as_flat_properties(&self) -> FlatEdgeProperties<'_> {
        FlatEdgeProperties(self)
    }
}

/// Flat serde serializer wrapper for [`EdgeData`].
pub struct FlatEdgeProperties<'a>(&'a EdgeData);

impl Serialize for FlatEdgeProperties<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            EdgeData::None => EmptyProps {}.serialize(serializer),
            EdgeData::Call(p) => p.serialize(serializer),
            EdgeData::Dependency(p) => p.serialize(serializer),
            EdgeData::LiteralArg(p) => p.serialize(serializer),
            EdgeData::DataAccess(p) => p.serialize(serializer),
            EdgeData::Confidence(p) => p.serialize(serializer),
        }
    }
}

#[derive(Serialize)]
struct EmptyProps {}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallEdgeProps {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub col: Option<u32>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_dynamic: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DependencyEdgeProps {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_workspace_inherited: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiteralArgEdgeProps {
    pub arg_index: u16,
    #[serde(with = "call_literal_role_serde")]
    pub role: CallLiteralRole,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataAccessEdgeProps {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConfidenceEdgeProps {
    pub score: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}

#[inline]
const fn is_false(b: &bool) -> bool {
    !*b
}

mod call_literal_role_serde {
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::CallLiteralRole;

    pub fn serialize<S: Serializer>(val: &CallLiteralRole, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(val.as_str())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<CallLiteralRole, D::Error> {
        let raw = String::deserialize(d)?;
        match raw.as_str() {
            "Logging" => Ok(CallLiteralRole::Logging),
            "Assertion" => Ok(CallLiteralRole::Assertion),
            "Exception" => Ok(CallLiteralRole::Exception),
            "Config" => Ok(CallLiteralRole::Config),
            "Routing" => Ok(CallLiteralRole::Routing),
            "QueryBuilder" => Ok(CallLiteralRole::QueryBuilder),
            "Formatting" => Ok(CallLiteralRole::Formatting),
            "Reflection" => Ok(CallLiteralRole::Reflection),
            "Numeric" => Ok(CallLiteralRole::Numeric),
            _ => Ok(CallLiteralRole::Business),
        }
    }
}
