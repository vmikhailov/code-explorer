use super::*;

#[test]
fn parses_all_required_cli_subcommands() {
    let q = Cli::try_parse_from([
        "ce",
        "query",
        "MATCH (n) RETURN count(n)",
        "--db",
        "graph.db",
        "--format",
        "json",
    ])
    .unwrap();
    assert!(matches!(
        q.command,
        Some(Command::Query(ref a)) if a.format == QueryOutputFormat::Json
    ));

    let t = Cli::try_parse_from(["ce", "taxonomy", "--db", "graph.db"]).unwrap();
    assert!(matches!(t.command, Some(Command::Taxonomy { .. })));

    let m =
        Cli::try_parse_from(["ce", "map", "--view", "overview", "--project", "Core"]).unwrap();
    assert!(matches!(m.command, Some(Command::Map(_))));

    let d =
        Cli::try_parse_from(["ce", "deps", "--project", "Core", "--limit", "25"]).unwrap();
    assert!(matches!(d.command, Some(Command::Deps(ref a)) if a.limit == 25));

    let f = Cli::try_parse_from(["ce", "find", "SqliteGraphClient"]).unwrap();
    assert!(matches!(f.command, Some(Command::Find(_))));

    let g = Cli::try_parse_from([
        "ce",
        "gate",
        "check",
        "--workspace",
        "./sample-workspace",
    ])
    .unwrap();
    assert!(matches!(
        g.command,
        Some(Command::Gate { action: Some(ref a) }) if matches!(**a, GateCommand::Check(_))
    ));

    let s = Cli::try_parse_from(["ce", "serve", "--workspace", "."]).unwrap();
    assert!(matches!(s.command, Some(Command::Serve(_))));

    let init_cmd = Cli::try_parse_from(["ce", "init", "my-ws", "-d", ".", "--force"]).unwrap();
    assert!(matches!(
        init_cmd.command,
        Some(Command::Init { force: true, .. })
    ));

    let sc = Cli::try_parse_from([
        "ce",
        "scan",
        ".",
        "--init",
        "--clear",
        "--output",
        "out.db",
        "--progress",
        "standard",
        "--diagnostics",
        "profile",
    ])
    .unwrap();
    assert!(matches!(
        sc.command,
        Some(Command::Scan(ref a))
            if a.init
                && a.clear
                && a.progress == ProgressDetailArg::Standard
                && a.diagnostics == DiagnosticsLevelArg::Profile
    ));

    let idx = Cli::try_parse_from(["ce", "index", "--auto-init", "--diagnostics", "timings"]).unwrap();
    assert!(matches!(
        idx.command,
        Some(Command::Scan(ref a))
            if a.init && a.diagnostics == DiagnosticsLevelArg::Timings
    ));

    let ctx = Cli::try_parse_from(["ce", "context", "SqliteGraphClient"]).unwrap();
    assert!(matches!(ctx.command, Some(Command::Context { .. })));

    let bp_ext = Cli::try_parse_from([
        "ce",
        "blueprint",
        "extract",
        "--target-lang",
        "rust",
        "-o",
        "bp.yaml",
    ])
    .unwrap();
    assert!(matches!(
        bp_ext.command,
        Some(Command::Blueprint { action: Some(ref a) }) if matches!(**a, BlueprintCommand::Extract { .. })
    ));

    let bp_re =
        Cli::try_parse_from(["ce", "blueprint", "rearchitect", "bp.yaml", "--spec", "re.yaml"])
            .unwrap();
    assert!(matches!(
        bp_re.command,
        Some(Command::Blueprint { action: Some(ref a) }) if matches!(**a, BlueprintCommand::Rearchitect { .. })
    ));

    let bp_dump = Cli::try_parse_from([
        "ce",
        "blueprint",
        "dump",
        "bp.yaml",
        "--target",
        "./out",
        "--overwrite",
    ])
    .unwrap();
    assert!(matches!(
        bp_dump.command,
        Some(Command::Blueprint { action: Some(ref a) }) if matches!(**a, BlueprintCommand::Dump { overwrite: true, .. })
    ));

    let bp_ver = Cli::try_parse_from([
        "ce",
        "blueprint",
        "verify",
        "./out",
        "--scan",
        "--unit",
        "unit-001",
    ])
    .unwrap();
    assert!(matches!(
        bp_ver.command,
        Some(Command::Blueprint { action: Some(ref a) }) if matches!(**a, BlueprintCommand::Verify { scan: true, .. })
    ));

    let cov = Cli::try_parse_from([
        "ce",
        "coverage",
        "--project",
        "Core",
        "--uncovered-only",
        "--threshold",
        "75.0",
    ])
    .unwrap();
    assert!(matches!(
        cov.command,
        Some(Command::Coverage(ref a))
            if a.uncovered_only && a.threshold.is_some_and(|t| (t - 75.0).abs() < 0.001)
    ));

    let dom = Cli::try_parse_from([
        "ce",
        "domain",
        "assign",
        "BillingService",
        "--domain",
        "Finance",
    ])
    .unwrap();
    assert!(matches!(dom.command, Some(Command::Domain(_))));

    let xr = Cli::try_parse_from(["ce", "xray", "--limit", "15", "--emit-gates"]).unwrap();
    assert!(matches!(
        xr.command,
        Some(Command::Xray(ref a)) if a.limit == 15 && a.emit_gates
    ));

    let aliases_domains = Cli::try_parse_from(["ce", "domains"]).unwrap();
    assert!(matches!(aliases_domains.command, Some(Command::Clusters { .. })));

    let aliases_ingest = Cli::try_parse_from(["ce", "ingest", "."]).unwrap();
    assert!(matches!(aliases_ingest.command, Some(Command::Scan(_))));
}

#[test]
fn parses_bare_commands_without_subcommand_for_stdout_help() {
    assert!(Cli::try_parse_from(["ce"]).unwrap().command.is_none());
    assert!(matches!(
        Cli::try_parse_from(["ce", "gate"]).unwrap().command,
        Some(Command::Gate { action: None })
    ));
    assert!(matches!(
        Cli::try_parse_from(["ce", "blueprint"]).unwrap().command,
        Some(Command::Blueprint { action: None })
    ));
    assert!(matches!(
        Cli::try_parse_from(["ce", "detector"]).unwrap().command,
        Some(Command::Detector { action: None, .. })
    ));
    assert!(matches!(
        Cli::try_parse_from(["ce", "model"]).unwrap().command,
        Some(Command::Model { action: None })
    ));
}

#[test]
fn parses_extended_query_test_and_gate_flags() {
    let q_flags = Cli::try_parse_from([
        "ce",
        "query",
        "-q",
        "MATCH (n) RETURN n.name",
        "-p",
        "name=Foo",
        "--limit",
        "5",
        "--format",
        "csv",
    ])
    .unwrap();
    assert!(matches!(
        q_flags.command,
        Some(Command::Query(ref a))
            if a.query_opt.is_some()
                && a.limit == Some(5)
                && a.format == QueryOutputFormat::Csv
    ));

    let t_flags = Cli::try_parse_from([
        "ce",
        "test",
        "--files",
        "src/a.rs,src/b.rs",
        "--git",
        "--max-depth",
        "8",
        "-f",
        "list",
    ])
    .unwrap();
    assert!(matches!(
        t_flags.command,
        Some(Command::Test(ref a)) if a.git && a.max_depth == Some(8)
    ));

    let g_flags = Cli::try_parse_from([
        "ce",
        "gate",
        "check",
        "--scope",
        "Method",
        "--dimension",
        "Boundaries",
        "--file",
        "parsers",
        "--symbol",
        "parse",
        "--target",
        "kind",
        "--offset",
        "2",
    ])
    .unwrap();
    assert!(matches!(
        g_flags.command,
        Some(Command::Gate { action: Some(ref act) }) if matches!(
            **act,
            GateCommand::Check(ref a)
                if a.scope.is_some()
                    && a.dimension.is_some()
                    && a.file_filter.is_some()
                    && a.offset == 2
        )
    ));
}

#[test]
fn help_groups_cover_all_visible_subcommands_and_option_headings() {
    use std::collections::HashSet;

    let mut cmd = Cli::build_command();
    let root_help = cmd.render_help().to_string();

    assert!(
        !root_help.contains("\nCommands:\n"),
        "top-level help should not duplicate the flat Commands section:\n{root_help}"
    );
    assert!(
        !root_help.contains("Other Commands:"),
        "every visible subcommand must declare an explicit HelpGroup:\n{root_help}"
    );

    let mut prev_pos = 0usize;
    for group in HelpGroup::ALL {
        let heading = format!("{}:", group.heading());
        let pos = root_help
            .find(&heading)
            .unwrap_or_else(|| panic!("top-level help missing heading `{heading}`:\n{root_help}"));
        assert!(
            pos >= prev_pos,
            "heading `{heading}` rendered out of group order:\n{root_help}"
        );
        prev_pos = pos;
    }
    assert!(
        root_help.contains("Global Options:"),
        "top-level help missing `Global Options:`:\n{root_help}"
    );

    let mut seen_orders: HashSet<usize> = HashSet::new();
    for sub in cmd.get_subcommands() {
        if sub.is_hide_set() || sub.get_name() == "help" {
            continue;
        }
        let order = sub.get_display_order();
        assert!(
            HelpGroup::from_display_order(order).is_some(),
            "visible subcommand `{}` must declare #[command(display_order = HelpGroup::...order(...))] (got {order})",
            sub.get_name()
        );
        assert!(
            seen_orders.insert(order),
            "duplicate display_order {order} on subcommand `{}`",
            sub.get_name()
        );
        let needle = format!("  {} ", sub.get_name());
        assert!(
            root_help.contains(&needle),
            "visible subcommand `{}` missing from auto-generated grouped help:\n{root_help}",
            sub.get_name()
        );
        for alias in sub.get_visible_aliases() {
            assert!(
                root_help.contains(alias),
                "visible alias `{alias}` of `{}` missing from auto-generated grouped help:\n{root_help}",
                sub.get_name()
            );
        }
    }

    let scan_help = cmd
        .find_subcommand_mut("scan")
        .unwrap()
        .render_help()
        .to_string();
    for heading in [
        "Scan Behavior:",
        "Indexing Depth:",
        "Output & Diagnostics:",
        "Workspace & Configuration:",
    ] {
        assert!(
            scan_help.contains(heading),
            "`ce scan --help` missing heading `{heading}`:\n{scan_help}"
        );
    }
    assert!(
        scan_help.contains("--diagnostics") && scan_help.contains("CE_DIAGNOSTICS"),
        "`ce scan --help` missing --diagnostics / CE_DIAGNOSTICS:\n{scan_help}"
    );
    assert!(
        scan_help.contains("--progress") && scan_help.contains("CE_PROGRESS"),
        "`ce scan --help` missing --progress / CE_PROGRESS:\n{scan_help}"
    );

    let gate_check_help = cmd
        .find_subcommand_mut("gate")
        .unwrap()
        .find_subcommand_mut("check")
        .unwrap()
        .render_help()
        .to_string();
    for heading in [
        "Gate Filters:",
        "Violation Filters:",
        "CI Enforcement:",
        "Output Options:",
        "Workspace & Configuration:",
    ] {
        assert!(
            gate_check_help.contains(heading),
            "`ce gate check --help` missing heading `{heading}`:\n{gate_check_help}"
        );
    }
    assert!(
        gate_check_help.contains("--project"),
        "`ce gate check --help` missing --project:\n{gate_check_help}"
    );
}

#[test]
fn deps_renderer_reads_project_dependency_and_type_fields() {
    let payload = serde_json::json!({
        "total_edges": 1,
        "truncated": false,
        "edges": [
            {
                "project": "plat-lui-portal",
                "dependency": "plat-lui-core",
                "dependency_type": "Project"
            }
        ]
    });
    let rendered = crate::human_fmt::render_human_for_command(&payload, Some("deps"));
    assert!(rendered.contains("plat-lui-portal"), "missing source column:\n{rendered}");
    assert!(rendered.contains("plat-lui-core"), "missing target column:\n{rendered}");
    assert!(rendered.contains("Project"), "missing kind column:\n{rendered}");
}

#[test]
fn cli_accepts_project_flag_on_gate_check_and_xray() {
    let g = Cli::try_parse_from(["ce", "gate", "check", "--project", "plat-lui-portal"])
        .expect("parse gate check --project");
    match g.command.unwrap() {
        Command::Gate { action: Some(act) } => match *act {
            GateCommand::Check(args) => {
                assert_eq!(args.project_filter.as_deref(), Some("plat-lui-portal"))
            }
            other => panic!("unexpected gate subcommand: {other:?}"),
        },
        other => panic!("unexpected command: {other:?}"),
    }

    let x = Cli::try_parse_from(["ce", "xray", "--project", "plat-lui-portal"])
        .expect("parse xray --project");
    match x.command.unwrap() {
        Command::Xray(args) => assert_eq!(args.project.as_deref(), Some("plat-lui-portal")),
        other => panic!("unexpected command: {other:?}"),
    }
}

#[test]
fn gate_violation_filter_recomputes_gate_status_and_report_counts() {
    let gate = ce_gates::SemanticGate {
        id: "SIG-TEST-001".to_owned(),
        category: ce_gates::GateCategory::Architectural,
        platform: "agnostic".to_owned(),
        scope: ce_gates::InvariantScope::Method,
        dimension: ce_gates::InvariantDimension::Rules,
        name: "Test Gate".to_owned(),
        severity: ce_gates::GateSeverity::Error,
        description: None,
        remediation: None,
        message: None,
        target: None,
        thresholds: None,
        query: "MATCH (n) RETURN n".to_owned(),
        ratchet: ce_gates::GateRatchetSettings::default(),
        parameters: std::collections::BTreeMap::new(),
        source: "Test".to_owned(),
    };
    let v_other = ce_gates::GateViolation {
        gate_id: gate.id.clone(),
        file: Some("other-proj/src/a.ts".to_owned()),
        line: 1,
        column: 1,
        symbol: Some("foo".to_owned()),
        target: None,
        message: Some("msg".to_owned()),
        node_id: None,
        target_node_id: None,
        fingerprint: "fp1".to_owned(),
    };
    let res = ce_gates::GateCheckResult {
        gate,
        status: ce_gates::GateCheckStatus::FailedNew,
        violations: vec![v_other.clone()],
        new_violations: vec![v_other],
        tolerated_violations: Vec::new(),
        baseline_count: 0,
        duration_ms: 5,
        error_message: None,
    };
    let filter = ce_gates::ViolationScopeFilter {
        file: Some("plat-lui-portal/"),
        ..Default::default()
    };
    let mut scoped = res.clone();
    ce_gates::filter_gate_result(&mut scoped, &filter);
    assert_eq!(scoped.status, ce_gates::GateCheckStatus::Passed);
    assert!(scoped.new_violations.is_empty());
    let report = ce_gates::GateCheckReport::from_results(
        vec![scoped],
        std::time::Duration::from_millis(5),
    );
    assert!(report.is_success);
    assert_eq!(report.failed_count, 0);
    assert_eq!(report.new_violations_count, 0);

    // Pagination offset beyond violation count must NOT alter gate status or violation counts.
    let paged = crate::summarize_gate_result(&res, false, 50, 10, false);
    assert_eq!(paged["status"], "FAIL");
    assert_eq!(paged["new_violations_count"], 1);
    assert_eq!(paged["new_violations"].as_array().map(Vec::len), Some(0));
}
