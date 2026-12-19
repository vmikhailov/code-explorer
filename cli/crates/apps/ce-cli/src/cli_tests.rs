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
}
