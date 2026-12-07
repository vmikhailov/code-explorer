    use super::*;
    use serde_json::json;

    #[test]
    fn classify_js_project_identifies_workers_services_apps_cli_tests_and_libraries() {
        // 1. Worker via wrangler.toml presence
        let empty = json!({ "name": "edge-router" });
        assert_eq!(
            classify_js_project("edge-router", "workers/edge-router", &empty, true),
            NodeKind::Worker
        );

        // 2. Worker via wrangler / workers-types dependency
        let worker_dep = json!({
            "name": "auth-edge",
            "devDependencies": { "@cloudflare/workers-types": "^4.0.0" }
        });
        assert_eq!(
            classify_js_project("auth-edge", "workers/auth-edge", &worker_dep, false),
            NodeKind::Worker
        );

        // 3. Service via NestJS / Express dependency
        let nest_svc = json!({
            "name": "@ats/billing",
            "dependencies": { "@nestjs/core": "^10.0.0", "@nestjs/common": "^10.0.0" }
        });
        assert_eq!(
            classify_js_project("@ats/billing", "services/billing", &nest_svc, false),
            NodeKind::Service
        );

        // 4. Service via naming suffix (no explicit framework dep)
        let suffix_svc = json!({
            "name": "@ats/candidate-bff",
            "dependencies": { "axios": "^1.0.0" }
        });
        assert_eq!(
            classify_js_project("@ats/candidate-bff", "apps/candidate-bff", &suffix_svc, false),
            NodeKind::Service
        );

        // 5. App via React / Vite / Next / Remix
        let react_app = json!({
            "name": "web-portal",
            "dependencies": { "react": "^18.0.0", "express": "^4.0.0" }
        });
        assert_eq!(
            classify_js_project("web-portal", "apps/web-portal", &react_app, false),
            NodeKind::App
        );

        let remix_app = json!({
            "name": "dashboard",
            "dependencies": { "@remix-run/react": "^2.0.0" }
        });
        assert_eq!(
            classify_js_project("dashboard", "apps/dashboard", &remix_app, false),
            NodeKind::App
        );

        // 6. CliTool via `bin`
        let cli_pkg = json!({
            "name": "ats-cli",
            "bin": { "ats": "./dist/cli.js" }
        });
        assert_eq!(
            classify_js_project("ats-cli", "tools/ats-cli", &cli_pkg, false),
            NodeKind::CliTool
        );

        // 7. TestSuite via suffix
        let e2e_pkg = json!({
            "name": "ats-e2e",
            "devDependencies": { "playwright": "^1.0.0" }
        });
        assert_eq!(
            classify_js_project("ats-e2e", "tests/e2e", &e2e_pkg, false),
            NodeKind::TestSuite
        );

        // 8. Library default (shared packages with main/exports)
        let lib_pkg = json!({
            "name": "@ats/shared-dto",
            "main": "dist/index.js",
            "exports": { ".": "./dist/index.js" },
            "dependencies": { "zod": "^3.0.0" }
        });
        assert_eq!(
            classify_js_project("@ats/shared-dto", "libs/shared-dto", &lib_pkg, false),
            NodeKind::Library
        );

        // 9. CLI `bin` takes priority over `@cloudflare/workers-types` devDependency
        let cli_with_cf_types = json!({
            "name": "adhub-cli",
            "bin": { "adhub-cli": "src/index.ts" },
            "devDependencies": { "@cloudflare/workers-types": "^4.0.0" }
        });
        assert_eq!(
            classify_js_project("adhub-cli", "services/adhub/adhub-cli", &cli_with_cf_types, false),
            NodeKind::CliTool
        );

        // 10. Strong library contract (`peerDependencies` / `publishConfig`) beats NestJS dep
        let nest_lib = json!({
            "name": "@ats/common-nest",
            "main": "dist/index.js",
            "peerDependencies": { "@nestjs/common": "^10.0.0" },
            "publishConfig": { "registry": "https://npm.pkg.github.com" },
            "dependencies": { "@nestjs/core": "^10.0.0" }
        });
        assert_eq!(
            classify_js_project("@ats/common-nest", "src/integrations/libs/common-nest", &nest_lib, false),
            NodeKind::Library
        );
    }

    #[test]
    fn discovers_wrangler_terraform_scripts_excludes_subpath_and_orders_topologically() {
        let uniq = format!(
            "ce_proj_l2_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(uniq);
        std::fs::create_dir_all(root.join("src/fe/projects/ui/src/lib/button")).unwrap();
        std::fs::create_dir_all(root.join("src/cf-worker/workers/tracker-worker/workers-site")).unwrap();
        std::fs::create_dir_all(root.join("src/infra/modules/cluster-base")).unwrap();
        std::fs::create_dir_all(root.join("src/docs/documentation")).unwrap();
        std::fs::create_dir_all(root.join("src/libs/typeorm")).unwrap();
        std::fs::create_dir_all(root.join("src/services/bff")).unwrap();

        // Angular UI library + secondary entry point (should NOT be a separate project)
        std::fs::write(root.join("src/fe/projects/ui/ng-package.json"), "{}").unwrap();
        std::fs::write(
            root.join("src/fe/projects/ui/package.json"),
            r#"{"name":"@org/ui","peerDependencies":{"@angular/core":"^17.0.0"}}"#,
        )
        .unwrap();
        std::fs::write(
            root.join("src/fe/projects/ui/src/lib/button/package.json"),
            r#"{"ngPackage":{"lib":{"entryFile":"public-api.ts"}}}"#,
        )
        .unwrap();

        // Standalone Cloudflare worker + absorbed workers-site/package.json
        std::fs::write(
            root.join("src/cf-worker/workers/tracker-worker/wrangler.toml"),
            "name = \"tracker-worker-dev\"\nmain = \"workers-site/index.js\"\n",
        )
        .unwrap();
        std::fs::write(
            root.join("src/cf-worker/workers/tracker-worker/workers-site/package.json"),
            r#"{"name":"workers-site"}"#,
        )
        .unwrap();

        // Terraform module
        std::fs::write(
            root.join("src/infra/modules/cluster-base/main.tf"),
            "resource \"null_resource\" \"x\" {}\n",
        )
        .unwrap();

        // Fallback loose script dir
        std::fs::write(
            root.join("src/docs/documentation/export.ps1"),
            "Write-Host 'hi'\n",
        )
        .unwrap();

        // Inter-project dependency for topological ordering: bff -> @org/typeorm
        std::fs::write(
            root.join("src/libs/typeorm/package.json"),
            r#"{"name":"@org/typeorm","main":"dist/index.js","types":"dist/index.d.ts"}"#,
        )
        .unwrap();
        std::fs::write(
            root.join("src/services/bff/package.json"),
            r#"{"name":"bff","dependencies":{"@nestjs/core":"^10.0.0","@org/typeorm":"1.0.0"}}"#,
        )
        .unwrap();

        let files = vec![
            "src/fe/projects/ui/ng-package.json".to_owned(),
            "src/fe/projects/ui/package.json".to_owned(),
            "src/fe/projects/ui/src/lib/button/package.json".to_owned(),
            "src/cf-worker/workers/tracker-worker/wrangler.toml".to_owned(),
            "src/cf-worker/workers/tracker-worker/workers-site/package.json".to_owned(),
            "src/infra/modules/cluster-base/main.tf".to_owned(),
            "src/docs/documentation/export.ps1".to_owned(),
            "src/libs/typeorm/package.json".to_owned(),
            "src/services/bff/package.json".to_owned(),
        ];

        let res = discover_projects(&root, &files);
        let dirs: Vec<&str> = res.projects.iter().map(|p| p.rel_dir.as_str()).collect();
        assert_eq!(res.projects.len(), 6, "unexpected projects: {dirs:?}");
        assert!(!dirs.contains(&"src/fe/projects/ui/src/lib/button"));
        assert!(!dirs.contains(&"src/cf-worker/workers/tracker-worker/workers-site"));

        let ui = res.projects.iter().find(|p| p.rel_dir == "src/fe/projects/ui").unwrap();
        assert_eq!(ui.role, NodeKind::Library);

        let worker = res
            .projects
            .iter()
            .find(|p| p.rel_dir == "src/cf-worker/workers/tracker-worker")
            .unwrap();
        assert_eq!(worker.name, "tracker-worker");
        assert_eq!(worker.role, NodeKind::Worker);

        let tf = res
            .projects
            .iter()
            .find(|p| p.rel_dir == "src/infra/modules/cluster-base")
            .unwrap();
        assert_eq!(tf.language, "terraform");

        let scripts = res
            .projects
            .iter()
            .find(|p| p.rel_dir == "src/docs/documentation")
            .unwrap();
        assert_eq!(scripts.name, "documentation.Scripts");
        assert_eq!(scripts.role, NodeKind::CliTool);

        // Topological ordering: typeorm library must come before dependent bff service
        let typeorm_pos = res.projects.iter().position(|p| p.rel_dir == "src/libs/typeorm").unwrap();
        let bff_pos = res.projects.iter().position(|p| p.rel_dir == "src/services/bff").unwrap();
        assert!(typeorm_pos < bff_pos, "expected typeorm ({typeorm_pos}) before bff ({bff_pos})");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn uses_directory_basename_and_unique_workload_ids_for_duplicate_package_names() {
        let uniq = format!(
            "ce_proj_unique_wl_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(uniq);
        std::fs::create_dir_all(root.join("src/libs/net-common")).unwrap();
        std::fs::create_dir_all(root.join("src/group-a/api")).unwrap();
        std::fs::create_dir_all(root.join("src/group-b/api")).unwrap();

        std::fs::write(
            root.join("src/libs/net-common/package.json"),
            r#"{"name":"@atsorganization/ats-lib-ntwk-common","main":"dist/index.js","types":"dist/index.d.ts"}"#,
        )
        .unwrap();
        std::fs::write(
            root.join("src/group-a/api/package.json"),
            r#"{"name":"api","dependencies":{"@nestjs/core":"^10.0.0","@atsorganization/ats-lib-ntwk-common":"1.0.0"}}"#,
        )
        .unwrap();
        std::fs::write(
            root.join("src/group-b/api/package.json"),
            r#"{"name":"api","dependencies":{"@nestjs/core":"^10.0.0"}}"#,
        )
        .unwrap();

        let files = vec![
            "src/libs/net-common/package.json".to_owned(),
            "src/group-a/api/package.json".to_owned(),
            "src/group-b/api/package.json".to_owned(),
        ];
        let res = discover_projects(&root, &files);
        assert_eq!(res.projects.len(), 3);

        let net_common = res
            .projects
            .iter()
            .find(|p| p.rel_dir == "src/libs/net-common")
            .unwrap();
        assert_eq!(net_common.name, "net-common");
        assert_eq!(
            net_common.package_name.as_deref(),
            Some("@atsorganization/ats-lib-ntwk-common")
        );

        let api_a = res
            .projects
            .iter()
            .find(|p| p.rel_dir == "src/group-a/api")
            .unwrap();
        let api_b = res
            .projects
            .iter()
            .find(|p| p.rel_dir == "src/group-b/api")
            .unwrap();
        assert_ne!(
            api_a.workload_id, api_b.workload_id,
            "duplicate project names in different directories must have unique workload IDs"
        );

        let service_nodes: Vec<_> = res
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Service)
            .collect();
        assert_eq!(service_nodes.len(), 2, "both Service workload nodes must be materialized");

        // Dependency via scoped package_name still resolves to net-common!
        assert!(res.edges.iter().any(|e| {
            e.from_id == api_a.id
                && e.to_id == net_common.id
                && e.kind == RelationshipKind::DependsOn
        }));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cloudflare_project_parser_handles_monorepo_roles_triggers_coexistence_and_cross_worker_services() {
        let uniq = format!(
            "ce_proj_cf_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(uniq);
        std::fs::create_dir_all(root.join("workers/gateway")).unwrap();
        std::fs::create_dir_all(root.join("workers/billing")).unwrap();
        std::fs::create_dir_all(root.join("workers/cron-sync")).unwrap();
        std::fs::create_dir_all(root.join("apps/web")).unwrap();

        // 1. Gateway worker (coexists with package.json) calling internal `billing-worker` + external `stripe-proxy`
        std::fs::write(
            root.join("workers/gateway/package.json"),
            r#"{"name":"gateway-pkg","dependencies":{"hono":"^4.0.0"}}"#,
        )
        .unwrap();
        std::fs::write(
            root.join("workers/gateway/wrangler.toml"),
            r#"
name = "gateway-worker"
main = "src/index.ts"
compatibility_date = "2025-01-01"

[[routes]]
pattern = "api.example.com/*"

[[services]]
binding = "BILLING"
service = "billing-worker"

[[services]]
binding = "STRIPE"
service = "stripe-proxy"
"#,
        )
        .unwrap();

        // 2. Standalone billing worker (no package.json)
        std::fs::write(
            root.join("workers/billing/wrangler.toml"),
            r#"
name = "billing-worker"
main = "src/billing.ts"
routes = ["billing.example.com/*"]
"#,
        )
        .unwrap();

        // 3. Standalone cron worker (`wrangler.jsonc` with comments + trailing comma)
        std::fs::write(
            root.join("workers/cron-sync/wrangler.jsonc"),
            r#"{
  // Scheduled sync worker
  "name": "cron-sync",
  "main": "src/cron.py",
  "triggers": {
    "crons": ["*/5 * * * *",],
  },
}"#,
        )
        .unwrap();

        // 4. Standalone Cloudflare Pages app
        std::fs::write(
            root.join("apps/web/wrangler.toml"),
            r#"
name = "web-pages"
pages_build_output_dir = "dist"
"#,
        )
        .unwrap();

        let files = vec![
            "workers/gateway/package.json".to_owned(),
            "workers/gateway/wrangler.toml".to_owned(),
            "workers/billing/wrangler.toml".to_owned(),
            "workers/cron-sync/wrangler.jsonc".to_owned(),
            "apps/web/wrangler.toml".to_owned(),
        ];

        let res = discover_projects(&root, &files);
        assert_eq!(res.projects.len(), 4, "no duplicate project for coexisting package.json + wrangler.toml");

        let gateway = res.projects.iter().find(|p| p.rel_dir == "workers/gateway").unwrap();
        let billing = res.projects.iter().find(|p| p.rel_dir == "workers/billing").unwrap();
        let cron = res.projects.iter().find(|p| p.rel_dir == "workers/cron-sync").unwrap();
        let web = res.projects.iter().find(|p| p.rel_dir == "apps/web").unwrap();

        assert_eq!(billing.role, NodeKind::Service);
        assert_eq!(billing.project_type, "cloudflare-worker");
        assert_eq!(cron.role, NodeKind::Worker);
        assert_eq!(cron.language, "python");
        assert_eq!(web.role, NodeKind::App);
        assert_eq!(web.project_type, "cloudflare-pages");

        // Coexisting gateway project node is enriched with Cloudflare metadata
        let gw_node = res.nodes.iter().find(|n| n.id == gateway.id).unwrap();
        assert_eq!(gw_node.prop("cloud_provider").and_then(|v| v.as_str()), Some("cloudflare"));
        assert_eq!(
            gw_node.prop("cloudflare_worker_name").and_then(|v| v.as_str()),
            Some("gateway-worker")
        );

        // EntryPoint emitted for `main` and Job emitted for `triggers.crons`
        assert!(res
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::EntryPoint && n.name == "workers/gateway/src/index.ts"));
        assert!(res
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Job && n.name == "*/5 * * * *"));

        // Internal cross-worker service binding resolved to DependsOn + ServiceCall
        assert!(res.edges.iter().any(|e| {
            e.from_id == gateway.id && e.to_id == billing.id && e.kind == RelationshipKind::DependsOn
        }));
        assert!(res.edges.iter().any(|e| {
            e.from_id == gateway.workload_id
                && e.to_id == billing.workload_id
                && e.kind == RelationshipKind::ServiceCall
        }));

        // Layer 4 config enrichment: internal `billing-worker` is NOT duplicated as ExternalService,
        // while external `stripe-proxy` IS emitted as ExternalService.
        let project_index = ProjectIndex::new(res.projects.clone());
        let mut l4_nodes = Vec::new();
        let mut l4_edges = Vec::new();
        crate::config_enrichment::enrich_config_files(
            &root,
            &files,
            &project_index,
            &mut l4_nodes,
            &mut l4_edges,
        );
        assert!(
            !l4_nodes
                .iter()
                .any(|n| n.kind == NodeKind::ExternalService && n.name.eq_ignore_ascii_case("BILLING")),
            "internal worker service binding must not duplicate as ExternalService"
        );
        assert!(
            l4_nodes
                .iter()
                .any(|n| n.kind == NodeKind::ExternalService && n.name.eq_ignore_ascii_case("STRIPE")),
            "external worker service binding must still emit ExternalService"
        );

        let _ = std::fs::remove_dir_all(&root);
    }
