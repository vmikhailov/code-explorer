//! End-to-end tests for `graph.db` v8 compact numeric ontology enum properties,
//! typed Cypher enum constants (`LiteralRole.Business`, `ScopeKind.Catch`, ...),
//! automatic human-readable decoding on `RETURN` projections and full entity JSON,
//! compile-time diagnostics on typos / enum mismatches, and backwards compatibility
//! with legacy string predicates and string-encoded properties.

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_ontology::{
    ArtifactRole, CallLiteralProps, CallLiteralRole, DataSensitivity, EdgeData, EndpointProps,
    EndpointProtocol, FileProps, FunctionKind, FunctionProps, IssueSeverity, LiteralArgEdgeProps,
    LiteralKind, MemberKind, MemberProps, NodeData, NodeKind, ParameterNature, ParameterProps,
    RelationshipKind, ScanIssueProps, ScopeKind, ScopeProps, TableProps, TypeKind, TypeProps,
    Visibility, GRAPH_DB_SCHEMA_VERSION,
};
use ce_storage::{
    GraphStore, IndexedEdgeRecord, IndexedGraphWriter, IndexedNodeRecord, CURRENT_SCHEMA_VERSION,
};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempDb {
    dir: PathBuf,
    path: PathBuf,
}

impl TempDb {
    fn new(tag: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ce_storage_v8_enums_{tag}_{}_{}",
            std::process::id(),
            id
        ));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("graph.db");
        Self { dir, path }
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn node_rec<'a>(nid: i64, id: &'a str, name: &'a str, data: &NodeData) -> IndexedNodeRecord<'a> {
    IndexedNodeRecord {
        nid,
        id,
        kind: data.kind(),
        name,
        path: None,
        file_path: None,
        properties_json: serde_json::to_string(&data.as_flat_properties()).expect("serialize node"),
    }
}

fn edge_rec(from_nid: i64, to_nid: i64, kind: RelationshipKind, data: &EdgeData) -> IndexedEdgeRecord {
    IndexedEdgeRecord {
        from_nid,
        to_nid,
        kind,
        properties_json: if data.is_none() {
            None
        } else {
            Some(serde_json::to_string(&data.as_flat_properties()).expect("serialize edge"))
        },
    }
}

fn seed_v8_store(tag: &str) -> (TempDb, GraphStore) {
    let tmp = TempDb::new(tag);

    let file_data = NodeData::File(FileProps {
        full_path: "src/Orders.cs".to_owned(),
        language: Some("csharp".to_owned()),
        artifact_role: ArtifactRole::Source,
        size_bytes: 1200,
        loc: 42,
        ..Default::default()
    });
    let type_data = NodeData::Type(TypeProps {
        kind: TypeKind::Class,
        symbol: "Orders.OrderService".to_owned(),
        visibility: Visibility::Public,
        ..Default::default()
    });
    let fn_data = NodeData::Function(FunctionProps {
        kind: FunctionKind::Method,
        symbol: "Orders.OrderService.SaveOrder".to_owned(),
        visibility: Visibility::Public,
        ..Default::default()
    });
    let member_data = NodeData::Member(MemberProps {
        kind: MemberKind::Property,
        symbol: "Orders.OrderService.Connection".to_owned(),
        visibility: Visibility::Private,
        ..Default::default()
    });
    let param_data = NodeData::Parameter(ParameterProps {
        position: 0,
        nature: Some(ParameterNature::SqlQuery),
        ..Default::default()
    });
    let scope_catch = NodeData::Scope(ScopeProps {
        kind: ScopeKind::Catch,
        depth: 1,
        is_empty: true,
        ..Default::default()
    });
    let scope_using = NodeData::Scope(ScopeProps {
        kind: ScopeKind::Using,
        depth: 2,
        loop_depth: Some(1),
        ..Default::default()
    });
    let lit_biz = NodeData::CallLiteral(CallLiteralProps {
        kind: LiteralKind::String,
        role: CallLiteralRole::Business,
        value: "PREMIUM_TIER".to_owned(),
        ..Default::default()
    });
    let lit_log = NodeData::CallLiteral(CallLiteralProps {
        kind: LiteralKind::String,
        role: CallLiteralRole::Logging,
        value: "saving order".to_owned(),
        ..Default::default()
    });
    let ep_data = NodeData::Endpoint(EndpointProps {
        protocol: EndpointProtocol::Rest,
        route: "/api/orders".to_owned(),
        ..Default::default()
    });
    let tbl_data = NodeData::Table(TableProps {
        sensitivity: DataSensitivity::Pii,
        ..Default::default()
    });
    let issue_data = NodeData::ScanIssue(ScanIssueProps {
        severity: IssueSeverity::Warning,
        code: "PARSE_WARN".to_owned(),
        message: "partial syntax".to_owned(),
        line: Some(12),
    });

    // Include one legacy string-encoded CallLiteral row to prove mixed v7/v8 interoperability.
    let legacy_lit_rec = IndexedNodeRecord {
        nid: 13,
        id: "lit:legacy",
        kind: NodeKind::CallLiteral,
        name: "LEGACY_STATUS",
        path: None,
        file_path: None,
        properties_json: r#"{"kind":"string","role":"Business","value":"LEGACY_STATUS","line":9,"col":1,"arg_index":0}"#.to_owned(),
    };

    let nodes = vec![
        node_rec(1, "file:src/Orders.cs", "Orders.cs", &file_data),
        node_rec(2, "type:OrderService", "OrderService", &type_data),
        node_rec(3, "fn:SaveOrder", "SaveOrder", &fn_data),
        node_rec(4, "mem:Connection", "Connection", &member_data),
        node_rec(5, "param:sql", "sql", &param_data),
        node_rec(6, "scope:catch", "catch", &scope_catch),
        node_rec(7, "scope:using", "using", &scope_using),
        node_rec(8, "lit:biz", "PREMIUM_TIER", &lit_biz),
        node_rec(9, "lit:log", "saving order", &lit_log),
        node_rec(10, "ep:orders", "/api/orders", &ep_data),
        node_rec(11, "tbl:orders", "orders", &tbl_data),
        node_rec(12, "issue:1", "PARSE_WARN", &issue_data),
        legacy_lit_rec,
    ];

    let edges = vec![
        edge_rec(3, 6, RelationshipKind::Contains, &EdgeData::None),
        edge_rec(6, 7, RelationshipKind::Contains, &EdgeData::None),
        edge_rec(
            3,
            8,
            RelationshipKind::PassesLiteral,
            &EdgeData::LiteralArg(LiteralArgEdgeProps {
                arg_index: 0,
                role: CallLiteralRole::Business,
            }),
        ),
        edge_rec(
            3,
            9,
            RelationshipKind::PassesLiteral,
            &EdgeData::LiteralArg(LiteralArgEdgeProps {
                arg_index: 1,
                role: CallLiteralRole::Logging,
            }),
        ),
    ];

    IndexedGraphWriter::write_atomic(&tmp.path, &tmp.dir, &nodes, &edges, &[], &[], false)
        .expect("write_atomic v8");
    let store = GraphStore::open_read_only(&tmp.path).expect("open_read_only v8");
    (tmp, store)
}

#[test]
fn graph_db_v8_persists_all_12_closed_enums_as_compact_integers() {
    assert_eq!(CURRENT_SCHEMA_VERSION, 9);
    assert_eq!(GRAPH_DB_SCHEMA_VERSION, 9);

    let (tmp, store) = seed_v8_store("compact_ints");
    let empty = BTreeMap::new();

    // Verify PRAGMA user_version = 9 via direct read-only rusqlite handle
    let raw_conn = Connection::open_with_flags(
        &tmp.path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .expect("open readonly rusqlite");
    let user_version: i32 = raw_conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .expect("pragma user_version");
    assert_eq!(user_version, 9);
    drop(raw_conn);

    // Verify every closed enum property is persisted on disk as an SQLite integer (`typeof = 'integer'`)
    let checks: &[(&str, &str, u8)] = &[
        ("file:src/Orders.cs", "$.artifact_role", ArtifactRole::Source.code()),
        ("type:OrderService", "$.kind", TypeKind::Class.code()),
        ("type:OrderService", "$.visibility", Visibility::Public.code()),
        ("fn:SaveOrder", "$.kind", FunctionKind::Method.code()),
        ("fn:SaveOrder", "$.visibility", Visibility::Public.code()),
        ("mem:Connection", "$.kind", MemberKind::Property.code()),
        ("mem:Connection", "$.visibility", Visibility::Private.code()),
        ("param:sql", "$.nature", ParameterNature::SqlQuery.code()),
        ("scope:catch", "$.kind", ScopeKind::Catch.code()),
        ("scope:using", "$.kind", ScopeKind::Using.code()),
        ("lit:biz", "$.kind", LiteralKind::String.code()),
        ("lit:biz", "$.role", CallLiteralRole::Business.code()),
        ("ep:orders", "$.protocol", EndpointProtocol::Rest.code()),
        ("tbl:orders", "$.sensitivity", DataSensitivity::Pii.code()),
        ("issue:1", "$.severity", IssueSeverity::Warning.code()),
    ];

    for &(node_id, json_path, expected_code) in checks {
        let sql = format!(
            "SELECT typeof(json_extract(properties, '{json_path}')), \
                    json_extract(properties, '{json_path}') \
             FROM nodes WHERE id = '{node_id}'"
        );
        let res = store.execute_sql(&sql, &empty).expect("inspect node enum");
        assert_eq!(
            res.rows[0][0].as_str(),
            Some("integer"),
            "expected integer storage for {node_id} {json_path}, got {:?}",
            res.rows[0]
        );
        assert_eq!(
            res.rows[0][1].as_i64(),
            Some(i64::from(expected_code)),
            "unexpected integer code for {node_id} {json_path}"
        );
    }

    // Verify PASSES_LITERAL edge `role` is also stored as an integer
    let edge_res = store
        .execute_sql(
            &format!(
                "SELECT typeof(json_extract(properties, '$.role')), \
                        json_extract(properties, '$.role') \
                 FROM edges WHERE kind = {} AND to_id = (SELECT nid FROM nodes WHERE id = 'lit:biz')",
                RelationshipKind::PassesLiteral.id()
            ),
            &empty,
        )
        .expect("inspect edge enum");
    assert_eq!(edge_res.rows[0][0].as_str(), Some("integer"));
    assert_eq!(
        edge_res.rows[0][1].as_i64(),
        Some(i64::from(CallLiteralRole::Business.code()))
    );
}

#[test]
fn typed_cypher_enum_constants_legacy_strings_and_auto_decoding_work_end_to_end() {
    let (_tmp, store) = seed_v8_store("cypher_e2e");
    let empty = BTreeMap::new();

    // 1. Typed constant matches BOTH v8 integer rows and legacy string rows, and decodes on RETURN
    let biz = store
        .execute_cypher(
            "MATCH (l:CallLiteral) WHERE l.role = LiteralRole.Business RETURN l.id, l.role, l.kind ORDER BY l.id",
            &empty,
        )
        .expect("LiteralRole.Business");
    assert_eq!(biz.rows.len(), 2, "expected v8 + legacy rows: {:?}", biz.rows);
    assert_eq!(biz.rows[0][0].as_str(), Some("lit:biz"));
    assert_eq!(biz.rows[0][1].as_str(), Some("Business"));
    assert_eq!(biz.rows[0][2].as_str(), Some("string"));
    assert_eq!(biz.rows[1][0].as_str(), Some("lit:legacy"));
    assert_eq!(biz.rows[1][1].as_str(), Some("Business"));

    // 2. Alias `CallLiteralRole` + `!=` + inline `{role: LiteralRole.Logging}`
    let log = store
        .execute_cypher(
            "MATCH (l:CallLiteral {role: CallLiteralRole.Logging}) WHERE l.role <> LiteralRole.Business RETURN l.id, l.role",
            &empty,
        )
        .expect("inline CallLiteralRole.Logging");
    assert_eq!(log.rows.len(), 1);
    assert_eq!(log.rows[0][0].as_str(), Some("lit:log"));
    assert_eq!(log.rows[0][1].as_str(), Some("Logging"));

    // 3. Varlen path target with BOTH typed constant and legacy string / toLower(coalesce(...)) / mixed IN
    let varlen_typed = store
        .execute_cypher(
            "MATCH (f:Function)-[:CONTAINS*1..4]->(s:Scope) WHERE s.kind = ScopeKind.Catch RETURN s.id, s.kind",
            &empty,
        )
        .expect("varlen ScopeKind.Catch");
    assert_eq!(varlen_typed.rows.len(), 1);
    assert_eq!(varlen_typed.rows[0][0].as_str(), Some("scope:catch"));
    assert_eq!(varlen_typed.rows[0][1].as_str(), Some("catch"));

    let varlen_legacy_in = store
        .execute_cypher(
            "MATCH (f:Function)-[:CONTAINS*1..4]->(s:Scope) WHERE s.kind IN ['resource', 'nonexistent_legacy'] RETURN s.id, s.kind",
            &empty,
        )
        .expect("varlen legacy mixed IN");
    assert_eq!(varlen_legacy_in.rows.len(), 1);
    assert_eq!(varlen_legacy_in.rows[0][0].as_str(), Some("scope:using"));
    assert_eq!(varlen_legacy_in.rows[0][1].as_str(), Some("using"));

    // 4. All other ontology enums via typed constants and automatic RETURN string decoding
    let vis = store
        .execute_cypher(
            "MATCH (m:Member) WHERE m.visibility = Visibility.Private AND m.kind = MemberKind.Property RETURN m.visibility, m.kind",
            &empty,
        )
        .expect("Visibility + MemberKind");
    assert_eq!(vis.rows, vec![vec![Value::from("private"), Value::from("property")]]);

    let pnat = store
        .execute_cypher(
            "MATCH (p:Parameter) WHERE p.nature = ParameterNature.SqlQuery RETURN p.nature",
            &empty,
        )
        .expect("ParameterNature.SqlQuery");
    assert_eq!(pnat.rows, vec![vec![Value::from("SqlQuery")]]);

    let sens = store
        .execute_cypher(
            "MATCH (t:Table) WHERE t.sensitivity = DataSensitivity.Pii RETURN t.sensitivity",
            &empty,
        )
        .expect("DataSensitivity.Pii");
    assert_eq!(sens.rows, vec![vec![Value::from("pii")]]);

    let proto = store
        .execute_cypher(
            "MATCH (ep:Endpoint) WHERE ep.protocol = EndpointProtocol.Rest RETURN ep.protocol",
            &empty,
        )
        .expect("EndpointProtocol.Rest");
    assert_eq!(proto.rows, vec![vec![Value::from("REST")]]);

    let role = store
        .execute_cypher(
            "MATCH (f:File) WHERE f.artifact_role = ArtifactRole.Source RETURN f.artifact_role",
            &empty,
        )
        .expect("ArtifactRole.Source");
    assert_eq!(role.rows, vec![vec![Value::from("source")]]);

    let sev = store
        .execute_cypher(
            "MATCH (i:ScanIssue) WHERE i.severity = IssueSeverity.Warning RETURN i.severity",
            &empty,
        )
        .expect("IssueSeverity.Warning");
    assert_eq!(sev.rows, vec![vec![Value::from("warning")]]);

    // 5. Full node & edge JSON projections (`RETURN l, r`) embed nested JSON objects with decoded enum strings
    let full = store
        .execute_cypher(
            "MATCH (f:Function)-[r:PASSES_LITERAL]->(l:CallLiteral) WHERE r.role = LiteralRole.Business RETURN l, r",
            &empty,
        )
        .expect("RETURN full node and edge");
    assert_eq!(full.rows.len(), 1);
    let node_obj = full.rows[0][0].as_object().expect("node returned as JSON object");
    let node_props = node_obj["properties"]
        .as_object()
        .expect("node.properties must be a nested JSON object, not an escaped string");
    assert_eq!(node_props.get("role").and_then(Value::as_str), Some("Business"));
    assert_eq!(node_props.get("kind").and_then(Value::as_str), Some("string"));

    let edge_obj = full.rows[0][1].as_object().expect("edge returned as JSON object");
    let edge_props = edge_obj["properties"]
        .as_object()
        .expect("edge.properties must be a nested JSON object, not an escaped string");
    assert_eq!(edge_props.get("role").and_then(Value::as_str), Some("Business"));
    assert_eq!(edge_props.get("arg_index").and_then(Value::as_i64), Some(0));

    // 6. Compile-time typo & enum mismatch diagnostics
    let typo_err = store
        .execute_cypher(
            "MATCH (l:CallLiteral) WHERE l.role = LiteralRole.Buisness RETURN l.id",
            &empty,
        )
        .expect_err("typo must fail at compile time");
    let typo_msg = typo_err.to_string();
    assert!(
        typo_msg.contains("Unknown variant 'Buisness' for enum 'LiteralRole'"),
        "unexpected typo error: {typo_msg}"
    );

    let mismatch_err = store
        .execute_cypher(
            "MATCH (s:Scope) WHERE s.kind = Visibility.Public RETURN s.id",
            &empty,
        )
        .expect_err("enum mismatch must fail at compile time");
    assert!(
        mismatch_err.to_string().contains("Enum mismatch"),
        "unexpected mismatch error: {mismatch_err}"
    );
}
