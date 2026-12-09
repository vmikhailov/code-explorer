//! Rich ontology node-kind metadata loader for `taxonomy --kind <Kind>` / `get_taxonomy(kind=...)`.
//!
//! Backed by the canonical `ontology_schema.json` bundled in the workspace so CLI and MCP return
//! full `purpose`, `properties`, `outbound_relationships`, `inbound_relationships`, and
//! `sample_cypher` specifications matching v1 parity.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write;
use std::sync::LazyLock;

use ce_ontology::{NodeKind, OntologyLayer};
use ce_storage::Taxonomy;
use serde_json::{Map, Value, json};

/// Universal node columns factored out of every per-kind property list in compact taxonomy output.
pub const COMMON_PROPERTY_KEYS: &[&str] = &["id", "name", "path", "file_path"];

const SEMANTICS_ATTRIBUTES: &str = "Direct AST annotations/decorators declared on that symbol only (comma-separated, never inherited or rolled up from child methods)";
const SEMANTICS_INHERITANCE: &str = "Type.extends and Type.implements hold declared base/interface names (including external framework types); INHERITS_FROM and IMPLEMENTS edges connect types defined inside the workspace";
const SEMANTICS_MEMBER_ACCESS: &str = "(Member)-[r:ACCESSED_BY]->(Function) is emitted only when methods/operations are invoked on Member inside Function (r.operation holds comma-separated invoked method names; unused injections or plain argument passing do not emit ACCESSED_BY)";
const SEMANTICS_CALL_RESOLUTION: &str = "(caller:Function)-[:CALLS]->(callee:Function) resolves each call site to its declaring Type ((Type)-[:HAS_METHOD]->(callee), distinguishing interface methods from static extension/helper methods and overloads via Function.id)";
const SEMANTICS_SOURCE_SNIPPETS: &str = "Use fetch_code_snippets (nodes YAML list of {file_path, start_line, end_line}, workspacePath) to batch-read exact node line ranges";

const ONTOLOGY_SCHEMA_JSON: &str =
    include_str!("../../ce-http-server/src/ontology_schema.json");

struct SchemaKindSpec {
    purpose: String,
    properties: Map<String, Value>,
    outbound_relationships: Vec<String>,
    inbound_relationships: Vec<String>,
    sample_cypher: Option<String>,
}

static SCHEMA_SPECS: LazyLock<HashMap<String, SchemaKindSpec>> = LazyLock::new(|| {
    let mut map = HashMap::new();
    let Ok(root) = serde_json::from_str::<Value>(ONTOLOGY_SCHEMA_JSON) else {
        return map;
    };
    let Some(nodes) = root.get("nodes").and_then(Value::as_array) else {
        return map;
    };

    let mut common_props = Map::new();
    if let Some(cprops) = root.get("commonProperties").and_then(Value::as_array) {
        for p in cprops {
            let Some(name) = p.get("name").and_then(Value::as_str) else {
                continue;
            };
            let ty = p.get("type").and_then(Value::as_str).unwrap_or("string");
            let desc = p.get("description").and_then(Value::as_str).unwrap_or("");
            let formatted = if desc.is_empty() {
                ty.to_owned()
            } else {
                format!("{ty} - {desc}")
            };
            common_props.insert(name.to_owned(), json!(formatted));
        }
    }

    for node in nodes {
        let Some(kind) = node.get("kind").and_then(Value::as_str) else {
            continue;
        };
        let purpose = node
            .get("purpose")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();

        let mut properties = common_props.clone();
        if let Some(props) = node.get("properties").and_then(Value::as_array) {
            for p in props {
                let Some(name) = p.get("name").and_then(Value::as_str) else {
                    continue;
                };
                let ty = p.get("type").and_then(Value::as_str).unwrap_or("string");
                let desc = p.get("description").and_then(Value::as_str).unwrap_or("");
                let formatted = if desc.is_empty() {
                    ty.to_owned()
                } else {
                    format!("{ty} - {desc}")
                };
                properties.insert(name.to_owned(), json!(formatted));
            }
        }

        let mut outbound: Vec<String> = node
            .get("outEdges")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|e| {
                        let rel = e.get("rel").and_then(Value::as_str)?;
                        let to = e.get("toKind").and_then(Value::as_str)?;
                        Some(format!("{rel} -> {to}"))
                    })
                    .collect()
            })
            .unwrap_or_default();
        outbound.sort();
        outbound.dedup();

        let mut inbound: Vec<String> = node
            .get("inEdges")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|e| {
                        let from = e.get("fromKind").and_then(Value::as_str)?;
                        let rel = e.get("rel").and_then(Value::as_str)?;
                        Some(format!("{from} -{rel}-> {kind}"))
                    })
                    .collect()
            })
            .unwrap_or_default();
        inbound.sort();
        inbound.dedup();

        let sample_cypher = node
            .get("sampleCypher")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        map.insert(
            kind.to_ascii_lowercase(),
            SchemaKindSpec {
                purpose,
                properties,
                outbound_relationships: outbound,
                inbound_relationships: inbound,
                sample_cypher,
            },
        );
    }
    map
});

/// Builds the full `get_taxonomy(kind=...)` payload for `kind`.
pub fn build_kind_definition_payload(kind: NodeKind) -> Value {
    let label = kind.label();
    let concrete: Vec<&'static str> = kind
        .expand_concrete()
        .iter()
        .map(|k| k.label())
        .collect();

    let mut obj = Map::new();
    obj.insert("kind".into(), json!(label));
    obj.insert("id".into(), json!(kind.id()));
    obj.insert("is_abstract".into(), json!(kind.is_abstract()));
    obj.insert("concrete_kinds".into(), json!(concrete));

    if let Some(spec) = SCHEMA_SPECS.get(&label.to_ascii_lowercase()) {
        if !spec.purpose.is_empty() {
            obj.insert("purpose".into(), json!(spec.purpose));
        }
        if !spec.properties.is_empty() {
            obj.insert("properties".into(), Value::Object(spec.properties.clone()));
        }
        if !spec.outbound_relationships.is_empty() {
            obj.insert(
                "outbound_relationships".into(),
                json!(spec.outbound_relationships),
            );
        }
        if !spec.inbound_relationships.is_empty() {
            obj.insert(
                "inbound_relationships".into(),
                json!(spec.inbound_relationships),
            );
        }
        if let Some(ref cypher) = spec.sample_cypher {
            obj.insert("sample_cypher".into(), json!(cypher));
        }
    }

    Value::Object(obj)
}

fn is_hidden_taxonomy_kind(label: &str) -> bool {
    match NodeKind::from_label(label) {
        Some(kind) => {
            kind.is_system_node() || matches!(kind, NodeKind::Domain | NodeKind::BoundedContext)
        }
        None => false,
    }
}

fn is_hidden_taxonomy_relationship(rel: &str) -> bool {
    rel.eq_ignore_ascii_case("BELONGS_TO_DOMAIN")
}

fn is_common_or_system_property(prop: &str) -> bool {
    if COMMON_PROPERTY_KEYS
        .iter()
        .any(|k| k.eq_ignore_ascii_case(prop))
    {
        return true;
    }
    matches!(
        prop.to_ascii_lowercase().as_str(),
        "start_col"
            | "end_col"
            | "bg_color"
            | "border_color"
            | "icon"
            | "layerid"
            | "layername"
            | "layerorder"
            | "layercolor"
            | "layericon"
            | "is_semantic_entity"
            | "raw_name"
            | "clean_name"
            | "domain"
            | "bounded_context"
            | "intent_summary"
    )
}

struct CompactTaxonomy {
    relationship_properties: Vec<String>,
    nodes_by_layer: BTreeMap<(u8, &'static str), BTreeMap<String, Vec<String>>>,
    relationships: BTreeMap<String, Vec<String>>,
}

fn build_compact_taxonomy(tax: &Taxonomy) -> CompactTaxonomy {
    let mut nodes_by_layer: BTreeMap<(u8, &'static str), BTreeMap<String, Vec<String>>> =
        BTreeMap::new();

    for nk in &tax.node_kinds {
        if nk.kind.is_empty() || is_hidden_taxonomy_kind(&nk.kind) {
            continue;
        }
        let layer = NodeKind::from_label(&nk.kind)
            .map(NodeKind::layer)
            .unwrap_or(OntologyLayer::L4);
        let mut props: Vec<String> = nk
            .sample_properties
            .iter()
            .filter(|p| !p.is_empty() && !is_common_or_system_property(p))
            .cloned()
            .collect();
        props.sort();
        props.dedup();
        nodes_by_layer
            .entry((layer.as_u8(), layer.taxonomy_key()))
            .or_default()
            .insert(nk.kind.clone(), props);
    }

    // Group observed triples as `rel -> { from_kind -> {to_kind...} }`.
    let mut rels_by_type: BTreeMap<String, BTreeMap<String, BTreeSet<String>>> = BTreeMap::new();
    for t in &tax.triples {
        if t.relationship.is_empty()
            || t.from_kind.is_empty()
            || t.to_kind.is_empty()
            || is_hidden_taxonomy_relationship(&t.relationship)
            || is_hidden_taxonomy_kind(&t.from_kind)
            || is_hidden_taxonomy_kind(&t.to_kind)
        {
            continue;
        }
        rels_by_type
            .entry(t.relationship.clone())
            .or_default()
            .entry(t.from_kind.clone())
            .or_default()
            .insert(t.to_kind.clone());
    }

    let mut relationships: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (rel, sources_map) in rels_by_type {
        let mut by_targets_sig: Vec<(String, Vec<String>)> = Vec::new();
        let mut sig_idx: HashMap<String, usize> = HashMap::new();

        for (src, targets) in sources_map {
            let sig: String = targets.into_iter().collect::<Vec<_>>().join("|");
            if let Some(&idx) = sig_idx.get(&sig) {
                by_targets_sig[idx].1.push(src);
            } else {
                let idx = by_targets_sig.len();
                sig_idx.insert(sig.clone(), idx);
                by_targets_sig.push((sig, vec![src]));
            }
        }

        let pairs: Vec<String> = by_targets_sig
            .into_iter()
            .map(|(targets_sig, sources)| format!("{} -> {}", sources.join("|"), targets_sig))
            .collect();
        relationships.insert(rel, pairs);
    }

    // Fallback when a summary without triples was passed explicitly.
    if relationships.is_empty() {
        for rk in &tax.relationship_kinds {
            if !rk.kind.is_empty() && !is_hidden_taxonomy_relationship(&rk.kind) {
                relationships.entry(rk.kind.clone()).or_default();
            }
        }
    }

    let mut relationship_properties: Vec<String> = tax
        .relationship_properties
        .iter()
        .filter(|p| !p.is_empty())
        .cloned()
        .collect();
    relationship_properties.sort();
    relationship_properties.dedup();

    CompactTaxonomy {
        relationship_properties,
        nodes_by_layer,
        relationships,
    }
}

/// Renders the token-efficient YAML taxonomy shared by MCP `get_taxonomy` and CLI `ce taxonomy`.
///
/// Common node columns (`id`, `name`, `path`, `file_path`) are emitted once under
/// `common_properties` and stripped from every per-kind property list.
pub fn format_taxonomy_yaml(tax: &Taxonomy) -> String {
    let compact = build_compact_taxonomy(tax);
    if compact.nodes_by_layer.is_empty() && compact.relationships.is_empty() {
        return "nodes: {}\nrelationships: {}".to_owned();
    }

    let mut out = String::with_capacity(2048);
    let _ = writeln!(out, "common_properties: [{}]", COMMON_PROPERTY_KEYS.join(", "));
    let _ = writeln!(
        out,
        "relationship_properties: [{}]",
        compact.relationship_properties.join(", ")
    );
    let _ = writeln!(out, "semantics:");
    let _ = writeln!(out, "  attributes: {SEMANTICS_ATTRIBUTES}");
    let _ = writeln!(out, "  inheritance: {SEMANTICS_INHERITANCE}");
    let _ = writeln!(out, "  member_access: {SEMANTICS_MEMBER_ACCESS}");
    let _ = writeln!(out, "  call_resolution: {SEMANTICS_CALL_RESOLUTION}");
    let _ = writeln!(out, "  source_snippets: {SEMANTICS_SOURCE_SNIPPETS}");
    let _ = writeln!(out, "nodes:");
    for ((_, layer_key), layer_nodes) in &compact.nodes_by_layer {
        let _ = writeln!(out, "  {layer_key}:");
        for (label, props) in layer_nodes {
            let _ = writeln!(out, "    {label}: [{}]", props.join(", "));
        }
    }
    let _ = writeln!(out, "relationships:");
    for (rel, pairs) in &compact.relationships {
        let _ = writeln!(out, "  {rel}: [{}]", pairs.join(", "));
    }
    out.trim_end().to_owned()
}

/// Builds the structured JSON equivalent of [`format_taxonomy_yaml`] for `ce taxonomy --format json`.
pub fn build_taxonomy_payload(tax: &Taxonomy) -> Value {
    build_compact_taxonomy_json(tax)
}

/// Builds the structured JSON equivalent of [`format_taxonomy_yaml`] for `ce taxonomy --format json`.
pub fn build_compact_taxonomy_json(tax: &Taxonomy) -> Value {
    let compact = build_compact_taxonomy(tax);
    let mut nodes = Map::new();
    for ((_, layer_key), layer_nodes) in compact.nodes_by_layer {
        let mut layer_map = Map::new();
        for (label, props) in layer_nodes {
            layer_map.insert(label, json!(props));
        }
        nodes.insert(layer_key.to_owned(), Value::Object(layer_map));
    }
    let mut relationships = Map::new();
    for (rel, pairs) in compact.relationships {
        relationships.insert(rel, json!(pairs));
    }
    json!({
        "common_properties": COMMON_PROPERTY_KEYS,
        "relationship_properties": compact.relationship_properties,
        "semantics": {
            "attributes": SEMANTICS_ATTRIBUTES,
            "inheritance": SEMANTICS_INHERITANCE,
            "member_access": SEMANTICS_MEMBER_ACCESS,
            "call_resolution": SEMANTICS_CALL_RESOLUTION,
            "source_snippets": SEMANTICS_SOURCE_SNIPPETS,
        },
        "nodes": nodes,
        "relationships": relationships,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ce_storage::{NodeKindStats, RelationshipKindStats, TaxonomyTriple};

    fn sample_taxonomy() -> Taxonomy {
        Taxonomy {
            total_nodes: 10,
            total_edges: 5,
            node_kinds: vec![
                NodeKindStats {
                    kind: "Endpoint".to_owned(),
                    kind_id: NodeKind::Endpoint.id(),
                    count: 2,
                    sample_properties: vec![
                        "bg_color".to_owned(),
                        "file_path".to_owned(),
                        "id".to_owned(),
                        "name".to_owned(),
                        "path".to_owned(),
                        "route".to_owned(),
                    ],
                },
                NodeKindStats {
                    kind: "File".to_owned(),
                    kind_id: NodeKind::File.id(),
                    count: 3,
                    sample_properties: vec![
                        "file_path".to_owned(),
                        "id".to_owned(),
                        "language".to_owned(),
                        "name".to_owned(),
                        "path".to_owned(),
                    ],
                },
                NodeKindStats {
                    kind: "Function".to_owned(),
                    kind_id: NodeKind::Function.id(),
                    count: 4,
                    sample_properties: vec![
                        "end_col".to_owned(),
                        "end_line".to_owned(),
                        "file_path".to_owned(),
                        "id".to_owned(),
                        "is_async".to_owned(),
                        "name".to_owned(),
                        "path".to_owned(),
                        "start_col".to_owned(),
                        "start_line".to_owned(),
                    ],
                },
                NodeKindStats {
                    kind: "SyntaxStructure".to_owned(),
                    kind_id: NodeKind::SyntaxStructure.id(),
                    count: 1,
                    sample_properties: vec!["id".to_owned()],
                },
                NodeKindStats {
                    kind: "Domain".to_owned(),
                    kind_id: NodeKind::Domain.id(),
                    count: 1,
                    sample_properties: vec!["id".to_owned(), "name".to_owned()],
                },
            ],
            relationship_kinds: vec![
                RelationshipKindStats {
                    kind: "CALLS".to_owned(),
                    kind_id: 1,
                    count: 4,
                },
                RelationshipKindStats {
                    kind: "BELONGS_TO_DOMAIN".to_owned(),
                    kind_id: 51,
                    count: 1,
                },
            ],
            triples: vec![
                TaxonomyTriple {
                    from_kind: "Endpoint".to_owned(),
                    relationship: "CALLS".to_owned(),
                    to_kind: "Function".to_owned(),
                    count: 1,
                },
                TaxonomyTriple {
                    from_kind: "File".to_owned(),
                    relationship: "CALLS".to_owned(),
                    to_kind: "Function".to_owned(),
                    count: 1,
                },
                TaxonomyTriple {
                    from_kind: "Function".to_owned(),
                    relationship: "CALLS".to_owned(),
                    to_kind: "Function".to_owned(),
                    count: 1,
                },
                TaxonomyTriple {
                    from_kind: "Function".to_owned(),
                    relationship: "CALLS".to_owned(),
                    to_kind: "Type".to_owned(),
                    count: 1,
                },
                TaxonomyTriple {
                    from_kind: "Project".to_owned(),
                    relationship: "BELONGS_TO_DOMAIN".to_owned(),
                    to_kind: "Domain".to_owned(),
                    count: 1,
                },
            ],
            relationship_properties: vec!["line".to_owned(), "operation".to_owned()],
        }
    }

    #[test]
    fn format_taxonomy_yaml_factors_out_common_properties_and_hides_system_nodes() {
        let yaml = format_taxonomy_yaml(&sample_taxonomy());
        assert!(yaml.contains("common_properties: [id, name, path, file_path]"));
        assert!(yaml.contains("relationship_properties: [line, operation]"));
        assert!(yaml.contains("  L1_physical:\n    File: [language]"));
        assert!(yaml.contains("  L3_syntactic:\n    Function: [end_line, is_async, start_line]"));
        assert!(yaml.contains("  L4_semantic:\n    Endpoint: [route]"));
        assert!(!yaml.contains("SyntaxStructure"));
        assert!(!yaml.contains("Domain"));
        assert!(!yaml.contains("BELONGS_TO_DOMAIN"));
        assert!(!yaml.contains("bg_color"));
        assert!(!yaml.contains("start_col"));
        assert!(yaml.contains("  CALLS: [Endpoint|File -> Function, Function -> Function|Type]"));
    }

    #[test]
    fn compact_json_matches_deduplicated_structure() {
        let val = build_compact_taxonomy_json(&sample_taxonomy());
        assert_eq!(
            val["common_properties"],
            json!(["id", "name", "path", "file_path"])
        );
        assert_eq!(val["nodes"]["L1_physical"]["File"], json!(["language"]));
        assert_eq!(
            val["nodes"]["L3_syntactic"]["Function"],
            json!(["end_line", "is_async", "start_line"])
        );
        assert!(val["nodes"]["L3_syntactic"].get("SyntaxStructure").is_none());
        assert_eq!(
            val["relationships"]["CALLS"],
            json!(["Endpoint|File -> Function", "Function -> Function|Type"])
        );
    }

    #[test]
    fn format_taxonomy_yaml_handles_empty_graph() {
        assert_eq!(
            format_taxonomy_yaml(&Taxonomy::default()),
            "nodes: {}\nrelationships: {}"
        );
    }
}
