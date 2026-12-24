use ce_ontology::{NodeKind, ScopeKind};
use ce_storage::{
    XrayCallEdge, XrayFileRow, XrayFnRow, XrayGraphSnapshot, XrayScopeRow, XraySinkRow,
    XrayTableAccess,
};

use super::{XrayOptions, analyze_xray_snapshot};

fn mk_file(nid: i64, path: &str, loc: u32) -> XrayFileRow {
    XrayFileRow {
        nid,
        path: path.to_owned(),
        project_name: "app".to_owned(),
        language: String::new(),
        loc,
        is_test: false,
        is_generated: false,
    }
}

fn mk_fn(
    nid: i64,
    name: &str,
    file_idx: u32,
    start_line: u32,
    end_line: u32,
    cognitive: u16,
    has_empty_catch: bool,
) -> XrayFnRow {
    XrayFnRow {
        nid,
        name: name.to_owned(),
        file_idx: Some(file_idx),
        start_line,
        end_line,
        loc: end_line.saturating_sub(start_line) + 1,
        param_count: 2,
        cyclomatic: 4,
        cognitive,
        max_loop_depth: 0,
        has_empty_catch,
        is_test: false,
    }
}

#[test]
fn xray_discovers_layer_breach_tangles_loop_io_hazards_and_wl_clones() {
    let mut snap = XrayGraphSnapshot {
        workspace_name: "synthetic".to_owned(),
        ..Default::default()
    };

    // Build two clear sibling strata: `app/upper` (files 0..5) and `app/lower` (files 6..11)
    for i in 0..6 {
        snap.files
            .push(mk_file(i + 1, &format!("app/upper/u{i}.rs"), 80));
    }
    for i in 0..6 {
        snap.files
            .push(mk_file(i + 10, &format!("app/lower/l{i}.rs"), 80));
    }
    // 30 downward edges `upper -> lower` + 1 upward breach `app/lower/l0.rs -> app/upper/u0.rs`
    for u in 0..6u32 {
        for l in 6..11u32 {
            snap.file_deps.push((u, l));
        }
    }
    snap.file_deps.push((6, 0));

    // Add a 4-file cyclic tangle inside `app/upper`: 0 -> 1 -> 2 -> 3 -> 0 (1 cut edge breaks all!)
    snap.file_deps.push((0, 1));
    snap.file_deps.push((1, 2));
    snap.file_deps.push((2, 3));
    snap.file_deps.push((3, 0));

    snap.file_deps.sort_unstable();
    snap.file_deps.dedup();

    // Multi-hop loop -> DB hazard: fn0 (in u0, loop call at line 15) -> fn1 (in u1) -> fn2 (in l0, writes table `orders`)
    snap.functions.push(mk_fn(100, "render_orders", 0, 10, 45, 14, false));
    snap.functions.push(mk_fn(101, "enrich_badge", 1, 10, 45, 14, false));
    snap.functions.push(mk_fn(102, "persist_order", 6, 10, 45, 14, false));

    snap.tables.push(XraySinkRow {
        nid: 500,
        name: "orders".to_owned(),
        kind: NodeKind::Table,
    });
    snap.db_query_fns.push(2);
    snap.table_accesses.push(XrayTableAccess {
        fn_idx: 2,
        table_idx: 0,
        is_write: true,
    });
    snap.fn_calls.push(XrayCallEdge {
        from_fn: 0,
        to_fn: 1,
        line: 15,
        in_loop: true,
        loop_depth: 1,
    });
    snap.fn_calls.push(XrayCallEdge {
        from_fn: 1,
        to_fn: 2,
        line: 20,
        in_loop: false,
        loop_depth: 0,
    });

    // Weisfeiler-Leman renamed structural clone across `app/upper/u0.rs` (fn0: `render_orders`)
    // and `app/lower/l0.rs` (fn2: `persist_order`): identical nested 4-scope control-flow tree!
    for &file_idx in &[0u32, 6u32] {
        for &(kind, depth, s, e) in &[
            (ScopeKind::Loop, 1, 12, 42),
            (ScopeKind::Conditional, 2, 14, 38),
            (ScopeKind::Try, 3, 16, 30),
            (ScopeKind::Catch, 3, 31, 36),
        ] {
            snap.scopes.push(XrayScopeRow {
                file_idx,
                kind,
                depth,
                start_line: s,
                end_line: e,
                is_empty: false,
            });
        }
    }

    let rep = analyze_xray_snapshot(&snap, &XrayOptions::default());

    // `{0, 1, 2, 3}` cycle + `0 <-> 6` forms a 5-file SCC `{0, 1, 2, 3, 6}`; cutting `3 -> 0`
    // reduces the largest remaining SCC to `{0, 6}` (size 2), freeing 3 files!
    assert_eq!(rep.tangles.multi_file_scc_count, 1);
    assert_eq!(rep.tangles.tangles[0].file_count, 5);
    assert_eq!(rep.tangles.tangles[0].surgical_cuts[0].files_freed, 3);

    // 2. Multi-hop loop -> SQL Table hazard found across 2 hops
    assert_eq!(rep.loop_lock_hazards.len(), 1);
    assert_eq!(rep.loop_lock_hazards[0].hop_count, 2);
    assert!(rep.loop_lock_hazards[0].sink_target.contains("orders"));

    // 3. Weisfeiler-Leman renamed clone detected across `app/upper` and `app/lower`
    assert_eq!(rep.structural_clones.len(), 1);
    assert_eq!(rep.structural_clones[0].distinct_names, 2);
    assert_eq!(rep.structural_clones[0].distinct_modules, 2);
}

#[test]
fn xray_discovers_98_percent_layer_law_and_emits_gate() {
    let mut snap = XrayGraphSnapshot::default();
    for i in 0..8 {
        snap.files
            .push(mk_file(i + 1, &format!("pkg/service/s{i}.rs"), 50));
    }
    for i in 0..8 {
        snap.files
            .push(mk_file(i + 20, &format!("pkg/core/c{i}.rs"), 50));
    }
    // 48 edges `pkg/service -> pkg/core` + 1 reverse breach `pkg/core/c0.rs -> pkg/service/s0.rs` (48/49 = 97.96%)
    for u in 0..8u32 {
        for v in 8..14u32 {
            snap.file_deps.push((u, v));
        }
    }
    snap.file_deps.push((8, 0));

    let rep = analyze_xray_snapshot(&snap, &XrayOptions::default());
    assert_eq!(rep.layer_laws.len(), 1);
    let law = &rep.layer_laws[0];
    assert_eq!(law.upper_module, "pkg/service");
    assert_eq!(law.lower_module, "pkg/core");
    assert_eq!(law.forward_edges, 48);
    assert_eq!(law.reverse_edges, 1);
    assert_eq!(
        law.violations,
        vec![("pkg/core/c0.rs".to_owned(), "pkg/service/s0.rs".to_owned())]
    );
    assert_eq!(rep.discovered_gates().len(), 1);
}
