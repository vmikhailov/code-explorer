use super::*;

#[test]
fn node_kind_round_trip_all_ids_and_labels() {
    assert_eq!(NodeKind::ALL.len(), 61);
    assert_eq!(NodeKind::from_id(0), Some(NodeKind::Unspecified));
    assert_eq!(NodeKind::from_id(31), None);
    assert_eq!(NodeKind::from_id(61), Some(NodeKind::Cluster));
    assert_eq!(NodeKind::from_id(62), Some(NodeKind::Capability));
    assert_eq!(NodeKind::from_id(63), None);
    assert_eq!(NodeKind::from_id(-1), None);
    assert!(NodeKind::Capability.is_system_node());
    assert_eq!(NodeKind::Capability.layer(), OntologyLayer::L4);
    assert_eq!(decode_node_kind(0), None);
    assert_eq!(decode_node_kind(31), None);

    for &kind in NodeKind::ALL {
        let id = kind.id();
        assert_eq!(NodeKind::from_id(id), Some(kind), "from_id failed for {kind:?}");
        assert_eq!(encode_node_kind(kind), id);
        assert_eq!(decode_node_kind(id), Some(kind.label()));
        assert_eq!(
            NodeKind::from_label(kind.label()),
            Some(kind),
            "from_label failed for {}",
            kind.label()
        );
        assert_eq!(
            NodeKind::from_label(&kind.label().to_ascii_lowercase()),
            Some(kind),
            "lowercase from_label failed for {}",
            kind.label()
        );
        assert_eq!(
            encode_node_kind_label(kind.label()).expect("encode label"),
            id,
            "encode_node_kind_label failed for {}",
            kind.label()
        );
    }
}

#[test]
fn node_kind_spot_check_csharp_ids() {
    assert_eq!(NodeKind::Service.id(), 1);
    assert_eq!(NodeKind::Project.id(), 10);
    assert_eq!(NodeKind::Function.id(), 15);
    assert_eq!(NodeKind::Type.id(), 16);
    assert_eq!(NodeKind::File.id(), 18);
    assert_eq!(NodeKind::Ingress.id(), 30);
    assert_eq!(NodeKind::ScanIssue.id(), 32);
    assert_eq!(NodeKind::Module.id(), 48);
    assert_eq!(NodeKind::Workload.id(), 49);
    assert_eq!(NodeKind::Job.id(), 55);
}

#[test]
fn node_kind_aliases_and_case_insensitivity() {
    let cases = [
        ("frontendapp", NodeKind::App),
        ("FrontendApp", NodeKind::App),
        ("database_migration", NodeKind::Worker),
        ("DatabaseMigration", NodeKind::Worker),
        ("function_app", NodeKind::Service),
        ("cli", NodeKind::CliTool),
        ("DB", NodeKind::Database),
        ("queue", NodeKind::Topic),
        ("broker", NodeKind::Topic),
        ("external", NodeKind::ExternalService),
        ("class", NodeKind::Type),
        ("Interface", NodeKind::Type),
        ("struct", NodeKind::Type),
        ("record", NodeKind::Type),
        ("enum", NodeKind::Type),
        ("method", NodeKind::Function),
        ("field", NodeKind::Member),
        ("property", NodeKind::Member),
        ("context", NodeKind::BoundedContext),
        ("bounded_context", NodeKind::BoundedContext),
        ("scan_issue", NodeKind::ScanIssue),
        ("parse_issue", NodeKind::ScanIssue),
        ("catch_clause", NodeKind::Scope),
        ("db_schema", NodeKind::DbSchema),
        ("database_schema", NodeKind::DbSchema),
        ("cloud_resource", NodeKind::CloudResource),
        ("cqrs_message", NodeKind::Message),
        ("cache_region", NodeKind::Cache),
        ("tx", NodeKind::Transaction),
        ("guard", NodeKind::Policy),
        ("auth_policy", NodeKind::Policy),
        ("cron_job", NodeKind::Job),
        ("adr", NodeKind::Document),
        ("workflow", NodeKind::Pipeline),
        ("docker_stage", NodeKind::Container),
        ("  Function  ", NodeKind::Function),
    ];
    for (raw, expected) in cases {
        assert_eq!(NodeKind::from_label(raw), Some(expected), "alias: {raw}");
    }
    assert_eq!(NodeKind::from_label("NotARealKind"), None);
    assert!(encode_node_kind_label("NotARealKind").is_err());
}

#[test]
fn relationship_kind_round_trip_all_ids_and_labels() {
    assert_eq!(RelationshipKind::ALL.len(), 86);
    assert_eq!(RelationshipKind::from_id(0), Some(RelationshipKind::Unspecified));
    assert_eq!(RelationshipKind::from_id(15), None);
    assert_eq!(RelationshipKind::from_id(88), None);
    assert_eq!(RelationshipKind::from_id(-1), None);
    assert_eq!(decode_rel_kind(0), None);
    assert_eq!(decode_rel_kind(15), None);

    for &kind in RelationshipKind::ALL {
        let id = kind.id();
        assert_eq!(
            RelationshipKind::from_id(id),
            Some(kind),
            "from_id failed for {kind:?}"
        );
        assert_eq!(encode_rel_kind(kind), id);
        assert_eq!(decode_rel_kind(id), Some(kind.label()));

        // C# OntologyEnumMaps maps "INHERITS" -> InheritsFrom (55)
        let expected_parsed = if kind == RelationshipKind::Inherits {
            RelationshipKind::InheritsFrom
        } else {
            kind
        };
        assert_eq!(
            RelationshipKind::from_label(kind.label()),
            Some(expected_parsed),
            "from_label failed for {}",
            kind.label()
        );
        assert_eq!(
            RelationshipKind::from_label(&kind.label().to_ascii_lowercase()),
            Some(expected_parsed),
            "lowercase from_label failed for {}",
            kind.label()
        );
    }
}

#[test]
fn relationship_kind_spot_check_csharp_ids_and_aliases() {
    assert_eq!(RelationshipKind::Calls.id(), 1);
    assert_eq!(RelationshipKind::Configures.id(), 14);
    assert_eq!(RelationshipKind::PublishesTo.id(), 16);
    assert_eq!(RelationshipKind::InheritsFrom.id(), 55);
    assert_eq!(RelationshipKind::Inherits.id(), 58);
    assert_eq!(RelationshipKind::Owns.id(), 82);

    let cases = [
        ("ASYNC_CALL", RelationshipKind::Calls),
        ("asynccall", RelationshipKind::Calls),
        ("USES_DATABASE", RelationshipKind::UsesDb),
        ("UsesDb", RelationshipKind::UsesDb),
        ("CALLS_SERVICE", RelationshipKind::ServiceCall),
        ("HAS_PROPERTY", RelationshipKind::HasMember),
        ("HAS_FIELD", RelationshipKind::HasMember),
        ("EXTENDS", RelationshipKind::InheritsFrom),
        ("INHERITS", RelationshipKind::InheritsFrom),
        ("TransitivelyCalls", RelationshipKind::TransitivelyCalls),
        ("TRANSITIVELY_CALLS", RelationshipKind::TransitivelyCalls),
        ("executes_in_tx", RelationshipKind::ExecutesInTx),
    ];
    for (raw, expected) in cases {
        assert_eq!(RelationshipKind::from_label(raw), Some(expected), "alias: {raw}");
    }
    assert_eq!(RelationshipKind::from_label("UNKNOWN_REL"), None);
    assert!(encode_rel_kind_label("UNKNOWN_REL").is_err());
}

#[test]
fn abstract_label_expansion_matches_csharp_codec() {
    assert!(is_abstract_node_kind(NodeKind::Workload));
    assert!(is_abstract_node_kind(NodeKind::Module));
    assert!(!is_abstract_node_kind(NodeKind::Project));
    assert!(!is_abstract_node_kind(NodeKind::Function));

    assert_eq!(
        expand_concrete_node_kinds(NodeKind::Workload),
        &[
            NodeKind::Service,
            NodeKind::App,
            NodeKind::Worker,
            NodeKind::CliTool
        ]
    );
    assert_eq!(
        expand_concrete_node_kinds(NodeKind::Module),
        &[
            NodeKind::Service,
            NodeKind::App,
            NodeKind::Worker,
            NodeKind::CliTool,
            NodeKind::Library,
            NodeKind::SharedLibrary,
            NodeKind::TestSuite,
            NodeKind::Test
        ]
    );
    assert_eq!(
        expand_concrete_node_kinds(NodeKind::Project),
        &[NodeKind::Project]
    );

    assert_eq!(
        build_single_label_filter_sql("n.kind", "Function").expect("Function filter"),
        "n.kind = 15"
    );
    assert_eq!(
        build_single_label_filter_sql("n.kind", "Workload").expect("Workload filter"),
        "n.kind IN (1, 2, 3, 4)"
    );
    assert_eq!(
        build_single_label_filter_sql("n.kind", "Module").expect("Module filter"),
        "n.kind IN (1, 2, 3, 4, 5, 6, 24, 25)"
    );
    assert_eq!(
        build_labels_filter_sql("n.kind", &["Workload", "Service", "Project"])
            .expect("multi-label filter"),
        "n.kind IN (1, 2, 3, 4, 10)"
    );
}

#[test]
fn compile_with_graph_db_schema_config_resolves_kinds_and_promoted_cols() {
    let compiled = cypher_sql::compile_with_schema(
        "MATCH (f:Function) WHERE f.name = 'main' RETURN f.name, f.file_path, f.path",
        graph_db_schema_config(),
    )
    .expect("compile Function query");

    assert!(
        compiled.sql.contains("f.kind = 15"),
        "expected integer kind predicate, got: {}",
        compiled.sql
    );
    assert!(
        compiled.sql.contains("f.name"),
        "expected promoted column f.name, got: {}",
        compiled.sql
    );
    assert!(
        compiled.sql.contains("f.file_path"),
        "expected promoted column f.file_path, got: {}",
        compiled.sql
    );
    assert!(
        compiled.sql.contains("f.path"),
        "expected promoted column f.path, got: {}",
        compiled.sql
    );
    assert!(
        !compiled.sql.contains("json_extract(f.properties, '$.name')"),
        "promoted column name should not use json_extract: {}",
        compiled.sql
    );

    let abstract_compiled = cypher_sql::compile_with_schema(
        "MATCH (m:Module)-[:DEPENDS_ON]->(w:Workload) RETURN m.name, w.name",
        graph_db_schema_config(),
    )
    .expect("compile abstract Module/Workload query");

    assert!(
        abstract_compiled
            .sql
            .contains("m.kind IN (1, 2, 3, 4, 5, 6, 24, 25)"),
        "expected expanded Module kinds, got: {}",
        abstract_compiled.sql
    );
    assert!(
        abstract_compiled.sql.contains("w.kind IN (1, 2, 3, 4)"),
        "expected expanded Workload kinds, got: {}",
        abstract_compiled.sql
    );
    assert!(
        abstract_compiled.sql.contains("m.nid") && abstract_compiled.sql.contains("w.nid"),
        "expected v7 nid join column, got: {}",
        abstract_compiled.sql
    );
    assert!(
        abstract_compiled.sql.contains(".kind = 2"),
        "expected integer DEPENDS_ON edge kind = 2, got: {}",
        abstract_compiled.sql
    );
    assert!(
        !abstract_compiled.sql.contains("'DEPENDS_ON'"),
        "edge kind should not be string literal: {}",
        abstract_compiled.sql
    );

    let multi_rel_compiled = cypher_sql::compile_with_schema(
        "MATCH (a:Function)-[r:CALLS|USES_DB]->(b) RETURN a.name, b.name",
        graph_db_schema_config(),
    )
    .expect("compile multi-rel query");

    assert!(
        multi_rel_compiled.sql.contains("r.kind IN (1, 4)"),
        "expected integer multi-rel predicate r.kind IN (1, 4), got: {}",
        multi_rel_compiled.sql
    );
}

#[test]
fn evidence_kind_and_rolled_up_provenance_roundtrip_and_cap() {
    let mut rolled = RolledUpEvidenceProps::default();
    let id1 = RolledUpEvidenceProps::format_edge_identity(
        "fn:src/pay.rs:pay",
        RelationshipKind::ServiceCall,
        "ext:stripe",
    );
    assert_eq!(id1, "fn:src/pay.rs:pay|SERVICE_CALL|ext:stripe");
    assert_eq!(
        RolledUpEvidenceProps::parse_edge_identity(&id1),
        Some(("fn:src/pay.rs:pay", RelationshipKind::ServiceCall, "ext:stripe"))
    );

    rolled.record(id1.clone(), 2);
    // Duplicate is ignored.
    rolled.record(id1, 2);
    assert_eq!(rolled.evidence_count, 1);
    assert_eq!(rolled.evidence_ids.len(), 1);
    assert!(!rolled.evidence_truncated);

    rolled.record("fn:src/refund.rs:refund|SERVICE_CALL|ext:stripe".to_owned(), 2);
    rolled.record("fn:src/void.rs:void|SERVICE_CALL|ext:stripe".to_owned(), 2);
    assert_eq!(rolled.evidence_count, 3);
    assert_eq!(rolled.evidence_ids.len(), 2);
    assert!(rolled.evidence_truncated);

    let mut other = RolledUpEvidenceProps::default();
    other.record("fn:src/refund.rs:refund|SERVICE_CALL|ext:stripe".to_owned(), 2);
    other.record("fn:src/charge.rs:charge|SERVICE_CALL|ext:stripe".to_owned(), 2);
    rolled.merge_from(&other, 2);
    assert_eq!(rolled.evidence_count, 4);
    assert_eq!(rolled.evidence_ids.len(), 2);
    assert!(rolled.evidence_truncated);

    let flat_json = serde_json::to_value(EdgeData::RolledUp(rolled).as_flat_properties())
        .expect("serialize flat rolled-up props");
    assert_eq!(flat_json["evidence_count"], 4);
    assert_eq!(flat_json["evidence_truncated"], true);
    assert_eq!(flat_json["evidence_ids"].as_array().map(Vec::len), Some(2));

    let sym = SymbolEvidenceProps::new(EvidenceKind::HttpCall)
        .with_file("src/pay.rs")
        .with_line(42)
        .with_operation("POST");
    let sym_json = serde_json::to_value(EdgeData::Semantic(sym).as_flat_properties())
        .expect("serialize flat symbol evidence props");
    assert_eq!(sym_json["file_path"], "src/pay.rs");
    assert_eq!(sym_json["line"], 42);
    assert_eq!(sym_json["operation"], "POST");
    assert_eq!(sym_json["evidence_kind"], "http_call");
    assert_eq!("http_call".parse::<EvidenceKind>(), Ok(EvidenceKind::HttpCall));
}

#[test]
fn project_role_and_new_database_engines_round_trip() {
    use crate::domain_enums::ProjectRole;

    assert_eq!(ProjectRole::from_label("Docs"), Some(ProjectRole::Docs));
    assert_eq!(ProjectRole::from_label("infra"), Some(ProjectRole::Infra));
    assert_eq!(ProjectRole::from_label("Script"), Some(ProjectRole::Script));
    assert!(ProjectRole::Service.is_runtime_workload());
    assert!(!ProjectRole::Docs.is_runtime_workload());
    assert!(!ProjectRole::Infra.is_runtime_workload());
    assert!(!ProjectRole::Script.is_runtime_workload());
    assert_eq!(ProjectRole::Docs.to_child_node_kind(), None);
    assert_eq!(ProjectRole::Infra.to_child_node_kind(), None);
    assert_eq!(ProjectRole::Script.to_child_node_kind(), None);
    assert_eq!(ProjectRole::Service.to_child_node_kind(), Some(NodeKind::Service));

    for eng in [
        DatabaseEngineKind::H2,
        DatabaseEngineKind::HsqlDb,
        DatabaseEngineKind::Lmdb,
        DatabaseEngineKind::Oracle,
        DatabaseEngineKind::Db2,
        DatabaseEngineKind::CockroachDb,
        DatabaseEngineKind::Neo4j,
        DatabaseEngineKind::Cassandra,
        DatabaseEngineKind::YugabyteDb,
        DatabaseEngineKind::ChromaDb,
        DatabaseEngineKind::Qdrant,
        DatabaseEngineKind::Milvus,
        DatabaseEngineKind::Weaviate,
        DatabaseEngineKind::Pinecone,
        DatabaseEngineKind::Vespa,
        DatabaseEngineKind::MapDb,
    ] {
        assert_eq!(DatabaseEngineKind::from_label(eng.as_str()), Some(eng));
        assert!(!schema::default_schema_for_engine(eng).is_empty());
    }
}
