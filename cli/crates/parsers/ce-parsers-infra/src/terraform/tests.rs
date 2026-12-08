use super::*;
use ce_parsers_shared::{NodeKind, RelationshipKind};
use serde_json::json;

fn parse_tf(path: &str, src: &str) -> ParsedFile {
    TerraformParser
        .parse(&ParseContext::new(path, src))
        .expect("terraform parse succeeded")
}

#[test]
fn aws_resources_databases_topics_env_vars_and_cross_refs() {
    let src = r#"
provider "aws" {
  region = var.aws_region
}

locals {
  bucket_prefix = "${var.env}-app"
}

resource "aws_s3_bucket" "logs" {
  bucket = "${local.bucket_prefix}-logs"
}

resource "aws_db_instance" "orders_db" {
  identifier = "orders-prod"
  engine     = "postgres"
}

resource "aws_dynamodb_table" "sessions" {
  name = "user-sessions"
}

resource "aws_sqs_queue" "events" {
  name = "order-events"
}

resource "aws_sns_topic" "alerts" {
  name = "ops-alerts"
}

resource "aws_lambda_function" "processor" {
  function_name = "order-processor"
  depends_on    = [aws_s3_bucket.logs]

  environment {
variables = {
  LOGS_BUCKET = aws_s3_bucket.logs.arn
  QUEUE_URL   = aws_sqs_queue.events.url
  VPC_ID      = module.vpc.id
}
  }
}
"#;
    let pf = parse_tf("infra/aws/main.tf", src);

    // Cloud node + UsesCloud edge from file
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Cloud && n.name == "AWS"));
    assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::UsesCloud && e.to_id == "ws:cloud:aws"));

    // Specialized Database nodes
    let pg = pf
        .nodes
        .iter()
        .find(|n| n.kind == NodeKind::Database && n.name == "orders-prod")
        .expect("orders-prod Database node");
    assert_eq!(pg.prop("engine"), Some(&json!("postgres")));
    assert_eq!(pg.prop("provider"), Some(&json!("aws")));

    let dynamo = pf
        .nodes
        .iter()
        .find(|n| n.kind == NodeKind::Database && n.name == "user-sessions")
        .expect("DynamoDB Database node");
    assert_eq!(dynamo.prop("engine"), Some(&json!("dynamodb")));

    // Specialized Topic nodes
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Topic && n.name == "order-events"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Topic && n.name == "ops-alerts"));

    // CloudResource nodes + Deploys/HostedIn edges
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::CloudResource && n.name == "aws_lambda_function.processor"));
    assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::Deploys && e.to_id == pg.id));
    assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::HostedIn && e.to_id == "ws:cloud:aws"));

    // Locals and env vars
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Member && n.name == "local.bucket_prefix"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Member && n.name == "env.LOGS_BUCKET"));

    // Intra-file resolved edge: processor -> aws_s3_bucket.logs
    assert!(pf.edges.iter().any(|e| {
        e.kind == RelationshipKind::DependsOn
            && e.from_id.contains("aws_lambda_function.processor")
            && e.to_id.contains("aws_s3_bucket.logs")
    }));

    // Cross-file unresolved refs: var.aws_region, var.env, module.vpc
    assert!(pf
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::References && r.target_name == "var.aws_region"));
    assert!(pf
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::References && r.target_name == "var.env"));
    assert!(pf
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "module.vpc"));
}

#[test]
fn gcp_bigquery_pubsub_and_cloudsql_mapping() {
    let src = r#"
provider "google" {
  project = data.google_project.current.project_id
  region  = "us-central1"
}

resource "google_bigquery_dataset" "analytics" {
  dataset_id = "ats_analytics"
}

resource "google_bigquery_table" "events" {
  dataset_id = google_bigquery_dataset.analytics.dataset_id
  table_id   = "candidate_events"
}

resource "google_pubsub_topic" "ingest" {
  name = "ats-ingest-topic"
}

resource "google_sql_database_instance" "primary" {
  name             = "ats-primary-pg"
  database_version = "POSTGRES_15"
}
"#;
    let pf = parse_tf("infra/gcp/data.tf", src);

    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Cloud && n.name == "GCP"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::DataSet && n.name == "ats_analytics"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Table && n.name == "candidate_events"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Topic && n.name == "ats-ingest-topic"));

    let sql = pf
        .nodes
        .iter()
        .find(|n| n.kind == NodeKind::Database && n.name == "ats-primary-pg")
        .expect("CloudSQL Database node");
    assert_eq!(sql.prop("engine"), Some(&json!("postgres")));

    // Intra-file dependency: bigquery_table -> bigquery_dataset
    assert!(pf.edges.iter().any(|e| {
        e.kind == RelationshipKind::DependsOn
            && e.from_id.contains("google_bigquery_table.events")
            && e.to_id.contains("google_bigquery_dataset.analytics")
    }));

    // Cross-file data source reference
    assert!(pf.unresolved_refs.iter().any(|r| {
        r.kind == RelationshipKind::DependsOn
            && r.target_name == "data.google_project.current"
    }));
}

#[test]
fn cloudflare_workers_kv_d1_queues_and_routes() {
    let src = r#"
terraform {
  required_providers {
cloudflare = {
  source  = "cloudflare/cloudflare"
  version = "~> 4.0"
}
  }
}

provider "cloudflare" {}

resource "cloudflare_d1_database" "main" {
  name = "ats-d1"
}

resource "cloudflare_workers_kv_namespace" "cache" {
  title = "ats-kv-cache"
}

resource "cloudflare_queue" "jobs" {
  name = "ats-jobs-queue"
}

resource "cloudflare_worker_script" "api" {
  name = "ats-edge-api"
  d1_database_binding {
name        = "DB"
database_id = cloudflare_d1_database.main.id
  }
  kv_namespace_binding {
name         = "CACHE"
namespace_id = cloudflare_workers_kv_namespace.cache.id
  }
  queue_binding {
binding = "JOBS"
queue   = cloudflare_queue.jobs.name
  }
}

resource "cloudflare_worker_route" "api_route" {
  pattern     = "api.example.com/*"
  script_name = cloudflare_worker_script.api.name
}

resource "cloudflare_worker_cron_trigger" "nightly" {
  script_name = cloudflare_worker_script.api.name
  schedules   = ["0 3 * * *"]
}
"#;
    let pf = parse_tf("infra/cloudflare/workers.tf", src);

    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Cloud && n.name == "Cloudflare"));
    assert!(pf
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Package && n.name == "cloudflare/cloudflare"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Database && n.name == "ats-d1"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Database && n.name == "ats-kv-cache"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Topic && n.name == "ats-jobs-queue"));
    assert!(pf
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::CloudResource && n.name == "cloudflare_worker_script.api"));
    assert!(pf
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Endpoint && n.name == "api.example.com/*"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Job));

    // Worker depends on D1, KV, and Queue
    assert!(pf.edges.iter().any(|e| {
        e.kind == RelationshipKind::DependsOn
            && e.from_id.contains("cloudflare_worker_script.api")
            && e.to_id.contains("cloudflare_d1_database.main")
    }));
    assert!(pf.edges.iter().any(|e| {
        e.kind == RelationshipKind::DependsOn
            && e.from_id.contains("cloudflare_worker_script.api")
            && e.to_id.contains("cloudflare_workers_kv_namespace.cache")
    }));
    assert!(pf.edges.iter().any(|e| {
        e.kind == RelationshipKind::DependsOn
            && e.from_id.contains("cloudflare_worker_script.api")
            && e.to_id.contains("cloudflare_queue.jobs")
    }));
}

#[test]
fn azure_and_kubernetes_hcl_blocks_and_heredoc_interpolations() {
    let src = r#"
provider "azurerm" {}
provider "kubernetes" {}

resource "azurerm_postgresql_flexible_server" "pg" {
  name = "billing-pg"
}

resource "azurerm_servicebus_queue" "invoices" {
  name = "invoice-queue"
}

resource "kubernetes_ingress_v1" "web" {
  metadata {
name = "web-ingress"
  }
}

resource "kubernetes_cron_job_v1" "cleanup" {
  metadata {
name = "nightly-cleanup"
  }
}

locals {
  policy_doc = <<-EOF
{
  "queue": "${azurerm_servicebus_queue.invoices.name}",
  "hosts": [%{ for h in var.allowed_hosts ~}"${h}"%{ endfor ~}]
}
  EOF
}
"#;
    let pf = parse_tf("infra/k8s/main.tf", src);

    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Cloud && n.name == "Azure"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Cloud && n.name == "kubernetes"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Database && n.name == "billing-pg"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Topic && n.name == "invoice-queue"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Job));

    // Heredoc interpolation extracts azurerm_servicebus_queue.invoices and var.allowed_hosts
    assert!(pf.edges.iter().any(|e| {
        e.kind == RelationshipKind::DependsOn
            && e.from_id.contains("local.policy_doc")
            && e.to_id.contains("azurerm_servicebus_queue.invoices")
    }));
    assert!(pf.unresolved_refs.iter().any(|r| {
        r.kind == RelationshipKind::References && r.target_name == "var.allowed_hosts"
    }));
}

#[test]
fn terragrunt_and_tfvars_and_lockfile_handling() {
    let tg = r#"
include "root" {
  path = find_in_parent_folders()
}

dependency "vpc" {
  config_path = "../vpc"
}

inputs = {
  vpc_id = dependency.vpc.outputs.vpc_id
  env    = var.env
}
"#;
    let pf = parse_tf("live/prod/terragrunt.hcl", tg);
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "include.root"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "dependency.vpc"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Member && n.name == "inputs.vpc_id"));
    assert!(pf.edges.iter().any(|e| {
        e.kind == RelationshipKind::DependsOn
            && e.from_id.contains("inputs.vpc_id")
            && e.to_id.contains("dependency.vpc")
    }));

    let tfvars = parse_tf("env/prod.tfvars", "region = \"eu-west-1\"\n");
    assert!(tfvars
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::Configures && r.target_name == "var.region"));

    let lock = parse_tf(".terraform.lock.hcl", "provider \"registry.terraform.io/hashicorp/aws\" {}");
    assert_eq!(lock.nodes.len(), 1); // File node only
}
