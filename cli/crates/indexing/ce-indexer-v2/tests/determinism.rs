//! Verifies thread-count determinism: 1 Rayon thread == 4 Rayon threads byte-for-byte.

#[path = "fixtures/harness.rs"]
mod harness;

use ce_indexer_v2::{IndexOptions, IndexerV2};

#[test]
fn single_thread_and_multi_thread_scans_produce_identical_graphs() {
    let ws = harness::TempWorkspace::new("determinism");
    harness::seed_sample_workspace(&ws);
    for idx in 0..12 {
        ws.write(
            &format!("Core/Extra{idx:02}.dcs"),
            &format!(
                "ns Demo.Core\n\
                 type Worker{idx:02}\n\
                   fn async Run{idx:02}(svc: OrderService)\n\
                     call svc.SaveOrder(item)\n\
                   end\n\
                 end\n"
            ),
        );
    }

    let (parsers, semantics) = harness::build_registries();
    let db_1 = ws.db_path("t1.db");
    let db_4 = ws.db_path("t4.db");

    let pool1 = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .expect("pool 1");
    let pool4 = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .expect("pool 4");

    pool1.install(|| {
        IndexerV2::new(&parsers, &semantics)
            .scan(
                &IndexOptions::new(&ws.root, &db_1)
                    .with_clear(true)
                    .with_gitignore(false),
            )
            .expect("scan 1-thread");
    });

    pool4.install(|| {
        IndexerV2::new(&parsers, &semantics)
            .scan(
                &IndexOptions::new(&ws.root, &db_4)
                    .with_clear(true)
                    .with_gitignore(false),
            )
            .expect("scan 4-thread");
    });

    let (nodes_1, edges_1) = harness::dump_canonical_graph(&db_1);
    let (nodes_4, edges_4) = harness::dump_canonical_graph(&db_4);
    assert_eq!(nodes_1, nodes_4, "persisted nodes diverged across thread counts");
    assert_eq!(edges_1, edges_4, "persisted edges diverged across thread counts");
}
