//! End-to-end verification of:
//! - Nested project deepest-match ownership & Central Package Management inheritance
//! - Full Layer 5 pass DAG (route prefixes, late-binding, CQRS, tx, cache, policy, job, PII, DbSchema, runtime family isolation)
//! - Incremental `FileSnapshot` cache (`noop` fast path, file edits, decoupled L4-only re-enrichment on manifest change)
//! - Strict equivalence: `incremental_scan == clean_full_scan`

#[path = "fixtures/harness.rs"]
mod harness;

use std::collections::BTreeMap;

use ce_indexing::{IndexOptions, IndexerV2};
use ce_ontology::{NodeKind, RelationshipKind};
use ce_storage::GraphStore;

#[test]
fn full_pipeline_and_incremental_equivalence() {
    let ws = harness::TempWorkspace::new("incremental");
    harness::seed_sample_workspace(&ws);
    let (parsers, semantics) = harness::build_registries();
    let indexer = IndexerV2::new(&parsers, &semantics);
    let inc_db = ws.db_path("inc.db");

    // 1. Clean initial scan.
    let s1 = indexer
        .scan(
            &IndexOptions::new(&ws.root, &inc_db)
                .with_clear(true)
                .with_gitignore(false),
        )
        .expect("initial scan");
    assert!(!s1.was_noop_fast_path);
    assert_eq!(s1.projects_discovered, 3); // Core, Api, nested ClientApp
    assert!(s1.files_parsed >= 5);
    assert!(s1.unresolved_refs_resolved > 0);
    assert_eq!(s1.pass_telemetry.len(), 14);

    // Verify metadata, nested ownership, inheritance, and L5 semantic graph features.
    {
        let store = GraphStore::open_read_only(&inc_db).expect("open db");
        assert_eq!(
            store
                .get_metadata("indexer_engine")
                .expect("read indexer_engine")
                .as_deref(),
            Some("v2")
        );
        assert_eq!(
            store
                .get_metadata("ontology_schema")
                .expect("read ontology_schema")
                .as_deref(),
            Some("canonical-v2")
        );

        let empty = BTreeMap::new();
        // Nested project ownership: `Api/ClientApp/App.dts` belongs to `ClientApp`, NOT `Api`.
        let app_proj = store
            .execute_sql(
                "SELECT json_extract(properties, '$.project_name') FROM nodes WHERE id = 'file:Api/ClientApp/App.dts'",
                &empty,
            )
            .expect("query app_proj")
            .rows[0][0]
            .as_str()
            .expect("app_proj str")
            .to_owned();
        assert_eq!(app_proj, "ClientApp");

        // Central Package Management: `Newtonsoft.Json` version inherited from root `packages.dprops`.
        let pkg_ver = store
            .execute_sql(
                "SELECT json_extract(properties, '$.version') FROM nodes WHERE id = 'pkg:dotnet:newtonsoft.json'",
                &empty,
            )
            .expect("query pkg_ver")
            .rows[0][0]
            .as_str()
            .expect("pkg_ver str")
            .to_owned();
        assert_eq!(pkg_ver, "13.0.3");

        // Route prefix applied via O(1) NodeIdx rename: `/orders/{id}` -> `/v1/orders/{id}`.
        let ep_rows = store
            .execute_sql(
                "SELECT id FROM nodes WHERE id = 'ep:Api:GET:/v1/orders/{id}'",
                &empty,
            )
            .expect("query ep_rows")
            .rows;
        assert_eq!(ep_rows.len(), 1, "global route prefix should rename endpoint to /v1/orders/{{id}}");

        // Late-binding: `RunSync` calls `/v1/orders/42` -> bound via `CallsEndpoint` to `/v1/orders/{id}`.
        let bound_calls = store
            .execute_sql(
                &format!(
                    "SELECT COUNT(*) FROM edges e \
                     JOIN nodes nf ON nf.nid = e.from_id \
                     JOIN nodes nt ON nt.nid = e.to_id \
                     WHERE nf.name = 'RunSync' AND e.kind = {} AND nt.id = 'ep:Api:GET:/v1/orders/{{id}}'",
                    RelationshipKind::CallsEndpoint.id()
                ),
                &empty,
            )
            .expect("query bound_calls")
            .rows[0][0]
            .as_i64()
            .expect("bound_calls i64");
        assert_eq!(bound_calls, 1);

        // Runtime-family isolation: C# `GetOrder` (family 4) resolves `SaveOrder` to C# `OrderService.SaveOrder`,
        // NEVER to JS `AppComponent.SaveOrder` (family 1).
        let cross_family_calls = store
            .execute_sql(
                &format!(
                    "SELECT COUNT(*) FROM edges e \
                     JOIN nodes nf ON nf.nid = e.from_id \
                     JOIN nodes nt ON nt.nid = e.to_id \
                     WHERE nf.id LIKE '%OrdersController.dcs%' AND e.kind = {} AND nt.id LIKE '%App.dts%'",
                    RelationshipKind::Calls.id()
                ),
                &empty,
            )
            .expect("query cross_family_calls")
            .rows[0][0]
            .as_i64()
            .expect("cross_family_calls i64");
        assert_eq!(cross_family_calls, 0);

        // Domain enrichers: Message, Transaction, Cache, Policy, Job, DbSchema, Database (from JSON UAST config), PII sensitivity on Orders table.
        for (kind, label) in [
            (NodeKind::Message, "Message"),
            (NodeKind::Transaction, "Transaction"),
            (NodeKind::Cache, "Cache"),
            (NodeKind::Policy, "Policy"),
            (NodeKind::Job, "Job"),
            (NodeKind::DbSchema, "DbSchema"),
            (NodeKind::Database, "Database"),
        ] {
            let cnt = store
                .execute_sql(
                    &format!("SELECT COUNT(*) FROM nodes WHERE kind = {}", kind.id()),
                    &empty,
                )
                .expect("query kind count")
                .rows[0][0]
                .as_i64()
                .expect("kind count i64");
            assert!(cnt >= 1, "expected at least one {label} node");
        }

        let sens_row = store
            .execute_sql(
                "SELECT json_extract(properties, '$.sensitivity'), \
                        ce_enum_decode('DataSensitivity', json_extract(properties, '$.sensitivity')) \
                 FROM nodes WHERE id = 'tbl:billing.orders'",
                &empty,
            )
            .expect("query sensitivity");
        assert_eq!(
            sens_row.rows[0][0].as_i64(),
            Some(i64::from(ce_ontology::DataSensitivity::Pii.code())),
            "graph.db v8 stores sensitivity as compact u8 code"
        );
        assert_eq!(sens_row.rows[0][1].as_str(), Some("pii"));

        // Topic must NOT exist yet because `acme.messaging` is not in Api.dproj packages!
        let topic_cnt = store
            .execute_sql(
                &format!("SELECT COUNT(*) FROM nodes WHERE kind = {}", NodeKind::Topic.id()),
                &empty,
            )
            .expect("query topic count")
            .rows[0][0]
            .as_i64()
            .expect("topic count i64");
        assert_eq!(topic_cnt, 0);
    }

    // 2. Second scan with zero changes hits the instant no-op fast path.
    let s2 = indexer
        .scan(&IndexOptions::new(&ws.root, &inc_db).with_gitignore(false))
        .expect("noop scan");
    assert!(s2.was_noop_fast_path);

    // 3. Manifest change: add `acme.messaging` to `Api/Api.dproj` without editing `.dcs` files.
    ws.write(
        "Api/Api.dproj",
        "name Api\nref ../Core/Core.dproj\ndep Newtonsoft.Json\ndep acme.messaging=2.1.0\n",
    );
    let s3 = indexer
        .scan(&IndexOptions::new(&ws.root, &inc_db).with_gitignore(false))
        .expect("manifest change rescan");
    assert!(!s3.was_noop_fast_path);
    assert!(s3.files_parsed >= 1, "rescan parses workspace freshly without snapshot caching");

    // Topic `orders.fetched` MUST now be emitted!
    {
        let store = GraphStore::open_read_only(&inc_db).expect("open db");
        let topic_cnt = store
            .execute_sql(
                "SELECT COUNT(*) FROM nodes WHERE id = 'topic:orders.fetched'",
                &BTreeMap::new(),
            )
            .expect("query topic count")
            .rows[0][0]
            .as_i64()
            .expect("topic count i64");
        assert_eq!(topic_cnt, 1, "L4 re-enrichment should emit Topic once package is added");
    }

    // 4a. Modify 1 source file (upgrading `Email` -> `PasswordHash`, keeping cross-file loop caller)
    //     -> TRUE in-place incremental update (`files_parsed == 1`) MUST equal clean `--clear` full scan!
    ws.write(
        "Core/Order.dcs",
        "ns Demo.Core\n\
         type Order\n\
           member PasswordHash: string\n\
         end\n\
         type OrderService\n\
           fn async SaveOrder(order: Order)\n\
             call db.Query(\"SELECT * FROM billing.Orders\")\n\
           end\n\
         end\n",
    );

    let s4a = indexer
        .scan(&IndexOptions::new(&ws.root, &inc_db).with_gitignore(false))
        .expect("in-place incremental source edit");
    assert!(!s4a.was_noop_fast_path);
    assert!(s4a.was_incremental, "1-file source edit must take in-place incremental path");
    assert_eq!(
        s4a.files_parsed, 1,
        "in-place incremental scan must re-parse only the 1 modified source file"
    );

    let clean_inc_db = ws.db_path("clean_inc.db");
    indexer
        .scan(
            &IndexOptions::new(&ws.root, &clean_inc_db)
                .with_clear(true)
                .with_gitignore(false),
        )
        .expect("clean full scan after 4a");
    let (inc_nodes_a, inc_edges_a) = harness::dump_canonical_graph(&inc_db);
    let (clean_nodes_a, clean_edges_a) = harness::dump_canonical_graph(&clean_inc_db);
    assert_eq!(
        inc_nodes_a, clean_nodes_a,
        "in-place incremental edit nodes must equal clean full scan"
    );
    assert_eq!(
        inc_edges_a, clean_edges_a,
        "in-place incremental edit edges must equal clean full scan"
    );

    // 4b. Add 1 new source file -> TRUE in-place incremental update (`files_parsed == 1`) MUST equal
    //     clean `--clear` full scan!
    ws.write(
        "Core/Audit.dcs",
        "ns Demo.Core\n\
         type AuditLogger\n\
           fn Log()\n\
           end\n\
         end\n",
    );

    let s4b_add = indexer
        .scan(&IndexOptions::new(&ws.root, &inc_db).with_gitignore(false))
        .expect("in-place incremental source add");
    assert!(!s4b_add.was_noop_fast_path);
    assert!(s4b_add.was_incremental, "1-file source add must take in-place incremental path");
    assert_eq!(
        s4b_add.files_parsed, 1,
        "in-place incremental scan must parse only the 1 added source file"
    );

    let clean_add_db = ws.db_path("clean_add.db");
    indexer
        .scan(
            &IndexOptions::new(&ws.root, &clean_add_db)
                .with_clear(true)
                .with_gitignore(false),
        )
        .expect("clean full scan after 4b");
    let (inc_nodes_b, inc_edges_b) = harness::dump_canonical_graph(&inc_db);
    let (clean_nodes_b, clean_edges_b) = harness::dump_canonical_graph(&clean_add_db);
    assert_eq!(
        inc_nodes_b, clean_nodes_b,
        "in-place incremental add nodes must equal clean full scan"
    );
    assert_eq!(
        inc_edges_b, clean_edges_b,
        "in-place incremental add edges must equal clean full scan"
    );

    // 4c. Delete `Api/SyncJob.dcs` (removes `Api`'s only `Job`, crossing the `Worker` secondary
    //     role boundary) -> graph MUST still equal clean `--clear` full scan!
    ws.remove("Api/SyncJob.dcs");

    let s4c = indexer
        .scan(&IndexOptions::new(&ws.root, &inc_db).with_gitignore(false))
        .expect("job deletion rescan");
    assert!(!s4c.was_noop_fast_path);

    let clean_db = ws.db_path("clean.db");
    indexer
        .scan(
            &IndexOptions::new(&ws.root, &clean_db)
                .with_clear(true)
                .with_gitignore(false),
        )
        .expect("clean full scan");

    let (inc_nodes, inc_edges) = harness::dump_canonical_graph(&inc_db);
    let (clean_nodes, clean_edges) = harness::dump_canonical_graph(&clean_db);
    assert_eq!(inc_nodes, clean_nodes, "post-deletion nodes must equal clean full scan");
    assert_eq!(inc_edges, clean_edges, "post-deletion edges must equal clean full scan");

    // Confirm upgraded sensitivity from `Email` (pii) -> `PasswordHash` (secret) propagated accurately.
    let store = GraphStore::open_read_only(&inc_db).expect("open inc db");
    let sens_row = store
        .execute_sql(
            "SELECT json_extract(properties, '$.sensitivity'), \
                    ce_enum_decode('DataSensitivity', json_extract(properties, '$.sensitivity')) \
             FROM nodes WHERE id = 'tbl:billing.orders'",
            &BTreeMap::new(),
        )
        .expect("query upgraded sensitivity");
    assert_eq!(
        sens_row.rows[0][0].as_i64(),
        Some(i64::from(ce_ontology::DataSensitivity::Secret.code())),
        "graph.db v8 stores upgraded sensitivity as compact u8 code"
    );
    assert_eq!(sens_row.rows[0][1].as_str(), Some("secret"));
}

#[test]
fn config_fingerprint_change_invalidates_noop_fast_path() {
    let ws = harness::TempWorkspace::new("cfg_fp");
    harness::seed_sample_workspace(&ws);

    let (parsers, semantics) = harness::build_registries();
    let indexer = IndexerV2::new(&parsers, &semantics);
    let db = ws.db_path("cfg_fp.db");

    let s1 = indexer
        .scan(&IndexOptions::new(&ws.root, &db).with_clear(true).with_gitignore(false))
        .expect("initial scan");
    assert!(!s1.was_noop_fast_path);

    let s2 = indexer
        .scan(&IndexOptions::new(&ws.root, &db).with_gitignore(false))
        .expect("noop scan");
    assert!(s2.was_noop_fast_path, "unchanged workspace should hit no-op fast path");

    // Mutate `.ce/settings.json` without touching any source file.
    ws.write(".ce/settings.json", r#"{ "exclude": ["**/generated/**"] }"#);

    let s3 = indexer
        .scan(&IndexOptions::new(&ws.root, &db).with_gitignore(false))
        .expect("rescan after settings.json change");
    assert!(
        !s3.was_noop_fast_path,
        "editing .ce/settings.json must invalidate the no-op fast path via config_fingerprint"
    );
}
