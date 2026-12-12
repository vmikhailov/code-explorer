//! Ported from `ToonYamlSerializerTests.cs` (16 tests).

use ce_ontology::{NodeKind, RelationshipKind};
use ce_server::taxonomy_meta::{
    COMMON_PROPERTY_KEYS, build_kind_definition_payload, format_taxonomy_yaml,
};
use ce_server::toon_yaml::{
    OrderedValue, STANDBY_MESSAGE_YAML, parse_yaml_or_json, serialize_cypher_result_yaml,
    serialize_toon, serialize_yaml,
};
use ce_storage::{
    CE_DIR, GRAPH_DB_FILE, GraphStore, IndexedEdgeRecord, IndexedGraphWriter, IndexedNodeRecord,
    NodeKindStats, QueryResult, RelationshipKindStats, Taxonomy, TaxonomyTriple,
};
use serde_json::json;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempDbDir {
    dir: PathBuf,
}

impl TempDbDir {
    fn new(tag: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("ce_srv_toon_{tag}_{}_{}", std::process::id(), id));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self { dir }
    }
}

impl Drop for TempDbDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn serialize_toon_uniform_object_array_produces_tabular_layout() {
    let json = r#"[
      {"name": "OrdersController", "type": "Class", "startLine": 3, "endLine": 7},
      {"name": "chargeOrder", "type": "Function", "startLine": 5, "endLine": 6}
    ]"#;

    let toon = serialize_toon(json).expect("serialize toon");
    assert!(toon.starts_with("[name,type,startLine,endLine]:"), "got:\n{toon}");
    assert!(toon.contains("  OrdersController,Class,3,7"), "got:\n{toon}");
    assert!(toon.contains("  chargeOrder,Function,5,6"), "got:\n{toon}");
}

#[test]
fn serialize_toon_escapes_commas_and_quotes_in_values() {
    let json = r#"[
      {"name": "hello, world", "desc": "says \"hi\""}
    ]"#;

    let toon = serialize_toon(json).expect("serialize toon");
    assert!(toon.contains("\"hello, world\""), "got:\n{toon}");
    assert!(toon.contains("\"says \"\"hi\"\"\""), "got:\n{toon}");
}

#[test]
fn serialize_toon_handles_null_and_boolean_primitives() {
    let json = r#"[
      {"id": 1, "isActive": true, "extra": null}
    ]"#;

    let toon = serialize_toon(json).expect("serialize toon");
    assert!(toon.contains("  1,true,-"), "got:\n{toon}");
}

#[test]
fn serialize_yaml_object_with_nested_array_produces_valid_yaml() {
    let json = r#"{
      "workspace": "Demo",
      "projects": [
        {"name": "Core", "lang": "C#"},
        {"name": "Web", "lang": "TypeScript"}
      ]
    }"#;

    let yaml = serialize_yaml(json).expect("serialize yaml");
    assert!(yaml.contains("workspace: Demo"), "got:\n{yaml}");
    assert!(yaml.contains("projects:"), "got:\n{yaml}");
    assert!(yaml.contains("- name: Core"), "got:\n{yaml}");
    assert!(yaml.contains("  lang: \"C#\""), "got:\n{yaml}");
}

#[test]
fn standby_message_uses_yaml_format() {
    assert!(STANDBY_MESSAGE_YAML.starts_with("status: standby"));
}

#[test]
fn serialize_yaml_scalar_array_formats_inline_and_omits_empty_values() {
    let json = r#"{
      "name": "Endpoint",
      "properties": ["id", "name", "route"],
      "emptyArr": [],
      "emptyStr": "",
      "nullVal": null
    }"#;

    let yaml = serialize_yaml(json).expect("serialize yaml");
    assert!(yaml.contains("name: Endpoint"), "got:\n{yaml}");
    assert!(yaml.contains("properties: [id, name, route]"), "got:\n{yaml}");
    assert!(!yaml.contains("emptyArr"));
    assert!(!yaml.contains("emptyStr"));
    assert!(!yaml.contains("nullVal"));
}

#[test]
fn parse_yaml_or_json_parses_block_yaml_and_flow_syntax() {
    let yaml = "\
- name: wsName
  type: string
  required: true
  description: Name of the workspace
";

    let parsed = parse_yaml_or_json(yaml);
    let arr = parsed.as_array().expect("expected array");
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0].get("name").and_then(OrderedValue::as_str), Some("wsName"));
    assert_eq!(arr[0].get("required").and_then(OrderedValue::as_bool), Some(true));
}

#[test]
fn format_taxonomy_yaml_separates_common_props_nodes_and_grouped_relationships() {
    let tax = Taxonomy {
        total_nodes: 4,
        total_edges: 4,
        node_kinds: vec![
            NodeKindStats {
                kind: "Endpoint".to_owned(),
                kind_id: NodeKind::Endpoint.id(),
                count: 1,
                sample_properties: vec![
                    "id".into(),
                    "name".into(),
                    "path".into(),
                    "file_path".into(),
                    "route".into(),
                    "bg_color".into(),
                ],
            },
            NodeKindStats {
                kind: "File".to_owned(),
                kind_id: NodeKind::File.id(),
                count: 1,
                sample_properties: vec![
                    "id".into(),
                    "name".into(),
                    "path".into(),
                    "file_path".into(),
                    "language".into(),
                ],
            },
            NodeKindStats {
                kind: "Function".to_owned(),
                kind_id: NodeKind::Function.id(),
                count: 1,
                sample_properties: vec![
                    "id".into(),
                    "name".into(),
                    "path".into(),
                    "file_path".into(),
                    "is_async".into(),
                ],
            },
            NodeKindStats {
                kind: "SyntaxStructure".to_owned(),
                kind_id: NodeKind::SyntaxStructure.id(),
                count: 1,
                sample_properties: vec!["id".into()],
            },
        ],
        relationship_kinds: vec![RelationshipKindStats {
            kind: "CALLS".to_owned(),
            kind_id: 1,
            count: 4,
        }],
        triples: vec![
            TaxonomyTriple {
                from_kind: "Endpoint".into(),
                relationship: "CALLS".into(),
                to_kind: "Function".into(),
                count: 1,
            },
            TaxonomyTriple {
                from_kind: "File".into(),
                relationship: "CALLS".into(),
                to_kind: "Function".into(),
                count: 1,
            },
            TaxonomyTriple {
                from_kind: "Function".into(),
                relationship: "CALLS".into(),
                to_kind: "Function".into(),
                count: 1,
            },
            TaxonomyTriple {
                from_kind: "Function".into(),
                relationship: "CALLS".into(),
                to_kind: "Type".into(),
                count: 1,
            },
        ],
        relationship_properties: vec![
            "call_count".into(),
            "category".into(),
            "dependency_type".into(),
            "file_path".into(),
            "hops".into(),
            "line".into(),
            "operation".into(),
        ],
    };

    let yaml = format_taxonomy_yaml(&tax);
    assert!(yaml.contains("common_properties: [id, name, path, file_path]"), "got:\n{yaml}");
    assert!(
        yaml.contains("relationship_properties: [call_count, category, dependency_type, file_path, hops, line, operation]"),
        "got:\n{yaml}"
    );
    assert!(yaml.contains("  L1_physical:"), "got:\n{yaml}");
    assert!(yaml.contains("    File: [language]"), "got:\n{yaml}");
    assert!(yaml.contains("  L3_syntactic:"), "got:\n{yaml}");
    assert!(yaml.contains("    Function: [is_async]"), "got:\n{yaml}");
    assert!(yaml.contains("  L4_semantic:"), "got:\n{yaml}");
    assert!(yaml.contains("    Endpoint: [route]"), "got:\n{yaml}");
    assert!(!yaml.contains("SyntaxStructure"));
    assert!(!yaml.contains("bg_color"));
    assert!(
        yaml.contains("  CALLS: [Endpoint|File -> Function, Function -> Function|Type]"),
        "got:\n{yaml}"
    );
}

#[test]
fn format_taxonomy_yaml_hides_domain_and_bounded_context_labels_edges_and_properties() {
    let tax = Taxonomy {
        total_nodes: 3,
        total_edges: 2,
        node_kinds: vec![
            NodeKindStats {
                kind: "Project".into(),
                kind_id: NodeKind::Project.id(),
                count: 1,
                sample_properties: vec![
                    "id".into(),
                    "name".into(),
                    "path".into(),
                    "file_path".into(),
                    "language".into(),
                    "domain".into(),
                    "bounded_context".into(),
                    "intent_summary".into(),
                ],
            },
            NodeKindStats {
                kind: "Domain".into(),
                kind_id: NodeKind::Domain.id(),
                count: 1,
                sample_properties: vec!["id".into(), "name".into(), "path".into()],
            },
            NodeKindStats {
                kind: "BoundedContext".into(),
                kind_id: NodeKind::BoundedContext.id(),
                count: 1,
                sample_properties: vec!["id".into(), "name".into(), "path".into()],
            },
        ],
        relationship_kinds: vec![
            RelationshipKindStats {
                kind: "BELONGS_TO_DOMAIN".into(),
                kind_id: 51,
                count: 1,
            },
            RelationshipKindStats {
                kind: "CONTAINS".into(),
                kind_id: 2,
                count: 1,
            },
        ],
        triples: vec![
            TaxonomyTriple {
                from_kind: "Project".into(),
                relationship: "BELONGS_TO_DOMAIN".into(),
                to_kind: "Domain".into(),
                count: 1,
            },
            TaxonomyTriple {
                from_kind: "Project".into(),
                relationship: "CONTAINS".into(),
                to_kind: "File".into(),
                count: 1,
            },
        ],
        relationship_properties: vec![],
    };

    let yaml = format_taxonomy_yaml(&tax);
    assert!(yaml.contains("    Project: [language]"), "got:\n{yaml}");
    assert!(!yaml.contains("Domain:"));
    assert!(!yaml.contains("BoundedContext"));
    assert!(!yaml.contains("L5_logical"));
    assert!(!yaml.contains("BELONGS_TO_DOMAIN"));
    assert!(!yaml.contains("bounded_context"));
    assert!(!yaml.contains("intent_summary"));
}

#[test]
fn ontology_registry_resolves_system_nodes_properties_and_common_properties() {
    assert_eq!(COMMON_PROPERTY_KEYS, &["id", "name", "path", "file_path"]);
    assert!(NodeKind::SyntaxStructure.is_system_node());
    assert!(NodeKind::ProjectSyntax.is_system_node());
    assert!(NodeKind::Counter.is_system_node());
    assert!(!NodeKind::Function.is_system_node());

    let fn_def = build_kind_definition_payload(NodeKind::Function);
    let fn_str = fn_def.to_string();
    assert!(fn_str.contains("start_line"), "got: {fn_str}");
    assert!(!fn_str.contains("stage_order"));
    assert!(!fn_str.contains("end_col"));
}

#[test]
fn serialize_yaml_cypher_query_result_distinguishes_empty_string_from_null_and_quotes_commas() {
    let cols = vec!["project".into(), "path".into(), "operations".into()];
    let result = QueryResult {
        columns: cols,
        rows: vec![
            vec![json!("root"), json!(""), serde_json::Value::Null],
            vec![
                json!("ModA"),
                json!("src/ModA"),
                json!("GetAsync, QueryIndex, SaveAsync"),
            ],
            vec![json!("ModB"), json!("src/ModB"), json!("Query")],
            vec![json!("ModC"), json!("src/ModC"), json!("Save")],
            vec![json!("ModD"), json!("src/ModD"), json!("Delete")],
        ],
    };

    let yaml = serialize_cypher_result_yaml(&result);
    assert!(
        yaml.starts_with("columns: [project, path, operations]"),
        "got:\n{yaml}"
    );
    assert!(yaml.contains("- [root, \"\", null]"), "got:\n{yaml}");
    assert!(
        yaml.contains("- [ModA, src/ModA, \"GetAsync, QueryIndex, SaveAsync\"]"),
        "got:\n{yaml}"
    );
}

#[test]
fn accessed_by_edge_query_and_yaml_preserves_distinct_member_operations() {
    let tmp = TempDbDir::new("op_merge");
    let db_path = tmp.dir.join(CE_DIR).join(GRAPH_DB_FILE);
    let nodes = vec![
        IndexedNodeRecord {
            nid: 1,
            id: "ws:m:session",
            kind: NodeKind::Member,
            name: "_session",
            path: None,
            file_path: None,
            properties_json: "{}".to_owned(),
        },
        IndexedNodeRecord {
            nid: 2,
            id: "ws:fn:index",
            kind: NodeKind::Function,
            name: "Index",
            path: None,
            file_path: None,
            properties_json: "{}".to_owned(),
        },
    ];
    let edges = vec![IndexedEdgeRecord {
        from_nid: 1,
        to_nid: 2,
        kind: RelationshipKind::AccessedBy,
        properties_json: Some(
            r#"{"operation":"GetAsync, QueryIndex, SaveAsync","call_count":4}"#.to_owned(),
        ),
    }];
    IndexedGraphWriter::write_atomic(&db_path, &tmp.dir, &nodes, &edges, &[], &[], false)
        .expect("write graph");

    let store = GraphStore::open_read_only(&db_path).expect("open store");
    let res = store
        .execute_cypher(
            "MATCH (m:Member)-[r:ACCESSED_BY]->(f:Function) RETURN r.operation AS op, r.call_count AS calls",
            &BTreeMap::new(),
        )
        .expect("execute cypher");
    assert_eq!(res.len(), 1);
    assert_eq!(res.rows[0][0], json!("GetAsync, QueryIndex, SaveAsync"));
    assert_eq!(res.rows[0][1], json!(4));

    let yaml = serialize_cypher_result_yaml(&res);
    assert!(yaml.contains("\"GetAsync, QueryIndex, SaveAsync\""), "got:\n{yaml}");
    assert!(yaml.contains("calls: 4"), "got:\n{yaml}");
}

#[test]
fn polyglot_workspace_seeded_store_has_no_synthesized_root_depends_on_to_csharp_project() {
    // Full indexing-backed polyglot scan lives in `ce-cli/tests/` (SIG-RS-B-003 forbids `ce-server`
    // from depending on concrete `ce-parser-*` crates). Verify dispatcher + Cypher query behavior
    // on an equivalent seeded GraphStore.
    let tmp = TempDbDir::new("poly_root");
    let db_path = tmp.dir.join(CE_DIR).join(GRAPH_DB_FILE);
    let nodes = vec![
        IndexedNodeRecord {
            nid: 1,
            id: "ws:p:root:",
            kind: NodeKind::Project,
            name: "@orchardcore/root",
            path: Some("package.json"),
            file_path: None,
            properties_json: r#"{"project_type":"typescript"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 2,
            id: "ws:p:abstractions:",
            kind: NodeKind::Project,
            name: "OrchardCore.ContentManagement.Abstractions",
            path: Some("src/OrchardCore.ContentManagement.Abstractions"),
            file_path: None,
            properties_json: r#"{"project_type":"csharp"}"#.to_owned(),
        },
    ];
    IndexedGraphWriter::write_atomic(&db_path, &tmp.dir, &nodes, &[], &[], &[], false)
        .expect("write graph");

    let store = GraphStore::open_read_only(&db_path).expect("open store");
    let res = store
        .execute_cypher(
            "MATCH (p:Project)-[:DEPENDS_ON]->(t:Project {name: 'OrchardCore.ContentManagement.Abstractions'}) RETURN p.name AS src",
            &BTreeMap::new(),
        )
        .expect("cypher");
    assert_eq!(res.len(), 0);
}

#[test]
fn serialize_yaml_single_column_scalar_result_produces_flat_yaml_array() {
    let result = QueryResult {
        columns: vec!["f.path".into()],
        rows: vec![
            vec![json!("apps/help-centre/project.json")],
            vec![json!("apps/landing-pages/project.json")],
            vec![json!("apps/lounge-key/project.json")],
        ],
    };

    let yaml = serialize_cypher_result_yaml(&result);
    assert_eq!(
        yaml,
        "- apps/help-centre/project.json\n- apps/landing-pages/project.json\n- apps/lounge-key/project.json"
    );
}

#[test]
fn serialize_yaml_single_column_object_result_produces_object_list_without_column_wrapper() {
    let result = QueryResult {
        columns: vec!["f".into()],
        rows: vec![
            vec![json!({"id": "file:1", "name": "project.json"})],
            vec![json!({"id": "file:2", "name": "package.json"})],
        ],
    };

    let yaml = serialize_cypher_result_yaml(&result);
    assert!(!yaml.contains("- f:"), "got:\n{yaml}");
    assert!(yaml.contains("- id: \"file:1\""), "got:\n{yaml}");
    assert!(yaml.contains("  name: project.json"), "got:\n{yaml}");
    assert!(yaml.contains("- id: \"file:2\""), "got:\n{yaml}");
    assert!(yaml.contains("  name: package.json"), "got:\n{yaml}");
}

#[test]
fn serialize_yaml_multi_row_table_with_scalar_arrays_uses_compact_tabular_format() {
    let cols = vec!["module".into(), "class_name".into(), "ops".into()];
    let rows = (1..=5)
        .map(|i| {
            let ops = if i == 5 {
                json!([])
            } else {
                json!(["AuthorizeAsync", "GetAsync, SaveAsync"])
            };
            vec![json!(format!("Mod{i}")), json!(format!("Controller{i}")), ops]
        })
        .collect();
    let result = QueryResult { columns: cols, rows };

    let yaml = serialize_cypher_result_yaml(&result);
    assert!(
        yaml.starts_with("columns: [module, class_name, ops]\nrows:\n"),
        "got:\n{yaml}"
    );
    assert!(
        yaml.contains("- [Mod1, Controller1, [AuthorizeAsync, \"GetAsync, SaveAsync\"]]"),
        "got:\n{yaml}"
    );
    assert!(yaml.contains("- [Mod5, Controller5, []]"), "got:\n{yaml}");

    let parsed = parse_yaml_or_json(&yaml);
    let parsed_rows = parsed
        .get("rows")
        .and_then(OrderedValue::as_array)
        .expect("rows array");
    assert_eq!(parsed_rows.len(), 5);
    let r0_ops = parsed_rows[0].as_array().expect("row 0")[2]
        .as_array()
        .expect("row 0 ops");
    assert_eq!(r0_ops.len(), 2);
    assert_eq!(r0_ops[1].as_str(), Some("GetAsync, SaveAsync"));
    assert_eq!(
        parsed_rows[4].as_array().expect("row 4")[2]
            .as_array()
            .expect("row 4 ops")
            .len(),
        0
    );
}
