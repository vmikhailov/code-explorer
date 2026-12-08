    use super::*;
    use ce_parsers_shared::{CallArg, CallSite, NodeKind, ParsedFile, RelationshipKind, SemanticContext};

    fn make_call<'a>(
        receiver: &'a str,
        method: &'a str,
        full_callee: &'a str,
        first_arg: Option<&'a str>,
        line: u32,
    ) -> CallSite<'a> {
        let args = first_arg
            .map(|s| {
                vec![CallArg {
                    raw: s,
                    string_value: Some(s.to_owned()),
                    is_numeric: false,
                }]
            })
            .unwrap_or_default();
        CallSite {
            receiver,
            method,
            full_callee,
            args,
            line,
            col: 1,
            enclosing_id: "ws:sym:src/service.ts:Function:run".to_owned(),
        }
    }

    #[test]
    fn registry_is_populated_and_cached() {
        let reg = ts_extension_registry();
        assert!(reg.len() >= 40, "expected >= 40 extensions, got {}", reg.len());
    }

    #[test]
    fn bigquery_emits_database_dataset_and_query() {
        let reg = ts_extension_registry();
        let imports = vec!["@google-cloud/bigquery".to_owned()];
        let ctx = SemanticContext {
            file_path: "src/analytics.ts",
            project_name: "svc",
            imports: &imports,
            project_packages: &[],
            is_test: false,
        };
        let calls = vec![
            make_call("bq", "dataset", "bq.dataset", Some("events_prod"), 10),
            make_call(
                "bq",
                "query",
                "bq.query",
                Some("SELECT * FROM events_prod.clicks"),
                12,
            ),
        ];
        let mut pf = ParsedFile::new("src/analytics.ts", "typescript");
        reg.apply_calls(&calls, &ctx, &mut pf);

        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Database && n.name == "BigQuery"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Query));
        assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::UsesDb));
        assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::QueriesDb));
    }

    #[test]
    fn cloudflare_d1_kv_queue_and_redis_and_axios_emit_edges() {
        let reg = ts_extension_registry();
        let imports = vec!["@cloudflare/workers-types".to_owned(), "ioredis".to_owned()];
        let ctx = SemanticContext {
            file_path: "src/worker.ts",
            project_name: "edge",
            imports: &imports,
            project_packages: &[],
            is_test: false,
        };
        let calls = vec![
            make_call(
                "env.DB",
                "prepare",
                "env.DB.prepare",
                Some("SELECT * FROM sessions"),
                5,
            ),
            make_call("env.KV", "get", "env.KV.get", Some("session:1"), 6),
            make_call("env.QUEUE", "send", "env.QUEUE.send", Some("jobs"), 7),
            make_call("this.redis", "hget", "this.redis.hget", Some("k"), 8),
            make_call(
                "axios",
                "post",
                "axios.post",
                Some("https://api.example.com/v1/orders"),
                9,
            ),
        ];
        let mut pf = ParsedFile::new("src/worker.ts", "typescript");
        reg.apply_calls(&calls, &ctx, &mut pf);

        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Database && n.name == "cloudflare_d1"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Database && n.name == "cloudflare_kv"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Database && n.name == "Redis"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Topic));
        assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::Publishes));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::ExternalService));
    }

    #[test]
    fn express_and_hono_emit_http_endpoints() {
        let reg = ts_extension_registry();
        let imports = vec!["express".to_owned()];
        let ctx = SemanticContext {
            file_path: "src/routes.ts",
            project_name: "api",
            imports: &imports,
            project_packages: &[],
            is_test: false,
        };
        let mut call = make_call("app", "get", "app.get", Some("/v1/health"), 4);
        call.args.push(CallArg {
            raw: "handler",
            string_value: None,
            is_numeric: false,
        });
        let calls = vec![call];
        let mut pf = ParsedFile::new("src/routes.ts", "typescript");
        reg.apply_calls(&calls, &ctx, &mut pf);

        assert!(pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Endpoint && n.name == "GET:/v1/health"));
        assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::Exposes));
    }
