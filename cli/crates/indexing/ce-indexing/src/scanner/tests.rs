    use super::*;
    use std::fs;
    use std::sync::{Arc, Mutex};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn layer1_file_filtering_matches_csharp_rules() {
        assert!(should_skip_file_name("app.min.js"));
        assert!(should_skip_file_name("styles.min.css"));
        // C# skips standalone mock files.
        assert!(should_skip_file_name("user.mock.ts"));
        assert!(should_skip_file_name("api.mock.js"));
        assert!(should_skip_file_name("mocks.ts"));
        assert!(should_skip_file_name("Mock.ts"));
        assert!(!should_skip_file_name("user.service.ts"));

        let long_line = vec![b'a'; 5001];
        assert!(is_minified_bytes(&long_line));
        let few_newlines = format!("{}\n{}", "x".repeat(2500), "y".repeat(2500));
        assert!(is_minified_bytes(few_newlines.as_bytes()));
        assert!(is_minified_bytes(b"var x = __webpack_require__(1);"));
        assert!(!is_minified_bytes(b"export function hello() {\n  return 42;\n}\n"));
    }

    #[test]
    fn supported_config_files_include_env_openapi_wrangler_appsettings_circleci_only() {
        assert!(is_supported_config_file(".env"));
        assert!(is_supported_config_file("services/api/.env.production"));
        assert!(is_supported_config_file("docs/swagger.yaml"));
        assert!(is_supported_config_file("docs/openapi.json"));
        assert!(is_supported_config_file("workers/tracker/wrangler.toml"));
        assert!(is_supported_config_file("Api/appsettings.Development.json"));
        assert!(is_supported_config_file("docs/meta.json"));
        assert!(is_supported_config_file(".circleci/config.yml"));

        assert!(!is_supported_config_file("docker-compose.yml"));
        assert!(!is_supported_config_file("Dockerfile"));
        assert!(!is_supported_config_file("README.md"));
    }

    #[test]
    fn scan_materializes_structural_nodes_git_settings_and_csharp_logs() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("ce_scanner_struct_{nanos}"));
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::create_dir_all(root.join("svc")).unwrap();
        fs::write(
            root.join("svc/package.json"),
            r#"{"name":"demo-svc","dependencies":{"express":"^4.18.0"}}"#,
        )
        .unwrap();
        fs::write(root.join("svc/.env"), "PORT=3000\n").unwrap();
        fs::write(root.join("Dockerfile"), "FROM node:20\n").unwrap();

        let logs: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let logs_clone = Arc::clone(&logs);

        let reg = ParserRegistry::new();
        let scanner = WorkspaceScanner::new(&reg);
        let opts = ScanOptions::new(&root)
            .with_output_db(root.join(".ce/graph.db"))
            .with_respect_gitignore(false)
            .with_progress(move |msg| {
                logs_clone.lock().unwrap().push(msg.to_owned());
            });

        let stats = scanner.scan(&opts).expect("scan succeeds");
        assert_eq!(stats.nodes_by_kind.get("FilesStructure"), Some(&1));
        assert_eq!(stats.nodes_by_kind.get("ProjectsStructure"), Some(&1));
        assert_eq!(stats.nodes_by_kind.get("SyntaxStructure"), Some(&1));
        assert_eq!(stats.nodes_by_kind.get("SemanticStructure"), Some(&1));
        assert_eq!(stats.nodes_by_kind.get("ProjectSyntax"), Some(&1));
        assert_eq!(stats.nodes_by_kind.get("GitSettings"), Some(&1));
        // `.env` materialized as File node, `Dockerfile` NOT materialized as File node.
        assert_eq!(stats.nodes_by_kind.get("File"), Some(&1));

        let captured = logs.lock().unwrap();
        assert!(captured.iter().any(|l| l.starts_with("[Incremental:Decision]")));
        assert!(captured.iter().any(|l| l.starts_with("[Layer 1    ] Physical topology scan complete")));
        assert!(captured.iter().any(|l| l.starts_with("[Layer 2    ] Project detection scan complete")));
        assert!(captured.iter().any(|l| l.starts_with("[Layer 3    ] Scanning project 1/1: svc")));
        assert!(captured.iter().any(|l| l.starts_with("[Layer 5    ] Late binding and post-indexing analysis pass complete")));
        assert!(captured.iter().any(|l| l.starts_with("[Database   ] Bulk-flushed")));
        assert!(captured.iter().any(|l| l.starts_with("[Indexer    ] Indexing process completed successfully")));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn respects_gitignore_for_env_files_and_gates_shell_scripts_by_script_project() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("ce_scanner_env_{nanos}"));
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(root.join(".gitignore"), ".env\n.env.*\n").unwrap();
        fs::create_dir_all(root.join("svc")).unwrap();
        fs::write(
            root.join("svc/package.json"),
            r#"{"name":"@org/svc","dependencies":{"express":"^4.18.0"}}"#,
        )
        .unwrap();
        fs::write(root.join("svc/.env"), "DB_URL=postgres://localhost/app\n").unwrap();
        fs::write(root.join("svc/.env.production"), "API_URL=https://api.prod.internal\n").unwrap();

        let opts = ScanOptions::new(&root)
            .with_output_db(root.join(".ce/graph.db"))
            .with_respect_gitignore(true);
        let (files, _) = walk_workspace(&opts).expect("walk succeeds");
        assert!(
            !files.iter().any(|f| f == "svc/.env"),
            "gitignored .env must be skipped matching C# GitIgnoreTrieMatcher; got {files:?}"
        );
        assert!(should_skip_file_name("mockHydration.ts"));
        assert!(should_skip_file_name("mock_ingest.go"));

        assert!(is_shell_script_file("svc/deploy.sh"));
        assert!(is_shell_script_file("docs/export.ps1"));
        assert!(is_shell_script_file("tools/run.bat"));
        assert!(!is_shell_script_file("svc/index.ts"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn incremental_scan_skips_unchanged_and_patches_added_modified_deleted_files() {
        use ce_parsers_shared::{LanguageParser, ParseResult};
        use ce_storage::GraphStore;

        struct MiniTsParser;
        impl LanguageParser for MiniTsParser {
            fn name(&self) -> &'static str {
                "mini-ts"
            }
            fn extensions(&self) -> &'static [&'static str] {
                &["ts"]
            }
            fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
                let mut pf = ParsedFile::new(ctx.file_path, "typescript");
                let fid = ctx.file_id();
                pf.add_node(
                    ExtractedNode::new(&fid, NodeKind::File, ctx.file_path)
                        .with_path(ctx.file_path),
                );
                for line in ctx.source.lines() {
                    if let Some(rest) = line.trim().strip_prefix("export function ")
                        && let Some(fn_name) = rest.split('(').next()
                    {
                        let fn_id = ids::function_id(ctx.file_path, fn_name);
                        pf.add_node(
                            ExtractedNode::new(&fn_id, NodeKind::Function, fn_name)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path),
                        );
                        pf.add_edge(ExtractedEdge::new(&fid, &fn_id, RelationshipKind::Contains));
                    }
                }
                Ok(pf)
            }
        }

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("ce_incremental_{nanos}"));
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("package.json"), r#"{"name":"inc-demo"}"#).unwrap();
        fs::write(root.join("src/keep.ts"), "export function keepFn() {}\n").unwrap();
        fs::write(root.join("src/edit.ts"), "export function oldFn() {}\n").unwrap();
        fs::write(root.join("src/drop.ts"), "export function dropFn() {}\n").unwrap();

        let mut reg = ParserRegistry::new();
        reg.register(MiniTsParser);
        let scanner = WorkspaceScanner::new(&reg);
        let db_path = root.join(".ce/graph.db");

        // 1. Initial full scan
        let s1 = scanner
            .scan(&ScanOptions::new(&root).with_output_db(&db_path))
            .expect("initial scan");
        assert_eq!(s1.files_parsed, 3);

        // 2. Second scan with zero edits -> No-Op fast path
        let logs2: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let logs2_cb = Arc::clone(&logs2);
        let s2 = scanner
            .scan(
                &ScanOptions::new(&root)
                    .with_output_db(&db_path)
                    .with_progress(move |m| logs2_cb.lock().unwrap().push(m.to_owned())),
            )
            .expect("no-op incremental scan");
        assert_eq!(s2.files_parsed, 0);
        assert!(logs2
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("No changes detected")));

        // 3. Modify 1 file, add 1 file, delete 1 file -> Delta incremental patch
        fs::write(root.join("src/edit.ts"), "export function newFn() { return 1; }\n").unwrap();
        fs::write(root.join("src/added.ts"), "export function addedFn() {}\n").unwrap();
        fs::remove_file(root.join("src/drop.ts")).unwrap();

        let logs3: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let logs3_cb = Arc::clone(&logs3);
        let s3 = scanner
            .scan(
                &ScanOptions::new(&root)
                    .with_output_db(&db_path)
                    .with_progress(move |m| logs3_cb.lock().unwrap().push(m.to_owned())),
            )
            .expect("delta incremental scan");
        assert_eq!(s3.files_parsed, 2, "only added + modified should be parsed");
        assert!(logs3
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("Incremental scan triggered: 1 added, 1 modified, 1 deleted")));

        // Verify graph.db contents reflect the exact delta
        let store = GraphStore::open_read_only(&db_path).expect("open graph.db");
        let res = store
            .execute_cypher(
                "MATCH (f:Function) RETURN f.name AS name ORDER BY name",
                &Default::default(),
            )
            .expect("query functions");
        let names: Vec<&str> = res
            .rows
            .iter()
            .filter_map(|r| r.first().and_then(|v| v.as_str()))
            .collect();
        assert_eq!(names, vec!["addedFn", "keepFn", "newFn"]);

        // 4. Fourth scan right after delta -> again No-Op fast path!
        let s4 = scanner
            .scan(&ScanOptions::new(&root).with_output_db(&db_path))
            .expect("post-delta no-op scan");
        assert_eq!(s4.files_parsed, 0);

        drop(store);
        let _ = fs::remove_dir_all(&root);
    }
