    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use ce_ontology::{NodeKind, RelationshipKind};
    use ce_parsers_shared::ids;

    use super::*;
    use crate::projects::discover_projects;

    fn make_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ce_cfg_enrich_{label}_{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn build_project_index(root: &Path, manifest_paths: &[String]) -> ProjectIndex {
        let res = discover_projects(root, manifest_paths);
        ProjectIndex::new(res.projects)
    }

    #[test]
    fn enriches_env_files_with_databases_datasets_external_services_and_topics() {
        let root = make_temp_dir("env");
        let svc_dir = root.join("services").join("rtb");
        fs::create_dir_all(&svc_dir).unwrap();

        fs::write(
            svc_dir.join("package.json"),
            r#"{"name": "rtb", "dependencies": {"express": "^4.18.0"}}"#,
        )
        .unwrap();
        fs::write(
            svc_dir.join(".env.example"),
            r#"
# Database connections
DATABASE_URL=postgresql://user:pass@pg.internal:5432/bundles?sslmode=disable
MYSQL_URL="mysql://root:secret@mysql.internal:3306/landers"
REDIS_URL=redis://redis.internal:6379/0
CLICKHOUSE_DB=metrics_v2
BQ_DATASET=gcp_metrics_history
POSTGRES_DB=rtb

# External services
STATS_API_URL=https://nw-stats-end.ats-nw-stats-end.svc.cluster.local/v1/ingest
SSP_ENDPOINT=https://ssp2-api.galaksion.com/bid
VARSUI_HOST=varsui.at-systems.pro
LOCAL_API_URL=http://localhost:8080/health
LOOPBACK_URL=http://127.0.0.1:3000
PLACEHOLDER_URL=https://example.com/api

# Messaging
AMQP_URL=amqp://guest:guest@rabbit.internal:5672/events_vhost
KAFKA_ORDER_TOPIC=order_created
RABBITMQ_HOST=rabbit.internal
"#,
        )
        .unwrap();

        let rel_paths = vec![
            "services/rtb/package.json".to_owned(),
            "services/rtb/.env.example".to_owned(),
        ];
        let project_index = build_project_index(&root, &rel_paths);
        let proj = project_index
            .find_owner("services/rtb/.env.example")
            .expect("owning project discovered");
        let proj_id = proj.id.clone();
        let workload_id = proj.workload_id.clone();

        let mut nodes = Vec::new();
        let mut edges = Vec::new();

        let emitted = enrich_config_files(&root, &rel_paths, &project_index, &mut nodes, &mut edges);
        assert!(emitted >= 8, "expected >= 8 nodes emitted, got {emitted}");

        // Databases
        assert!(nodes
            .iter()
            .any(|n| n.kind == NodeKind::Database && n.name == "PostgreSQL.bundles"));
        assert!(nodes
            .iter()
            .any(|n| n.kind == NodeKind::Database && n.name == "MySQL.landers"));
        assert!(nodes
            .iter()
            .any(|n| n.kind == NodeKind::Database && n.name == "Redis.cache"));
        assert!(nodes
            .iter()
            .any(|n| n.kind == NodeKind::Database && n.name == "PostgreSQL.rtb"));
        assert!(nodes
            .iter()
            .any(|n| n.kind == NodeKind::Database && n.name == "ClickHouse.metrics_v2"));

        // DataSets
        assert!(nodes
            .iter()
            .any(|n| n.kind == NodeKind::DataSet && n.name == "gcp_metrics_history"));
        assert!(nodes
            .iter()
            .any(|n| n.kind == NodeKind::DataSet && n.name == "rtb"));

        // ExternalServices (real hosts present, local/placeholder excluded)
        assert!(nodes.iter().any(|n| {
            n.kind == NodeKind::ExternalService
                && n.name == "nw-stats-end.ats-nw-stats-end.svc.cluster.local"
        }));
        assert!(nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name == "ssp2-api.galaksion.com"));
        assert!(nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name == "varsui.at-systems.pro"));
        assert!(!nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name == "localhost"));
        assert!(!nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name == "127.0.0.1"));
        assert!(!nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name == "example.com"));

        // Topics (real topics present, RABBITMQ_HOST ignored)
        assert!(nodes
            .iter()
            .any(|n| n.kind == NodeKind::Topic && n.name == "events_vhost"));
        assert!(nodes
            .iter()
            .any(|n| n.kind == NodeKind::Topic && n.name == "order_created"));
        assert!(!nodes
            .iter()
            .any(|n| n.kind == NodeKind::Topic && n.name == "rabbit.internal"));

        // Edges from owning Project and Workload
        assert!(edges
            .iter()
            .any(|e| e.from_id == proj_id && e.kind == RelationshipKind::UsesDb));
        assert!(edges
            .iter()
            .any(|e| e.from_id == workload_id && e.kind == RelationshipKind::ServiceCall));
        assert!(edges
            .iter()
            .any(|e| e.from_id == proj_id && e.kind == RelationshipKind::Publishes));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn enriches_wrangler_toml_and_jsonc_bindings() {
        let root = make_temp_dir("wrangler");
        let w1 = root.join("workers").join("edge");
        let w2 = root.join("workers").join("gate");
        fs::create_dir_all(&w1).unwrap();
        fs::create_dir_all(&w2).unwrap();

        fs::write(
            w1.join("wrangler.toml"),
            r#"
name = "edge-worker"
main = "src/index.ts"

[[services]]
binding = "CAPTCHA"
service = "captcha-service"

[[services]]
binding = "BOT"
service = "bot-detector"

[[d1_databases]]
binding = "DB"
database_name = "edge_catalog"

[[kv_namespaces]]
binding = "SESSION_KV"
id = "abc123"

[[r2_buckets]]
binding = "ASSETS_BUCKET"
bucket_name = "prod-assets"

[[queues.producers]]
binding = "EVENTS_QUEUE"
queue = "click-events"

[[queues.consumers]]
queue = "click-events-dlq"

[vars]
ORIGIN_API_URL = "https://origin.at-systems.pro/api"
"#,
        )
        .unwrap();

        fs::write(
            w2.join("wrangler.jsonc"),
            r#"
{
  // Commented wrangler jsonc
  "name": "gate-worker",
  "services": [
    { "binding": "AUTH_SVC", "service": "auth-worker", },
  ],
  "d1_databases": [
    { "binding": "GATE_DB", "database_name": "gate_rules" }
  ],
  "kv_namespaces": [
    { "binding": "RATE_LIMIT_KV", "id": "def456" }
  ],
  "queues": {
    "producers": [{ "queue": "audit-log", "binding": "AUDIT" }],
  },
}
"#,
        )
        .unwrap();

        let rel_paths = vec![
            "workers/edge/wrangler.toml".to_owned(),
            "workers/gate/wrangler.jsonc".to_owned(),
        ];
        let project_index = build_project_index(&root, &rel_paths);
        let p1_id = project_index
            .find_owner("workers/edge/wrangler.toml")
            .expect("edge worker owner")
            .id
            .clone();
        let p2_id = project_index
            .find_owner("workers/gate/wrangler.jsonc")
            .expect("gate worker owner")
            .id
            .clone();

        let mut nodes = Vec::new();
        let mut edges = Vec::new();

        enrich_config_files(&root, &rel_paths, &project_index, &mut nodes, &mut edges);

        assert!(nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name == "CAPTCHA"));
        assert!(nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name == "BOT"));
        assert!(nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name == "AUTH_SVC"));
        assert!(nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name == "origin.at-systems.pro"));
        assert!(nodes
            .iter()
            .any(|n| n.kind == NodeKind::Database && n.name == "D1.edge_catalog"));
        assert!(nodes
            .iter()
            .any(|n| n.kind == NodeKind::Database && n.name == "D1.gate_rules"));
        // Wrangler KV/R2/DO bindings are not emitted as CloudResource (Terraform only, matching C#).
        assert!(!nodes.iter().any(|n| n.kind == NodeKind::CloudResource));
        assert!(nodes
            .iter()
            .any(|n| n.kind == NodeKind::Topic && n.name == "click-events"));
        assert!(nodes
            .iter()
            .any(|n| n.kind == NodeKind::Topic && n.name == "click-events-dlq"));
        assert!(nodes
            .iter()
            .any(|n| n.kind == NodeKind::Topic && n.name == "audit-log"));

        assert!(edges
            .iter()
            .any(|e| e.from_id == p1_id && e.kind == RelationshipKind::Consumes));
        assert!(edges
            .iter()
            .any(|e| e.from_id == p2_id && e.kind == RelationshipKind::Publishes));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn enriches_appsettings_json_and_docker_compose_yaml() {
        let root = make_temp_dir("appsettings_compose");
        let api_dir = root.join("src").join("Api");
        fs::create_dir_all(&api_dir).unwrap();

        fs::write(
            api_dir.join("Api.csproj"),
            r#"<Project Sdk="Microsoft.NET.Sdk.Web" />"#,
        )
        .unwrap();
        fs::write(
            api_dir.join("appsettings.Production.json"),
            r#"
{
  // Production settings
  "ConnectionStrings": {
    "DefaultConnection": "Host=pg.prod.internal;Port=5432;Database=billing;Username=app",
    "Redis": "redis://cache.prod.internal:6379",
  },
  "Services": {
    "Payments": {
      "BaseUrl": "https://payments.internal.corp/v2"
    }
  }
}
"#,
        )
        .unwrap();

        fs::write(
            root.join("docker-compose.yml"),
            r#"
services:
  db:
    image: postgres:16
    environment:
      - POSTGRES_DB=split_core
  worker:
    environment:
      TRACKING_API_URL: https://tracker.at-systems.pro/collect
      QUEUE_EVENTS: analytics_events
"#,
        )
        .unwrap();

        let rel_paths = vec![
            "src/Api/Api.csproj".to_owned(),
            "src/Api/appsettings.Production.json".to_owned(),
            "docker-compose.yml".to_owned(),
        ];
        let project_index = build_project_index(&root, &rel_paths);
        let mut nodes = Vec::new();
        let mut edges = Vec::new();

        enrich_config_files(&root, &rel_paths, &project_index, &mut nodes, &mut edges);

        assert!(nodes
            .iter()
            .any(|n| n.kind == NodeKind::Database && n.name == "PostgreSQL.billing"));
        assert!(nodes
            .iter()
            .any(|n| n.kind == NodeKind::Database && n.name == "Redis.cache"));
        assert!(nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name == "payments.internal.corp"));
        assert!(nodes
            .iter()
            .any(|n| n.kind == NodeKind::Database && n.name == "PostgreSQL.split_core"));
        assert!(nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name == "tracker.at-systems.pro"));
        assert!(nodes
            .iter()
            .any(|n| n.kind == NodeKind::Topic && n.name == "analytics_events"));

        // Unowned root docker-compose edges originate from Workspace (`ws`).
        assert!(edges
            .iter()
            .any(|e| e.from_id == ids::workspace_id() && e.kind == RelationshipKind::ServiceCall));

        let _ = fs::remove_dir_all(&root);
    }
