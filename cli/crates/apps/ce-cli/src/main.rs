#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

mod blueprint_cmd;
mod cli;
mod commands_extended;
mod detectors;
mod dx_commands;
mod human_fmt;
mod platform_wiring;
mod workspace_init;
mod xray_cmd;

use ce_analysis::{
    AnalysisService, ContextPackRequest, DependencyScope, OutputFormat as AnalysisFormat,
    format_report,
};
use ce_gates::{
    GateCategory, GateExecutionEngine, GateFilter, InvariantDimension, InvariantScope,
};
use ce_parser_sdk::ParserRegistry;
use ce_server::{
    CodeExplorerDispatcher, McpServer, McpToolProfile, load_context_gate_rules, resolve_workspace,
};
use ce_storage::GraphStore;
use cli::{
    Cli, Command, GateCommand, GateOutputFormat, MapOutputFormat, OutputFormat, QueryOutputFormat,
    ScanOutputFormat,
};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;
use workspace_init::{
    clean_abs_path, cmd_init, find_nearest_workspace, format_local_hms, initialize_workspace,
};

fn main() -> ExitCode {
    // Windows defaults the main PE stack to 1 MB and worker thread stacks to 1 MB,
    // which overflows in unoptimized debug clap parsing or during deep recursive AST
    // lowering on large C++/template codebases (e.g., LLVM). Virtual stack reservation
    // costs no physical RAM until pages are touched.
    const DEFAULT_WORKER_STACK_BYTES: usize = 32 * 1024 * 1024;
    let worker_stack = std::env::var("RUST_MIN_STACK")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(DEFAULT_WORKER_STACK_BYTES)
        .max(DEFAULT_WORKER_STACK_BYTES);

    let result = std::thread::Builder::new()
        .name("ce-main".to_owned())
        .stack_size(worker_stack)
        .spawn(move || {
            let args = Cli::parse_args();
            if let Some(ref dd) = args.data_dir {
                // SAFETY: main thread is parked in `.join()` and no Rayon/worker threads exist yet.
                unsafe {
                    std::env::set_var(ce_storage::CE_DATA_DIR_ENV, dd);
                }
            }
            let _ = rayon::ThreadPoolBuilder::new()
                .stack_size(worker_stack)
                .build_global();
            run(args)
        })
        .expect("spawn ce-main thread")
        .join()
        .unwrap_or_else(|_| Err("ce-main thread panicked".to_owned()));
    match result {
        Ok(code) => code,
        Err(msg) => {
            let _ = writeln!(io::stderr(), "error: {msg}");
            ExitCode::FAILURE
        }
    }
}

fn print_subcommand_help(name: Option<&str>) -> Result<ExitCode, String> {
    let mut cmd = Cli::build_command();
    let rendered = if let Some(sub_name) = name
        && let Some(sub) = cmd.find_subcommand_mut(sub_name)
    {
        sub.render_help().to_string()
    } else {
        cmd.render_help().to_string()
    };
    human_fmt::write_stdout_safe(&rendered)?;
    Ok(ExitCode::SUCCESS)
}

fn run(args: Cli) -> Result<ExitCode, String> {
    let Some(command) = args.command else {
        return print_subcommand_help(None);
    };
    match command {
        Command::Init { name, dir, force } => cmd_init(name.as_deref(), dir.as_deref(), force),
        Command::Query(q_args) => {
            let cli::QueryArgs {
                cypher,
                query_opt,
                file,
                db,
                dir,
                list,
                name,
                show,
                params,
                limit,
                format,
            } = *q_args;
            if list {
                let paths = resolve_workspace(db.as_deref(), dir.as_deref())?;
                let res = ce_server::handlers_extended::list_saved_queries(&paths);
                for ce_server::ContentBlock::Text { text } in res.content {
                    human_fmt::write_stdout_safe(&text)?;
                }
                return Ok(ExitCode::SUCCESS);
            }
            if let Some(show_name) = show.as_deref() {
                let paths = resolve_workspace(db.as_deref(), dir.as_deref())?;
                let src = ce_server::handlers_extended::load_saved_query(&paths, show_name)?;
                human_fmt::write_stdout_safe(&src)?;
                return Ok(ExitCode::SUCCESS);
            }
            let q = if let Some(saved) = name.as_deref() {
                let paths = resolve_workspace(db.as_deref(), dir.as_deref())?;
                ce_server::handlers_extended::load_saved_query(&paths, saved)?
            } else if let Some(path) = file.as_deref() {
                std::fs::read_to_string(path)
                    .map_err(|e| format!("Failed to read query file {}: {e}", path.display()))?
            } else {
                query_opt
                    .or(cypher)
                    .ok_or_else(|| "Provide a Cypher query, -q/--query, -f/--file, --name <saved>, --show <saved>, or --list.".to_owned())?
            };
            cmd_query(&q, db.as_deref(), dir.as_deref(), &params, limit, format)
        }
        Command::Taxonomy {
            db,
            dir,
            kind,
            status,
            format,
        } => {
            if status {
                commands_extended::cmd_status(format, dir.as_deref(), db.as_deref())
            } else if let Some(k) = kind.as_deref() {
                let mut args = Map::new();
                args.insert("kind".into(), json!(k));
                let disp = CodeExplorerDispatcher::new(
                    dir,
                    db,
                    std::sync::Arc::new(ParserRegistry::new()),
                );
                let res = ce_server::ToolDispatcher::call_tool(&disp, "get_taxonomy", &Value::Object(args));
                for ce_server::ContentBlock::Text { text } in res.content {
                    let rendered = human_fmt::format_mcp_payload(&text, "taxonomy", format);
                    human_fmt::write_stdout_safe(&rendered)?;
                }
                Ok(if res.is_error { ExitCode::FAILURE } else { ExitCode::SUCCESS })
            } else {
                cmd_taxonomy(db.as_deref(), dir.as_deref(), format)
            }
        }
        Command::Map(m_args) => {
            let cli::MapArgs {
                project_pos,
                db,
                dir,
                view,
                project,
                include_libs,
                format,
            } = *m_args;
            cmd_map(
                db.as_deref(),
                dir.as_deref(),
                Some(view.as_str()),
                project.as_deref().or(project_pos.as_deref()),
                include_libs,
                format,
            )
        }
        Command::Deps(d_args) => {
            let cli::DepsArgs {
                project_pos,
                db,
                dir,
                project,
                dep_type,
                limit,
                format,
            } = *d_args;
            cmd_deps(
                db.as_deref(),
                dir.as_deref(),
                project.as_deref().or(project_pos.as_deref()),
                &dep_type,
                limit,
                format,
            )
        }
        Command::Find(f_args) => {
            let cli::FindArgs {
                symbol,
                db,
                dir,
                kind,
                project,
                mode,
                limit,
                format,
            } = *f_args;
            cmd_find(
                &symbol,
                db.as_deref(),
                dir.as_deref(),
                kind.as_deref(),
                project.as_deref(),
                Some(mode.as_str()),
                limit,
                format,
            )
        }
        Command::Search {
            query,
            db,
            dir,
            kind,
            limit,
            format,
        } => cmd_find(
            &query,
            db.as_deref(),
            dir.as_deref(),
            kind.as_deref(),
            None,
            Some("hybrid"),
            limit,
            format,
        ),
        Command::Clusters {
            cluster,
            hub_threshold,
            format,
            dir,
            db,
        } => commands_extended::cmd_clusters(
            cluster.as_deref(),
            hub_threshold,
            format,
            dir.as_deref(),
            db.as_deref(),
        ),
        Command::Slice {
            seeds,
            max_units,
            format,
            dir,
            db,
        } => cmd_slice(&seeds, max_units, format, dir.as_deref(), db.as_deref()),
        Command::Export(e_args) => {
            let cli::ExportArgs {
                diagram_type,
                format,
                project,
                include_libs,
                out,
                dir,
                db,
            } = *e_args;
            dx_commands::cmd_export(
                &diagram_type,
                &format,
                project.as_deref(),
                include_libs,
                out.as_deref(),
                dir.as_deref(),
                db.as_deref(),
            )
        }
        Command::Contracts {
            service,
            direction,
            entry_point,
            max_depth,
            format,
            dir,
            db,
        } => commands_extended::cmd_contracts(
            &service,
            &direction,
            entry_point.as_deref(),
            max_depth,
            format,
            dir.as_deref(),
            db.as_deref(),
        ),
        Command::Outline {
            path,
            format,
            dir,
            db,
        } => commands_extended::cmd_outline(&path, format, dir.as_deref(), db.as_deref()),
        Command::Snippets { ranges, nodes, dir } => {
            commands_extended::cmd_snippets(&ranges, nodes.as_deref(), dir.as_deref())
        }
        Command::Callers(c_args) => {
            let cli::CallersArgs {
                target,
                method,
                file,
                project,
                all,
                include_tests,
                format,
                dir,
                db,
            } = *c_args;
            commands_extended::cmd_callers(
                &target,
                method.as_deref(),
                file.as_deref(),
                project.as_deref(),
                all,
                include_tests,
                format,
                dir.as_deref(),
                db.as_deref(),
            )
        }
        Command::Trace {
            start,
            end,
            max_depth,
            format,
            dir,
            db,
        } => commands_extended::cmd_trace(
            &start,
            &end,
            max_depth,
            format,
            dir.as_deref(),
            db.as_deref(),
        ),
        Command::Impact {
            symbol,
            file,
            project,
            all,
            format,
            dir,
            db,
        } => commands_extended::cmd_impact(
            &symbol,
            file.as_deref(),
            project.as_deref(),
            all,
            format,
            dir.as_deref(),
            db.as_deref(),
        ),
        Command::Lineage {
            table,
            format,
            dir,
            db,
        } => commands_extended::cmd_lineage(&table, format, dir.as_deref(), db.as_deref()),
        Command::Test(t_args) => {
            let cli::TestArgs {
                subcommand,
                files,
                git,
                git_base,
                symbol,
                max_depth,
                project,
                path_prefix,
                coverage_status,
                uncovered_only,
                covered_only,
                threshold,
                limit,
                format,
                dir,
                db,
            } = *t_args;
            commands_extended::cmd_test(
                subcommand.as_deref(),
                &files,
                git,
                git_base.as_deref(),
                symbol.as_deref(),
                max_depth,
                project.as_deref(),
                path_prefix.as_deref(),
                coverage_status.as_deref(),
                uncovered_only,
                covered_only,
                threshold,
                limit,
                &format,
                dir.as_deref(),
                db.as_deref(),
            )
        }
        Command::Coverage(cov_args) => {
            let cli::CoverageArgs {
                project,
                path_prefix,
                status,
                limit,
                uncovered_only,
                covered_only,
                threshold,
                format,
                dir,
                db,
            } = *cov_args;
            commands_extended::cmd_coverage(
                project.as_deref(),
                path_prefix.as_deref(),
                status.as_deref(),
                limit,
                uncovered_only,
                covered_only,
                threshold,
                format,
                dir.as_deref(),
                db.as_deref(),
            )
        }
        Command::Domain(dom_args) => {
            let cli::DomainArgs {
                action,
                target,
                domain,
                context,
                display_name,
                description,
                icon,
                color,
                reassign_to,
                format,
                root,
                db,
            } = *dom_args;
            commands_extended::cmd_domain(
                &action,
                target.as_deref(),
                domain.as_deref(),
                context.as_deref(),
                display_name.as_deref(),
                description.as_deref(),
                icon.as_deref(),
                color.as_deref(),
                reassign_to.as_deref(),
                format,
                root.as_deref(),
                db.as_deref(),
            )
        }
        Command::Status { format, dir, db } => {
            commands_extended::cmd_status(format, dir.as_deref(), db.as_deref())
        }
        Command::Clear { dir, db } => commands_extended::cmd_clear(dir.as_deref(), db.as_deref()),
        Command::Gate { action } => match action.map(|a| *a) {
            None => print_subcommand_help(Some("gate")),
            Some(GateCommand::Check(g_args)) => {
                run_gate_check_args(*g_args, false)
            }
            Some(GateCommand::Details(g_args)) => {
                run_gate_check_args(*g_args, true)
            }
            Some(GateCommand::Init {
                workspace,
                platform,
                force,
            }) => dx_commands::cmd_gate_init(workspace.as_deref(), platform.as_deref(), force),
            Some(GateCommand::Ratchet {
                update,
                gate,
                workspace,
                db,
            }) => commands_extended::cmd_gate_ratchet(
                update,
                gate.as_deref(),
                workspace.as_deref(),
                db.as_deref(),
            ),
            Some(GateCommand::List {
                workspace,
                category,
                platform,
                format,
            }) => commands_extended::cmd_gate_list(
                workspace.as_deref(),
                category.as_deref(),
                platform.as_deref(),
                format,
            ),
            Some(GateCommand::Anomalies {
                mode,
                project,
                limit,
                format,
                workspace,
                db,
            }) => commands_extended::cmd_gate_anomalies(
                &mode,
                &project,
                limit,
                format,
                workspace.as_deref(),
                db.as_deref(),
            ),
        },
        Command::Scan(s_args) => {
            let cli::ScanArgs {
                path,
                workspace,
                output,
                init,
                clear,
                profile,
                max_layer,
                key_index,
                watch,
                format,
                progress,
                diagnostics,
            } = *s_args;
            cmd_scan(
                path.as_deref().or(workspace.as_deref()),
                output.as_deref(),
                init,
                clear,
                profile,
                max_layer,
                key_index,
                watch,
                format,
                progress,
                diagnostics,
            )
        }
        Command::Doctor {
            issues,
            gaps,
            format,
            dir,
            db,
        } => dx_commands::cmd_doctor(issues, gaps, format, dir.as_deref(), db.as_deref()),
        Command::Detector { action, dir } => match action {
            None => print_subcommand_help(Some("detector")),
            Some(act) => dx_commands::cmd_detector(act, dir.as_deref()),
        },
        Command::Configure {
            target,
            scope,
            remove,
            dry_run,
            dir,
        } => dx_commands::cmd_configure(
            target.as_deref(),
            &scope,
            remove,
            dry_run,
            dir.as_deref(),
        ),
        Command::Context {
            query,
            dir,
            db,
            project,
            format,
        } => cmd_context(&query, dir.as_deref(), db.as_deref(), project.as_deref(), format),
        Command::Mcp {
            workspace,
            db,
            quiet: _,
            profile,
            no_watch,
        } => {
            let mcp_profile = McpToolProfile::parse(&profile)?;
            let clean_ws = workspace.filter(|p| {
                let s = p.to_string_lossy();
                let t = s.trim();
                !t.is_empty() && !t.contains("${")
            });
            let eff_ws = clean_ws.or_else(|| {
                std::env::var("WORKSPACE_ROOT")
                    .or_else(|_| std::env::var("CE_WORKSPACE"))
                    .ok()
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty() && !s.contains("${"))
                    .map(std::path::PathBuf::from)
            });
            cmd_serve(eff_ws, db, mcp_profile, !no_watch)
        }
        Command::Intent(i_args) => {
            let cli::IntentArgs {
                domains_only,
                stop,
                clear,
                reset_errors,
                endpoint: _,
                model: _,
                api_key: _,
                dir,
                db,
            } = *i_args;
            dx_commands::cmd_intent(
                domains_only,
                stop,
                clear,
                reset_errors,
                dir.as_deref(),
                db.as_deref(),
            )
        }
        Command::Model { action } => match action {
            None => print_subcommand_help(Some("model")),
            Some(act) => dx_commands::cmd_model(act),
        },
        Command::Serve(srv_args) => {
            let cli::ServeArgs {
                root,
                port,
                idle_timeout,
                host,
                quiet,
                db,
            } = *srv_args;
            let ws_root = match root {
                Some(p) => p,
                None => std::env::current_dir()
                    .map_err(|e| format!("Failed to resolve current directory: {e}"))?,
            };
            let cfg = ce_http_server::HttpServerConfig {
                host,
                port,
                workspace_root: ws_root,
                db_path: db,
                idle_timeout_secs: idle_timeout,
                quiet,
                version: env!("CARGO_PKG_VERSION").to_owned(),
                parsers: platform_wiring::build_sdk_registry(),
            };
            ce_http_server::run_http_server(cfg)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::DumpUast {
            root,
            manifest,
            out,
        } => dx_commands::cmd_dump_uast(&root, &manifest, &out),
        Command::Blueprint { action } => match action {
            None => print_subcommand_help(Some("blueprint")),
            Some(act) => blueprint_cmd::cmd_blueprint(*act),
        },
        Command::Xray(x_args) => {
            let cli::XrayArgs {
                path,
                project,
                limit,
                format,
                emit_gates,
                dir,
                db,
            } = *x_args;
            xray_cmd::cmd_xray(
                path.as_deref(),
                dir.as_deref(),
                db.as_deref(),
                project.as_deref(),
                limit,
                format,
                emit_gates,
            )
        }
        Command::Evidence { action } => match action {
            None => print_subcommand_help(Some("evidence")),
            Some(act) => cmd_evidence(*act),
        },
    }
}

fn cmd_evidence(action: cli::EvidenceCommand) -> Result<ExitCode, String> {
    match action {
        cli::EvidenceCommand::Edge {
            source,
            target,
            kind,
            limit,
            format,
            dir,
            db,
        } => {
            let (_, store) = open_store(db.as_deref(), dir.as_deref())?;
            let report = ce_analysis::get_edge_evidence(
                &store,
                &[source],
                &[target],
                kind.as_deref(),
                limit,
            )
            .map_err(|e| e.to_string())?;
            print_evidence_output(&report, &format, || {
                ce_analysis::format_edge_evidence_text(&report)
            })
        }
        cli::EvidenceCommand::Node {
            id,
            kind,
            limit,
            format,
            dir,
            db,
        } => {
            let (_, store) = open_store(db.as_deref(), dir.as_deref())?;
            let report = ce_analysis::get_node_evidence(&store, &[id], kind.as_deref(), limit)
                .map_err(|e| e.to_string())?;
            print_evidence_output(&report, &format, || {
                ce_analysis::format_node_evidence_text(&report)
            })
        }
        cli::EvidenceCommand::Db {
            database,
            service,
            limit,
            format,
            dir,
            db,
        } => {
            let (_, store) = open_store(db.as_deref(), dir.as_deref())?;
            let report =
                ce_analysis::get_database_evidence(&store, &database, service.as_deref(), limit)
                    .map_err(|e| e.to_string())?;
            print_evidence_output(&report, &format, || {
                ce_analysis::format_database_evidence_text(&report)
            })
        }
    }
}

fn print_evidence_output<T: Serialize>(
    value: &T,
    format: &str,
    text_fn: impl FnOnce() -> String,
) -> Result<ExitCode, String> {
    match format.trim().to_ascii_lowercase().as_str() {
        "json" => {
            print_formatted(value, OutputFormat::Json)?;
        }
        "yaml" => {
            print_formatted(value, OutputFormat::Yaml)?;
        }
        _ => {
            human_fmt::write_stdout_raw(&text_fn())?;
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn open_store(db: Option<&Path>, workspace: Option<&Path>) -> Result<(ce_server::WorkspacePaths, GraphStore), String> {
    let paths = resolve_workspace(db, workspace)?;
    let store = GraphStore::open_read_only(&paths.db_path)
        .map_err(|e| format!("Failed to open {}: {e}", paths.db_path.display()))?;
    Ok((paths, store))
}

fn print_formatted<T: Serialize>(value: &T, format: OutputFormat) -> Result<(), String> {
    human_fmt::print_output(value, format, None)
}

fn to_analysis_format(format: OutputFormat) -> AnalysisFormat {
    match format {
        OutputFormat::Json => AnalysisFormat::Json,
        OutputFormat::Yaml | OutputFormat::Text => AnalysisFormat::Yaml,
    }
}

fn cmd_query(
    cypher: &str,
    db: Option<&Path>,
    dir: Option<&Path>,
    raw_params: &[String],
    limit: Option<usize>,
    format: QueryOutputFormat,
) -> Result<ExitCode, String> {
    let (_, store) = open_store(db, dir)?;
    let mut params = BTreeMap::new();
    for kv in raw_params {
        if let Some((k, v)) = kv.split_once('=') {
            params.insert(k.trim().to_owned(), Value::String(v.trim().to_owned()));
        } else {
            return Err(format!("Invalid --param '{kv}': expected key=value"));
        }
    }
    let res = store
        .execute_cypher(cypher, &params)
        .map_err(|e| e.to_string())?;
    let row_slice = match limit {
        Some(n) if n < res.rows.len() => &res.rows[..n],
        _ => &res.rows[..],
    };
    match format {
        QueryOutputFormat::Text => {
            human_fmt::write_stdout_raw(&human_fmt::render_query_table(&res.columns, row_slice))?;
        }
        QueryOutputFormat::Csv | QueryOutputFormat::Tsv => {
            let sep = if format == QueryOutputFormat::Csv { ',' } else { '\t' };
            let sep_str = sep.to_string();
            let mut buf = String::new();
            buf.push_str(&res.columns.join(&sep_str));
            buf.push('\n');
            for row in row_slice {
                let cells: Vec<String> = row
                    .iter()
                    .map(|v| match v {
                        Value::Null => String::new(),
                        Value::String(s) => {
                            if format == QueryOutputFormat::Csv
                                && (s.contains(',') || s.contains('"') || s.contains('\n'))
                            {
                                format!("\"{}\"", s.replace('"', "\"\""))
                            } else {
                                s.clone()
                            }
                        }
                        other => other.to_string(),
                    })
                    .collect();
                buf.push_str(&cells.join(&sep_str));
                buf.push('\n');
            }
            human_fmt::write_stdout_raw(&buf)?;
        }
        QueryOutputFormat::Yaml | QueryOutputFormat::Json => {
            let rows: Vec<Map<String, Value>> = row_slice
                .iter()
                .map(|row| {
                    let mut m = Map::with_capacity(res.columns.len());
                    for (col, val) in res.columns.iter().zip(row.iter()) {
                        m.insert(col.clone(), val.clone());
                    }
                    m
                })
                .collect();
            let out_fmt = if format == QueryOutputFormat::Json {
                OutputFormat::Json
            } else {
                OutputFormat::Yaml
            };
            print_formatted(&rows, out_fmt)?;
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_taxonomy(
    db: Option<&Path>,
    dir: Option<&Path>,
    format: OutputFormat,
) -> Result<ExitCode, String> {
    let (_, store) = open_store(db, dir)?;
    let tax = store.get_taxonomy().map_err(|e| e.to_string())?;
    let payload = ce_server::taxonomy_meta::build_taxonomy_payload(&tax);
    human_fmt::print_output(&payload, format, Some("taxonomy"))?;
    Ok(ExitCode::SUCCESS)
}

fn cmd_map(
    db: Option<&Path>,
    dir: Option<&Path>,
    view: Option<&str>,
    project: Option<&str>,
    include_libs: bool,
    format: MapOutputFormat,
) -> Result<ExitCode, String> {
    let (resolved_paths, store) = open_store(db, dir)?;
    let resolved_dir = Some(resolved_paths.root.clone());
    let resolved_db_path = Some(resolved_paths.db_path.clone());
    let svc = AnalysisService::new(&store);
    match format {
        MapOutputFormat::Mermaid | MapOutputFormat::C4 => {
            let mut args = Map::new();
            if let Some(v) = view {
                args.insert("view".into(), json!(v));
            }
            if let Some(p) = project {
                args.insert("projectName".into(), json!(p));
            }
            args.insert("includeLibraries".into(), json!(include_libs));
            args.insert(
                "format".into(),
                json!(if format == MapOutputFormat::C4 { "c4" } else { "mermaid" }),
            );
            let disp = CodeExplorerDispatcher::new(
                resolved_dir,
                resolved_db_path,
                std::sync::Arc::new(ParserRegistry::new()),
            );
            let res = ce_server::ToolDispatcher::call_tool(&disp, "get_architecture_map", &Value::Object(args));
            for ce_server::ContentBlock::Text { text } in res.content {
                human_fmt::write_stdout_safe(&text)?;
            }
            Ok(if res.is_error { ExitCode::FAILURE } else { ExitCode::SUCCESS })
        }
        MapOutputFormat::Text | MapOutputFormat::Yaml | MapOutputFormat::Json => {
            let out_fmt = match format {
                MapOutputFormat::Json => OutputFormat::Json,
                MapOutputFormat::Yaml => OutputFormat::Yaml,
                _ => OutputFormat::Text,
            };
            let view_str = view.unwrap_or("overview");
            if view_str.eq_ignore_ascii_case("overview") && !include_libs {
                let report = svc.architecture_map(project).map_err(|e| e.to_string())?;
                if out_fmt == OutputFormat::Text {
                    human_fmt::print_output(&report, OutputFormat::Text, Some("map"))?;
                } else {
                    let out = format_report(&report, to_analysis_format(out_fmt))
                        .map_err(|e| e.to_string())?;
                    human_fmt::write_stdout_safe(&out)?;
                }
                return Ok(ExitCode::SUCCESS);
            }
            let mut args = Map::new();
            args.insert("view".into(), json!(view_str));
            if let Some(p) = project {
                args.insert("projectName".into(), json!(p));
            }
            args.insert("includeLibraries".into(), json!(include_libs));
            args.insert("format".into(), json!("yaml"));
            let disp = CodeExplorerDispatcher::new(
                resolved_dir,
                resolved_db_path,
                std::sync::Arc::new(ParserRegistry::new()),
            );
            let res = ce_server::ToolDispatcher::call_tool(&disp, "get_architecture_map", &Value::Object(args));
            for ce_server::ContentBlock::Text { text } in res.content {
                let rendered = human_fmt::format_mcp_payload(&text, "map", out_fmt);
                human_fmt::write_stdout_safe(&rendered)?;
            }
            Ok(if res.is_error { ExitCode::FAILURE } else { ExitCode::SUCCESS })
        }
    }
}

fn cmd_slice(
    seeds: &[String],
    max_units: usize,
    format: OutputFormat,
    dir: Option<&Path>,
    db: Option<&Path>,
) -> Result<ExitCode, String> {
    let (_, store) = open_store(db, dir)?;
    let svc = AnalysisService::new(&store);
    let report = svc
        .slice_workspace_subgraph(seeds, max_units, 0.85)
        .map_err(|e| e.to_string())?;
    human_fmt::print_output(&report, format, Some("slice"))?;
    Ok(ExitCode::SUCCESS)
}

fn cmd_deps(
    db: Option<&Path>,
    dir: Option<&Path>,
    project: Option<&str>,
    dep_type: &str,
    limit: usize,
    format: OutputFormat,
) -> Result<ExitCode, String> {
    let (_, store) = open_store(db, dir)?;
    let svc = AnalysisService::new(&store);
    let scope = DependencyScope::parse(dep_type);
    let report = svc
        .project_dependencies(project, scope, limit)
        .map_err(|e| e.to_string())?;
    if format == OutputFormat::Text {
        human_fmt::print_output(&report, OutputFormat::Text, Some("deps"))?;
    } else {
        let out = format_report(&report, to_analysis_format(format)).map_err(|e| e.to_string())?;
        human_fmt::write_stdout_safe(&out)?;
    }
    Ok(ExitCode::SUCCESS)
}

#[allow(clippy::too_many_arguments)]
fn cmd_find(
    symbol: &str,
    db: Option<&Path>,
    dir: Option<&Path>,
    kind: Option<&str>,
    project: Option<&str>,
    mode: Option<&str>,
    limit: usize,
    format: OutputFormat,
) -> Result<ExitCode, String> {
    let (_, store) = open_store(db, dir)?;
    let svc = AnalysisService::new(&store);
    let report = svc
        .find_symbol_with_mode(symbol, kind, project, mode, limit)
        .map_err(|e| e.to_string())?;
    if format == OutputFormat::Text {
        human_fmt::print_output(&report, OutputFormat::Text, Some("find"))?;
    } else {
        let out = format_report(&report, to_analysis_format(format)).map_err(|e| e.to_string())?;
        human_fmt::write_stdout_safe(&out)?;
    }
    Ok(ExitCode::SUCCESS)
}

fn run_gate_check_args(g_args: cli::GateCheckArgs, details_mode: bool) -> Result<ExitCode, String> {
    let cli::GateCheckArgs {
        workspace,
        db,
        gates_dir,
        init,
        scan,
        clear,
        gate,
        category,
        platform,
        scope,
        dimension,
        include_tolerated,
        limit,
        offset,
        project_filter,
        file_filter,
        symbol_filter,
        target_filter,
        group_by,
        strict,
        fail_on_warning,
        max_warnings,
        format,
    } = g_args;
    cmd_gate_check(
        workspace.as_deref(),
        db.as_deref(),
        gates_dir.as_deref(),
        init,
        scan,
        clear,
        gate.as_deref(),
        category.as_deref(),
        platform.as_deref(),
        scope.as_deref(),
        dimension.as_deref(),
        include_tolerated,
        limit,
        offset,
        project_filter.as_deref(),
        file_filter.as_deref(),
        symbol_filter.as_deref(),
        target_filter.as_deref(),
        group_by.as_deref(),
        strict,
        fail_on_warning,
        max_warnings,
        format,
        details_mode,
    )
}

#[allow(clippy::too_many_arguments)]
fn cmd_gate_check(
    workspace: Option<&Path>,
    db: Option<&Path>,
    gates_dir: Option<&Path>,
    init: bool,
    scan: bool,
    clear: bool,
    gate_id: Option<&str>,
    category: Option<&str>,
    platform: Option<&str>,
    scope: Option<&str>,
    dimension: Option<&str>,
    include_tolerated: bool,
    limit: usize,
    offset: usize,
    project_filter: Option<&str>,
    file_filter: Option<&str>,
    symbol_filter: Option<&str>,
    target_filter: Option<&str>,
    group_by: Option<&str>,
    strict: bool,
    fail_on_warning: bool,
    max_warnings: Option<usize>,
    format: GateOutputFormat,
    details_mode: bool,
) -> Result<ExitCode, String> {
    let inferred_ws = gates_dir.and_then(|dir| {
        let parent = dir.parent()?;
        if parent
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(ce_storage::CE_DIR))
        {
            parent.parent()
        } else {
            Some(dir)
        }
    });
    let effective_ws = workspace.or(inferred_ws);
    if init || scan || clear {
        let quiet_logs = format != GateOutputFormat::Table;
        commands_extended::prepare_gate_workspace(
            effective_ws,
            db,
            gates_dir,
            platform,
            init,
            scan,
            clear,
            quiet_logs,
        )?;
    }
    let (paths, store) = open_store(db, effective_ws)?;
    let gate_root = effective_ws.unwrap_or(&paths.root);
    let project_scope = project_filter
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|p| ce_gates::ProjectViolationScope::resolve(&store, p));
    let violation_filter = ce_gates::ViolationScopeFilter {
        project: project_scope.as_ref(),
        file: file_filter,
        symbol: symbol_filter,
        target: target_filter,
    };

    if let Some(id) = gate_id {
        let engine = GateExecutionEngine::new(&store, gate_root);
        let gate = engine
            .repository()
            .get_gate_by_id(id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("Gate '{id}' not found."))?;
        let mut res = engine.check_gate(&gate);
        ce_gates::filter_gate_result(&mut res, &violation_filter);
        let duration = std::time::Duration::from_millis(res.duration_ms);
        let single_report = ce_gates::GateCheckReport::from_results(vec![res], duration);
        let res_ref = &single_report.results[0];
        match format {
            GateOutputFormat::Table => {
                if details_mode {
                    commands_extended::print_single_gate_details(
                        res_ref,
                        include_tolerated,
                        offset,
                        limit,
                    );
                } else {
                    commands_extended::print_single_gate_summary(res_ref);
                }
            }
            GateOutputFormat::Markdown => {
                commands_extended::print_gate_report_markdown(&single_report);
            }
            GateOutputFormat::Github => {
                commands_extended::print_gate_report_github(&single_report);
            }
            GateOutputFormat::Sarif => {
                commands_extended::print_gate_report_sarif(&single_report)?;
            }
            GateOutputFormat::Json => {
                let payload =
                    summarize_gate_result(res_ref, include_tolerated, offset, limit, details_mode);
                print_formatted(&payload, OutputFormat::Json)?;
            }
            GateOutputFormat::Yaml => {
                let payload =
                    summarize_gate_result(res_ref, include_tolerated, offset, limit, details_mode);
                print_formatted(&payload, OutputFormat::Yaml)?;
            }
        }
        if let Some(gb) = group_by {
            let grouped = ce_gates::group_report_violations(
                &single_report,
                gb,
                include_tolerated || strict,
            );
            let mut buf = format!("\nGrouped violations by '{gb}':\n");
            for (k, cnt) in &grouped {
                buf.push_str(&format!("  {cnt:>5}  {k}\n"));
            }
            human_fmt::write_stdout_raw(&buf)?;
        }
        let failed_policy = !single_report.is_success
            || (strict
                && (single_report.warning_count > 0
                    || single_report.tolerated_violations_count > 0))
            || (fail_on_warning && single_report.warning_count > 0)
            || max_warnings.is_some_and(|mw| single_report.warning_count > mw);
        return Ok(if failed_policy {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        });
    }

    let filter = GateFilter {
        scope: scope.map(InvariantScope::from_lenient),
        dimension: dimension.map(InvariantDimension::from_lenient),
        category: category.map(GateCategory::from_lenient),
        platform: platform.map(ToOwned::to_owned),
    };
    let raw_report = GateExecutionEngine::check_all_filtered(&store, gate_root, &filter)
        .map_err(|e| e.to_string())?;
    let report = ce_gates::filter_gate_report(raw_report, &violation_filter);

    match format {
        GateOutputFormat::Table => {
            if details_mode {
                commands_extended::print_gate_report_details(
                    &report,
                    include_tolerated,
                    offset,
                    limit,
                );
            } else {
                commands_extended::print_gate_report_table(&report);
            }
        }
        GateOutputFormat::Markdown => commands_extended::print_gate_report_markdown(&report),
        GateOutputFormat::Github => commands_extended::print_gate_report_github(&report),
        GateOutputFormat::Sarif => commands_extended::print_gate_report_sarif(&report)?,
        GateOutputFormat::Yaml | GateOutputFormat::Json => {
            let gates: Vec<Value> = report
                .results
                .iter()
                .map(|r| summarize_gate_result(r, include_tolerated, offset, limit, details_mode))
                .collect();
            let payload = json!({
                "is_success": report.is_success,
                "total_gates": report.total_gates,
                "passed": report.passed_count,
                "warnings": report.warning_count,
                "failed": report.failed_count,
                "new_violations": report.new_violations_count,
                "tolerated_violations": report.tolerated_violations_count,
                "ratchet_opportunities": report.ratchet_opportunities,
                "total_duration_ms": report.total_duration_ms,
                "gates": gates,
            });
            let out_fmt = if format == GateOutputFormat::Json {
                OutputFormat::Json
            } else {
                OutputFormat::Yaml
            };
            print_formatted(&payload, out_fmt)?;
        }
    }
    if let Some(gb) = group_by {
        let grouped =
            ce_gates::group_report_violations(&report, gb, include_tolerated || strict);
        let mut buf = format!("\nGrouped violations by '{gb}':\n");
        for (k, cnt) in &grouped {
            buf.push_str(&format!("  {cnt:>5}  {k}\n"));
        }
        human_fmt::write_stdout_raw(&buf)?;
    }

    let failed_policy = !report.is_success
        || (strict && (report.warning_count > 0 || report.tolerated_violations_count > 0))
        || (fail_on_warning && report.warning_count > 0)
        || max_warnings.is_some_and(|mw| report.warning_count > mw);

    Ok(if failed_policy {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

fn summarize_gate_result(
    res: &ce_gates::GateCheckResult,
    include_tolerated: bool,
    offset: usize,
    limit: usize,
    details_mode: bool,
) -> Value {
    let mut obj = json!({
        "id": res.gate.id,
        "name": res.gate.name,
        "status": res.status.badge(),
        "duration_ms": res.duration_ms,
        "baseline_count": res.baseline_count,
        "new_violations_count": res.new_violations.len(),
        "tolerated_violations_count": res.tolerated_violations.len(),
    });
    if details_mode {
        if let Some(ref desc) = res.gate.description {
            obj["description"] = Value::String(desc.clone());
        }
        if let Some(ref rem) = res.gate.remediation {
            obj["remediation"] = Value::String(rem.clone());
        }
    }
    if let Some(ref err) = res.error_message {
        obj["error"] = Value::String(err.clone());
    }
    if !res.new_violations.is_empty() {
        obj["new_violations"] = Value::Array(
            res.new_violations
                .iter()
                .skip(offset)
                .take(limit)
                .map(|v| {
                    json!({
                        "location": v.location(),
                        "symbol": v.symbol,
                        "target": v.target,
                        "message": v.message,
                    })
                })
                .collect(),
        );
    }
    if include_tolerated && !res.tolerated_violations.is_empty() {
        obj["tolerated_violations"] = Value::Array(
            res.tolerated_violations
                .iter()
                .skip(offset)
                .take(limit)
                .map(|v| {
                    json!({
                        "location": v.location(),
                        "symbol": v.symbol,
                        "target": v.target,
                        "message": v.message,
                    })
                })
                .collect(),
        );
    }
    obj
}

#[allow(clippy::too_many_arguments)]
fn cmd_scan(
    target: Option<&Path>,
    output: Option<&Path>,
    auto_init: bool,
    clear: bool,
    profile: Option<cli::ScanProfileArg>,
    max_layer: Option<u8>,
    key_index: Option<cli::KeyIndexModeArg>,
    watch: bool,
    format: ScanOutputFormat,
    progress: cli::ProgressDetailArg,
    diagnostics: cli::DiagnosticsLevelArg,
) -> Result<ExitCode, String> {
    let raw_target = match target {
        Some(p) => p.to_path_buf(),
        None => std::env::current_dir().map_err(|e| format!("Failed to read cwd: {e}"))?,
    };
    let target_dir = clean_abs_path(&raw_target);

    let log_to_stderr = format != ScanOutputFormat::Text;
    let log_line = move |msg: &str| {
        let ts = format_local_hms();
        let line = if let Some(rest) = msg.strip_prefix("warn: ") {
            format!("[{ts}] warn: {rest}")
        } else {
            format!("[{ts}] info: {msg}")
        };
        if log_to_stderr {
            let mut err = io::stderr().lock();
            let _ = writeln!(err, "{line}");
            let _ = err.flush();
        } else {
            let mut out = io::stdout().lock();
            let _ = writeln!(out, "{line}");
            let _ = out.flush();
        }
    };

    let (workspace_root, db_path) = if let Some(explicit_out) = output {
        (target_dir.clone(), explicit_out.to_path_buf())
    } else if ce_storage::custom_ce_data_dir_override().is_some() {
        let ce_dir = ce_storage::resolve_ce_data_dir(&target_dir);
        std::fs::create_dir_all(&ce_dir)
            .map_err(|e| format!("Failed to create custom data directory '{}': {e}", ce_dir.display()))?;
        (target_dir.clone(), ce_dir.join(ce_storage::GRAPH_DB_FILE))
    } else if let Some(ws_root) = find_nearest_workspace(&target_dir) {
        let db = ce_storage::resolve_ce_data_dir(&ws_root).join(ce_storage::GRAPH_DB_FILE);
        (ws_root, db)
    } else if auto_init {
        let ws_name = target_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("workspace")
            .to_owned();
        let ws = initialize_workspace(&target_dir, &ws_name)?;
        log_line(&format!(
            "Initialized new CodeExplorer workspace at '{}'",
            ws.root.display()
        ));
        (ws.root, ws.db_path)
    } else {
        return Err(format!(
            "No CodeExplorer workspace (.ce) found in '{}'. Run 'ce init' first or pass '--init'.",
            target_dir.display()
        ));
    };

    if clear && db_path.exists() {
        if let Err(e) = std::fs::remove_file(&db_path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Err(format!(
                "Failed to remove existing database '{}': {e}",
                db_path.display()
            ));
        }
        let _ = std::fs::remove_file(format!("{}-wal", db_path.display()));
        let _ = std::fs::remove_file(format!("{}-shm", db_path.display()));
    }

    log_line(&format!(
        "Workspace: {} ({})",
        workspace_root.display(),
        db_path.display()
    ));
    let (custom_detectors, detector_issues) = detectors::load_workspace_detectors(&target_dir);
    for issue in &detector_issues {
        log_line(&format!(
            "warn: custom YAML detector '{}' ignored: {}",
            issue.file_path, issue.message
        ));
    }
    if !custom_detectors.is_empty() {
        log_line(&format!(
            "Loaded {} custom workspace YAML detector(s) from .ce/detectors/",
            custom_detectors.len()
        ));
    } else if target_dir != workspace_root {
        let (ws_detectors, _) = detectors::load_workspace_detectors(&workspace_root);
        if !ws_detectors.is_empty() {
            log_line(&format!(
                "warn: scanning subpath '{}' without local .ce/detectors/; {} workspace-root detector(s) in '{}' are not applied to subpath scans",
                target_dir.display(),
                ws_detectors.len(),
                workspace_root.display()
            ));
        }
    }
    log_line(&format!("Scanning:  {}...", target_dir.display()));

    let progress_detail: ce_indexing::ProgressDetail = progress.into();
    let diagnostics_level: ce_indexing::DiagnosticsLevel = diagnostics.into();
    let mut v2_opts = if clear {
        ce_indexing::IndexOptions::from_workspace_settings(&target_dir, &db_path)
    } else {
        ce_indexing::IndexOptions::for_existing_db(&target_dir, &db_path)
    }
    .with_clear(clear)
    .with_progress_detail(progress_detail)
    .with_diagnostics(diagnostics_level)
    .with_progress(std::sync::Arc::new(log_line));
    if let Some(p) = profile {
        v2_opts = v2_opts.with_profile(match p {
            cli::ScanProfileArg::Full => ce_indexing::ScanProfile::Full,
            cli::ScanProfileArg::Arch => ce_indexing::ScanProfile::Arch,
        });
    }
    if let Some(layer) = max_layer {
        v2_opts = v2_opts.with_max_layer(ce_ontology::OntologyLayer::from_u8(layer));
    }
    if let Some(ki) = key_index {
        v2_opts = v2_opts.with_key_index(match ki {
            cli::KeyIndexModeArg::Standard => ce_indexing::KeyIndexMode::Standard,
            cli::KeyIndexModeArg::Extended => ce_indexing::KeyIndexMode::Extended,
        });
    }
    let sdk_registry = platform_wiring::build_sdk_registry();
    let v2_semantics = ce_indexing::SemanticsRegistry::with_all_platforms();
    let indexer = ce_indexing::IndexerV2::new(&sdk_registry, &v2_semantics);
    let stats = indexer
        .scan(&v2_opts)
        .map_err(|e| format!("Scan (v2) failed: {e}"))?;
    match format {
        ScanOutputFormat::Text => {
            if stats.was_noop_fast_path {
                println!(
                    "\n✓ Workspace unchanged (v2 cache hit in {}ms).",
                    stats.elapsed_ms
                );
            } else {
                println!(
                    "\n✓ Successfully indexed {} nodes and {} relationships in {}s ({}ms)!",
                    stats.nodes_written,
                    stats.edges_written,
                    ce_indexing::format_seconds_2dp(stats.elapsed_ms),
                    ce_indexing::format_thousands(stats.elapsed_ms as u128),
                );
                if !stats.nodes_by_kind.is_empty() {
                    println!("Nodes breakdown:");
                    let mut rows: Vec<(&String, &usize)> = stats.nodes_by_kind.iter().collect();
                    rows.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
                    for (kind, count) in rows {
                        println!("  - {:<20}: {:>6}", kind, count);
                    }
                }
            }
            if diagnostics_level.is_enabled() {
                print_scan_diagnostics(&stats, diagnostics_level);
            }
        }
        ScanOutputFormat::Yaml => print_formatted(&stats, OutputFormat::Yaml)?,
        ScanOutputFormat::Json => print_formatted(&stats, OutputFormat::Json)?,
    }
    if watch {
        return dx_commands::watch_workspace_loop(&indexer, &v2_opts);
    }
    Ok(ExitCode::SUCCESS)
}

fn print_scan_diagnostics(
    stats: &ce_indexing::IndexStats,
    level: ce_indexing::DiagnosticsLevel,
) {
    let Some(diag) = stats.diagnostics.as_ref() else {
        return;
    };
    let p = &diag.phases;
    println!("\nDiagnostics ({}):", level.as_str());
    println!(
        "  Phases: discovery={}ms  L1={}ms  L2={}ms  L3-4={}ms  L5={}ms  persist={}ms (nodes={}ms, edges={}ms, indices={}ms)",
        p.discovery_ms,
        p.layer1_ms,
        p.layer2_ms,
        p.layer3_4_ms,
        p.layer5_ms,
        p.persist_ms,
        stats.write_nodes_ms,
        stats.write_edges_ms,
        stats.write_indices_ms,
    );
    if level.is_profile()
        && let Some(inp) = diag.l5_inputs.as_ref()
    {
        println!(
            "  L5 inputs: nodes={} edges={} refs={} call_slices={} consts={}({} files) var_bindings={} config_kv={}({} files) fn_params={} type_hints={} fn_hints={} call_props={}",
            inp.alive_nodes,
            inp.alive_edges,
            inp.unresolved_refs,
            inp.call_slices,
            inp.const_entries,
            inp.const_files,
            inp.var_bindings,
            inp.config_kv_entries,
            inp.config_kv_files,
            inp.fn_params,
            inp.type_hints,
            inp.fn_hints,
            inp.call_site_props,
        );
    }
    if !stats.pass_telemetry.is_empty() {
        println!("  Layer 5 passes:");
        for pt in &stats.pass_telemetry {
            println!(
                "    {:<22} {:>6}ms | +nodes={:<6} -nodes={:<5} +edges={:<7} refs={}",
                pt.name,
                pt.elapsed_ms,
                pt.nodes_added,
                pt.nodes_pruned,
                pt.edges_added,
                pt.refs_resolved,
            );
            if level.is_profile() {
                for sub in &pt.sub_timings {
                    if let Some(ref detail) = sub.detail {
                        println!("      - {:<20} {:>6}ms ({detail})", sub.stage, sub.elapsed_ms);
                    } else {
                        println!("      - {:<20} {:>6}ms", sub.stage, sub.elapsed_ms);
                    }
                }
            }
        }
    }
}

fn cmd_context(
    query: &str,
    dir: Option<&Path>,
    db: Option<&Path>,
    project: Option<&str>,
    format: OutputFormat,
) -> Result<ExitCode, String> {
    let (paths, store) = open_store(db, dir)?;
    let mut req = ContextPackRequest::new(query);
    req.include_gates = true;
    req.gate_rules = load_context_gate_rules(&paths.root);
    let svc = AnalysisService::new(&store);
    let pack = svc
        .build_task_context_pack_filtered(&req, project, false)
        .map_err(|e| e.to_string())?;
    print_formatted(&pack, format)?;
    Ok(ExitCode::SUCCESS)
}

fn cmd_serve(
    workspace: Option<std::path::PathBuf>,
    db: Option<std::path::PathBuf>,
    profile: McpToolProfile,
    watch: bool,
) -> Result<ExitCode, String> {
    let registry = platform_wiring::build_sdk_registry();
    let dispatcher = CodeExplorerDispatcher::new(workspace, db, registry);
    let _watcher_guard = if watch {
        Some(dispatcher.start_background_watcher())
    } else {
        None
    };
    let server = McpServer::with_profile(dispatcher, profile);
    let stdin = io::stdin();
    let stdout = io::stdout();
    server
        .run_stdio(stdin.lock(), stdout.lock())
        .map_err(|e| format!("MCP stdio error: {e}"))?;
    Ok(ExitCode::SUCCESS)
}
