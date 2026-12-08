use super::*;
use serde_json::json;

#[test]
fn post_index_emits_db_schema_tx_cache_job_and_policy() {
    let mut nodes = vec![
        ExtractedNode::new("ws:db:postgresql:orders", NodeKind::Database, "PostgreSQL.orders")
            .with_prop("engine", json!("PostgreSQL")),
        ExtractedNode::new("ws:sym:src/orders.ts:Type:OrderService", NodeKind::Type, "OrderService")
            .with_file_path("src/orders.ts")
            .with_prop("decorators", json!(["@Roles('admin')"])),
        ExtractedNode::new("ws:sym:src/orders.ts:Function:OrderService.save", NodeKind::Function, "save")
            .with_file_path("src/orders.ts")
            .with_prop("decorators", json!(["@Cron('0 * * * *')"])),
        ExtractedNode::new("ws:ep:api:POST:/orders", NodeKind::Endpoint, "POST:/orders")
            .with_file_path("src/orders.ts"),
    ];
    let mut edges = vec![
        ExtractedEdge::new(
            "ws:sym:src/orders.ts:Type:OrderService",
            "ws:sym:src/orders.ts:Function:OrderService.save",
            RelationshipKind::HasMethod,
        ),
        ExtractedEdge::new(
            "ws:sym:src/orders.ts:Function:OrderService.save",
            "ws:ep:api:POST:/orders",
            RelationshipKind::Exposes,
        ),
    ];
    let unresolved = vec![
        UnresolvedRef::new(
            "ws:sym:src/orders.ts:Function:OrderService.save",
            "queryRunner.startTransaction",
            RelationshipKind::Calls,
        ),
        UnresolvedRef::new(
            "ws:sym:src/orders.ts:Function:OrderService.save",
            "redisClient.set",
            RelationshipKind::Calls,
        ),
    ];

    struct MockTsParser;
    impl ce_parsers_shared::LanguageParser for MockTsParser {
        fn name(&self) -> &'static str {
            "typescript"
        }
        fn extensions(&self) -> &'static [&'static str] {
            &["ts"]
        }
        fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
            static P: ce_parsers_shared::LanguageSemanticProfile =
                ce_parsers_shared::LanguageSemanticProfile {
                    is_code_language: true,
                    cache_write_methods: &["set"],
                    cache_receiver_engines: &[("redisclient", ce_ontology::CacheEngineKind::Redis)],
                    explicit_tx_methods: &["startTransaction"],
                    auth_annotations: &["Roles"],
                    job_attr_rules: &[("Cron", "cron")],
                    ..ce_parsers_shared::LanguageSemanticProfile::EMPTY
                };
            &P
        }
        fn parse(
            &self,
            ctx: &ce_parsers_shared::ParseContext<'_>,
        ) -> ce_parsers_shared::ParseResult<ce_parsers_shared::ParsedFile> {
            Ok(ce_parsers_shared::ParsedFile::new(ctx.file_path, "typescript"))
        }
    }

    let mut reg = ce_parsers_shared::ParserRegistry::new();
    reg.register(MockTsParser);
    run_post_index_enrichers(&mut nodes, &mut edges, &unresolved, &reg);

    assert!(nodes.iter().any(|n| n.kind == NodeKind::DbSchema && n.name == "orders"));
    assert!(nodes.iter().any(|n| n.kind == NodeKind::Transaction));
    assert!(nodes.iter().any(|n| n.kind == NodeKind::Cache));
    assert!(nodes.iter().any(|n| n.kind == NodeKind::Job));
    assert!(nodes.iter().any(|n| n.kind == NodeKind::Policy));
}
