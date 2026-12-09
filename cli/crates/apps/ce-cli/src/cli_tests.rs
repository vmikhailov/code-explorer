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
        Command::Query {
            format: OutputFormat::Json,
            ..
        }
    ));

    let t = Cli::try_parse_from(["ce", "taxonomy", "--db", "graph.db"]).unwrap();
    assert!(matches!(t.command, Command::Taxonomy { .. }));

    let m =
        Cli::try_parse_from(["ce", "map", "--view", "overview", "--project", "Core"]).unwrap();
    assert!(matches!(m.command, Command::Map { .. }));

    let d =
        Cli::try_parse_from(["ce", "deps", "--project", "Core", "--limit", "25"]).unwrap();
    assert!(matches!(d.command, Command::Deps { limit: 25, .. }));

    let f = Cli::try_parse_from(["ce", "find", "SqliteGraphClient"]).unwrap();
    assert!(matches!(f.command, Command::Find { .. }));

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
        Command::Gate {
            action: GateCommand::Check { .. }
        }
    ));

    let s = Cli::try_parse_from(["ce", "serve", "--workspace", "."]).unwrap();
    assert!(matches!(s.command, Command::Serve { .. }));

    let init_cmd = Cli::try_parse_from(["ce", "init", "my-ws", "-d", ".", "--force"]).unwrap();
    assert!(matches!(
        init_cmd.command,
        Command::Init { force: true, .. }
    ));

    let sc = Cli::try_parse_from([
        "ce",
        "scan",
        ".",
        "--init",
        "--clear",
        "--output",
        "out.db",
    ])
    .unwrap();
    assert!(matches!(
        sc.command,
        Command::Scan {
            init: true,
            clear: true,
            ..
        }
    ));

    let idx = Cli::try_parse_from(["ce", "index", "--auto-init"]).unwrap();
    assert!(matches!(idx.command, Command::Scan { init: true, .. }));

    let ctx = Cli::try_parse_from(["ce", "context", "SqliteGraphClient"]).unwrap();
    assert!(matches!(ctx.command, Command::Context { .. }));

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
        Command::Blueprint {
            action: BlueprintCommand::Extract { .. }
        }
    ));

    let bp_re =
        Cli::try_parse_from(["ce", "blueprint", "rearchitect", "bp.yaml", "--spec", "re.yaml"])
            .unwrap();
    assert!(matches!(
        bp_re.command,
        Command::Blueprint {
            action: BlueprintCommand::Rearchitect { .. }
        }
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
        Command::Blueprint {
            action: BlueprintCommand::Dump { overwrite: true, .. }
        }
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
        Command::Blueprint {
            action: BlueprintCommand::Verify { scan: true, .. }
        }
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
        Command::Coverage {
            uncovered_only: true,
            threshold: Some(t),
            ..
        } if (t - 75.0).abs() < 0.001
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
    assert!(matches!(dom.command, Command::Domain { .. }));

    let aliases_domains = Cli::try_parse_from(["ce", "domains"]).unwrap();
    assert!(matches!(aliases_domains.command, Command::Clusters { .. }));

    let aliases_ingest = Cli::try_parse_from(["ce", "ingest", "."]).unwrap();
    assert!(matches!(aliases_ingest.command, Command::Scan { .. }));
}
