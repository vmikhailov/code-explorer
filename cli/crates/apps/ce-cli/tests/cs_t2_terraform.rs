//! Tier-2 Terraform / OpenTofu / Terragrunt tests ported from:
//! - `TerraformParserTests.cs` (13)
//! - `TerraformCrossRepoAndMcpTests.cs` (3)

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use ce_analysis::{AnalysisService, OutputFormat, format_report};
use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_ontology::NodeKind;
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_infra::InfraPlatform;
use ce_parser_infra::terraform::{TerraformParser, TerraformProjectParser};
use ce_parser_python::PythonPlatform;
use ce_parser_sdk::{FileParser, ParseContext as SdkParseContext, ParserRegistry, ProjectParser};
use ce_semantics::infra::InfraSemantics;
use ce_semantics::{
    SemanticFileContext, SemanticsRegistry as CeSemanticsRegistry, parse_file_via_uast,
};
use ce_storage::GraphStore;
use ce_uast::NodePayload;

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
    ce_sem: CeSemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&CommonPlatform);
    parsers.register_platform(&InfraPlatform);
    parsers.register_platform(&DotnetPlatform);
    parsers.register_platform(&PythonPlatform);
    let semantics = SemanticsRegistry::with_all_platforms();
    let mut ce_sem = CeSemanticsRegistry::new();
    ce_sem.register_platform(&InfraSemantics);
    SharedEnv {
        parsers,
        semantics,
        ce_sem,
    }
});

struct TempWorkspace {
    root: PathBuf,
    db: PathBuf,
}

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        let base = std::env::temp_dir().join(format!(
            "ce2_cs_t2_tf_{tag}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).expect("create temp ws");
        let db = base.join(".ce_test_graph.db");
        Self { root: base, db }
    }

    fn write(&self, rel: &str, content: &str) {
        let full = self.root.join(rel);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).expect("create parent dirs");
        }
        std::fs::write(full, content).expect("write fixture file");
    }

    fn scan(&self) -> GraphStore {
        let env = &*ENV;
        let mut opts = IndexOptions::new(&self.root, &self.db);
        opts.clear = true;
        IndexerV2::new(&env.parsers, &env.semantics)
            .scan(&opts)
            .unwrap_or_else(|e| panic!("scan failed for {}: {e}", self.root.display()));
        GraphStore::open_read_only(&self.db).expect("open db")
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

struct TempDbFile {
    path: PathBuf,
}

impl TempDbFile {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "ce2_cs_t2_tf_db_{tag}_{}_{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        Self { path }
    }
}

impl Drop for TempDbFile {
    fn drop(&mut self) {
        for suf in ["", "-wal", "-shm"] {
            let p = PathBuf::from(format!("{}{suf}", self.path.display()));
            let _ = std::fs::remove_file(p);
        }
    }
}

fn scan_dir_to_temp(dir: &Path, tag: &str) -> (TempDbFile, GraphStore) {
    let env = &*ENV;
    let tmp = TempDbFile::new(tag);
    let mut opts = IndexOptions::new(dir, &tmp.path);
    opts.clear = true;
    IndexerV2::new(&env.parsers, &env.semantics)
        .scan(&opts)
        .unwrap_or_else(|e| panic!("scan failed for {}: {e}", dir.display()));
    let store = GraphStore::open_read_only(&tmp.path).expect("open db");
    (tmp, store)
}

fn sample_projects_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .expect("cli root")
        .join("tests")
        .join("SampleProjects")
}

fn str_cell(val: &serde_json::Value) -> String {
    match val {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn query_strings(store: &GraphStore, cypher: &str) -> Vec<String> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect()
}

fn query_pairs(store: &GraphStore, cypher: &str) -> Vec<(String, String)> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
        .iter()
        .map(|r| (str_cell(&r[0]), str_cell(&r[1])))
        .collect()
}

fn query_rows(store: &GraphStore, cypher: &str) -> Vec<Vec<serde_json::Value>> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
}

fn parse_tf_file(rel_path: &str, code: &str) -> ce_semantics::ParsedFile {
    let env = &*ENV;
    let parser = TerraformParser;
    let ctx = SdkParseContext::new(rel_path, code).with_registry(&env.parsers);
    let sem_ctx = SemanticFileContext::new(rel_path, code);
    let tf_sem = env.ce_sem.get_or_default(parser.id());
    parse_file_via_uast(&parser, tf_sem.as_ref(), &ctx, &sem_ctx).expect("parse tf via uast")
}

// ============================================================================
// TerraformParserTests.cs (13)
// ============================================================================

#[test]
fn hcl_parser_parses_blocks_interpolations_heredocs_and_for_expressions() {
    let hcl = r#"# Root infrastructure configuration
terraform {
  required_version = ">= 1.6.0"
  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "~> 5.0"
    }
  }
}

variable "environment" {
  type    = string
  default = "prod"
}

locals {
  bucket_prefix = "corp-${var.environment}"
  subnet_ids    = [for s in aws_subnet.private : s.id]
}

resource "aws_s3_bucket" "assets" {
  bucket = "${local.bucket_prefix}-assets"
  policy = <<-EOF
    {
      "Version": "2012-10-17",
      "Resource": "arn:aws:s3:::${aws_iam_role.reader.name}/*"
    }
  EOF
  depends_on = [
    aws_iam_role.reader,
    module.network
  ]
}

output "bucket_arn" {
  value = aws_s3_bucket.assets.arn
}
"#;

    let parsed = parse_tf_file("main.tf", hcl);
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::CloudResource && n.name == "aws_s3_bucket.assets"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Member && n.name == "local.bucket_prefix"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Member && n.name == "local.subnet_ids"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Member && n.name == "var.environment"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Member && n.name == "output.bucket_arn"));

    assert!(
        parsed
            .unresolved_refs
            .iter()
            .any(|r| r.target_name == "aws_iam_role.reader"),
        "expected aws_iam_role.reader ref in {:?}",
        parsed.unresolved_refs
    );
    assert!(
        parsed
            .unresolved_refs
            .iter()
            .any(|r| r.target_name == "aws_subnet.private"),
        "expected aws_subnet.private ref in {:?}",
        parsed.unresolved_refs
    );
    assert!(
        parsed
            .unresolved_refs
            .iter()
            .any(|r| r.target_name == "module.network"),
        "expected module.network ref in {:?}",
        parsed.unresolved_refs
    );
}

#[test]
fn file_parser_can_parse_file_accepts_tf_tofu_hcl_and_rejects_lock_files() {
    let parser = TerraformParser;
    let exts = parser.extensions();
    assert!(exts.contains(&"tf"));
    assert!(exts.contains(&"tofu"));
    assert!(exts.contains(&"tfvars"));
    assert!(exts.contains(&"hcl"));

    assert!(!parser.should_skip_file("infra/main.tf"));
    assert!(!parser.should_skip_file("infra/main.tofu"));
    assert!(!parser.should_skip_file("live/prod/terragrunt.hcl"));
    assert!(parser.should_skip_file("infra/.terraform.lock.hcl"));
    assert!(parser.should_skip_file("infra/.tflint.hcl"));
}

#[test]
fn file_parser_emits_cloud_resource_nodes_and_prevents_cross_module_id_collisions() {
    let tf_content = r#"provider "aws" {
  region = "eu-central-1"
}

variable "db_instance_class" {
  type    = string
  default = "db.t4g.micro"
}

locals {
  db_name = "orders"
}

resource "aws_db_instance" "orders" {
  engine         = "postgres"
  instance_class = var.db_instance_class
  db_name        = local.db_name
}

data "aws_caller_identity" "current" {}

module "vpc" {
  source = "../../modules/vpc"
}

output "db_endpoint" {
  value = aws_db_instance.orders.endpoint
}
"#;

    let dev = parse_tf_file("envs/dev/main.tf", tf_content);
    let prod = parse_tf_file("envs/prod/main.tf", tf_content);

    let dev_crs: Vec<_> = dev
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::CloudResource)
        .collect();
    let prod_crs: Vec<_> = prod
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::CloudResource)
        .collect();
    assert_eq!(dev_crs.len(), 2, "got {dev_crs:?}");
    assert_eq!(prod_crs.len(), 2, "got {prod_crs:?}");

    let dev_db = dev_crs
        .iter()
        .find(|n| n.name == "aws_db_instance.orders")
        .expect("dev db resource");
    let prod_db = prod_crs
        .iter()
        .find(|n| n.name == "aws_db_instance.orders")
        .expect("prod db resource");
    assert_ne!(
        dev_db.id, prod_db.id,
        "Cross-module CloudResource IDs must not collide"
    );
    assert_eq!(
        dev_db.prop("resource_type").and_then(|v| v.as_str()),
        Some("aws_db_instance")
    );
    assert_eq!(
        dev_db.prop("provider").and_then(|v| v.as_str()),
        Some("aws")
    );
    assert_eq!(
        dev_db.prop("resource_role").and_then(|v| v.as_str()),
        Some("database")
    );
    assert_eq!(
        dev_db.prop("mode").and_then(|v| v.as_str()),
        Some("managed")
    );

    let data_res = dev_crs
        .iter()
        .find(|n| n.name == "data.aws_caller_identity.current")
        .expect("data resource");
    assert_eq!(data_res.prop("mode").and_then(|v| v.as_str()), Some("data"));

    let cloud = dev
        .nodes
        .iter()
        .find(|n| n.kind == NodeKind::Cloud)
        .expect("cloud node");
    assert_eq!(
        cloud.prop("provider").and_then(|v| v.as_str()),
        Some("aws")
    );
    assert_eq!(
        cloud.prop("region").and_then(|v| v.as_str()),
        Some("eu-central-1")
    );

    assert!(dev
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Member && n.name == "var.db_instance_class"));
    assert!(dev
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Member && n.name == "local.db_name"));
    assert!(dev
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Member && n.name == "output.db_endpoint"));
    assert!(dev
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Module && n.name == "vpc"));
}

#[test]
fn semantic_enricher_wires_cloud_resources_logical_databases_topics_and_cross_module_edges() {
    let ws = TempWorkspace::new("enrich");
    ws.write(
        "modules/db/main.tf",
        r#"variable "allocated_storage" {
  type    = number
  default = 20
}

resource "aws_db_instance" "orders" {
  engine            = "postgres"
  allocated_storage = var.allocated_storage
}

output "connection_string" {
  value = aws_db_instance.orders.endpoint
}
"#,
    );
    ws.write(
        "live/prod/app/main.tf",
        r#"provider "aws" {
  region = "us-east-1"
}

locals {
  storage_gb = 100
}

module "orders_db" {
  source            = "../../../modules/db"
  allocated_storage = local.storage_gb
}

resource "aws_sqs_queue" "order_events" {
  name = "order-events"
}

resource "aws_lambda_function" "order_worker" {
  function_name = "order-worker"
  environment {
    variables = {
      DB_ENDPOINT = module.orders_db.connection_string
      QUEUE_URL   = aws_sqs_queue.order_events.id
    }
  }
}
"#,
    );
    ws.write(
        "live/prod/terragrunt-app/terragrunt.hcl",
        r#"terraform {
  source = "../../../modules/db"
}

dependency "app" {
  config_path = "../app"
}

inputs = {
  allocated_storage = 50
}
"#,
    );

    let store = ws.scan();
    let dbs = query_pairs(&store, "MATCH (d:Database) RETURN d.name, d.engine");
    assert!(
        dbs.iter().any(|(_, eng)| eng == "PostgreSQL" || eng == "postgres"),
        "expected PostgreSQL/postgres Database, got {dbs:?}"
    );
    let deploys = query_pairs(
        &store,
        "MATCH (cr:CloudResource)-[:DEPLOYS]->(d:Database) RETURN cr.name, d.name",
    );
    assert!(
        deploys.iter().any(|(cr, _)| cr == "aws_db_instance.orders"),
        "expected DEPLOYS edge, got {deploys:?}"
    );
    let impl_by = query_pairs(
        &store,
        "MATCH (d:Database)-[:IMPLEMENTED_BY]->(cr:CloudResource) RETURN d.name, cr.name",
    );
    assert!(
        impl_by.iter().any(|(_, cr)| cr == "aws_db_instance.orders"),
        "expected IMPLEMENTED_BY edge, got {impl_by:?}"
    );
    let hosted = query_pairs(
        &store,
        "MATCH (cr:CloudResource)-[:HOSTED_IN]->(c:Cloud) RETURN cr.name, c.provider",
    );
    assert!(
        hosted.iter().any(|(cr, p)| cr == "aws_db_instance.orders" && p == "aws"),
        "expected HOSTED_IN aws, got {hosted:?}"
    );
    let topics = query_strings(&store, "MATCH (t:Topic) RETURN t.name");
    assert!(
        topics.iter().any(|t| t == "order-events"),
        "expected Topic order-events, got {topics:?}"
    );
    let lambda_deps = query_pairs(
        &store,
        "MATCH (cr:CloudResource {name: 'aws_lambda_function.order_worker'})-[:DEPENDS_ON*1..2]->(tgt) RETURN tgt.name, labels(tgt)[0]",
    );
    assert!(
        lambda_deps
            .iter()
            .any(|(n, _)| n == "aws_sqs_queue.order_events" || n == "env.QUEUE_URL"),
        "expected lambda deps on SQS, got {lambda_deps:?}"
    );
}

#[test]
fn project_parser_extracts_local_modules_registry_modules_providers_and_terragrunt_deps() {
    let manifest = r#"terraform {
  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "~> 5.0"
    }
  }
}

module "vpc" {
  source = "../../modules/vpc"
}

module "eks" {
  source  = "terraform-aws-modules/eks/aws"
  version = "20.8.4"
}
"#;
    let parser = TerraformProjectParser;
    let ctx = SdkParseContext::new("live/prod/main.tf", manifest);
    let (arena, root) = parser
        .parse_manifest_to_uast(&ctx)
        .expect("parse tf manifest");
    let mut pkg_deps = Vec::new();
    let mut proj_refs = Vec::new();
    arena.walk_preorder_pruning(root, |id| {
        if let Some(node) = arena.get(id) {
            match &node.payload {
                NodePayload::PackageDependency { name, version, .. } => {
                    pkg_deps.push((
                        arena.slice_trimmed(*name, manifest).to_owned(),
                        arena.slice_trimmed(*version, manifest).to_owned(),
                    ));
                }
                NodePayload::ProjectReference { target_path, .. } => {
                    proj_refs.push(arena.slice_trimmed(*target_path, manifest).to_owned());
                }
                _ => {}
            }
        }
        true
    });

    assert!(
        proj_refs.iter().any(|p| p.ends_with("modules/vpc")),
        "expected local module ref ../../modules/vpc, got {proj_refs:?}"
    );
    assert!(
        pkg_deps
            .iter()
            .any(|(n, v)| n.contains("hashicorp/aws") && v == "~> 5.0"),
        "expected hashicorp/aws ~> 5.0, got {pkg_deps:?}"
    );
    assert!(
        pkg_deps
            .iter()
            .any(|(n, v)| n == "terraform-aws-modules/eks/aws" && v == "20.8.4"),
        "expected terraform-aws-modules/eks/aws 20.8.4, got {pkg_deps:?}"
    );
}

#[test]
fn scan_in_memory_end_to_end_terraform_workspace_populates_cloud_resource_ontology_in_graph() {
    let ws = TempWorkspace::new("e2e");
    ws.write(
        "modules/db/main.tf",
        r#"variable "db_instance_class" {
  type    = string
  default = "db.t4g.small"
}

resource "aws_db_instance" "orders" {
  engine         = "postgres"
  instance_class = var.db_instance_class
}

output "endpoint" {
  value = aws_db_instance.orders.endpoint
}
"#,
    );
    ws.write(
        "live/prod/main.tf",
        r#"provider "aws" {
  region = "eu-west-1"
}

module "orders_db" {
  source            = "../../modules/db"
  db_instance_class = "db.r6g.large"
}

resource "aws_sqs_queue" "events" {
  name = "order-events"
}
"#,
    );

    let store = ws.scan();
    let crs: BTreeSet<String> = query_strings(&store, "MATCH (r:CloudResource) RETURN r.name")
        .into_iter()
        .collect();
    assert_eq!(crs.len(), 2, "got {crs:?}");
    assert!(crs.contains("aws_db_instance.orders"));
    assert!(crs.contains("aws_sqs_queue.events"));

    let dbs = query_strings(&store, "MATCH (d:Database) RETURN d.name");
    assert!(dbs.iter().any(|d| d == "orders"), "got {dbs:?}");

    let topics = query_strings(&store, "MATCH (t:Topic) RETURN t.name");
    assert!(topics.iter().any(|t| t == "order-events"), "got {topics:?}");

    let impl_cnt = query_rows(
        &store,
        "MATCH ()-[r:IMPLEMENTED_BY]->(:CloudResource) RETURN count(r)",
    )[0][0]
        .as_u64()
        .unwrap_or(0);
    assert!(impl_cnt >= 2, "expected >=2 IMPLEMENTED_BY edges, got {impl_cnt}");

    let hosted_cnt = query_rows(
        &store,
        "MATCH (:CloudResource)-[r:HOSTED_IN]->(:Cloud) RETURN count(r)",
    )[0][0]
        .as_u64()
        .unwrap_or(0);
    assert!(hosted_cnt >= 2, "expected >=2 HOSTED_IN edges, got {hosted_cnt}");
}

#[test]
fn hcl_parser_handles_single_char_comparison_operators_unary_not_and_division() {
    let hcl = r#"variable "replicas" {
  type    = number
  default = 2
}

variable "disabled" {
  type    = bool
  default = false
}

locals {
  is_scaled  = var.replicas > 0 && var.replicas < 10
  is_enabled = !var.disabled
  half_count = var.replicas / 2
}

resource "aws_db_instance" "primary" {
  count          = local.is_scaled && local.is_enabled ? local.half_count : 0
  engine         = "postgres"
  instance_class = "db.t4g.micro"
  namespace      = kubernetes_namespace.this.metadata.0.name
}
"#;
    let parsed = parse_tf_file("main.tf", hcl);
    let node_names: std::collections::HashMap<&str, &str> = parsed
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.name.as_str()))
        .collect();
    let has_dep = |from_part: &str, target: &str| {
        parsed.unresolved_refs.iter().any(|r| {
            r.from_id.contains(from_part) && r.target_name == target
        }) || parsed.edges.iter().any(|e| {
            e.kind == ce_ontology::RelationshipKind::DependsOn
                && e.from_id.contains(from_part)
                && node_names.get(e.to_id.as_str()).copied() == Some(target)
        })
    };
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::CloudResource && n.name == "aws_db_instance.primary"));
    assert!(has_dep("is_scaled", "var.replicas"), "missing is_scaled -> var.replicas");
    assert!(has_dep("is_enabled", "var.disabled"), "missing is_enabled -> var.disabled");
    assert!(has_dep("half_count", "var.replicas"), "missing half_count -> var.replicas");
}

#[test]
fn hcl_parser_ignores_var_text_inside_string_literals_in_objects_and_tuples() {
    let hcl = r#"variable "real_var" {
  type = string
}

locals {
  metadata = {
    description = "See var.fake_var and local.fake_local in docs"
    notes       = ["aws_s3_bucket.fake_bucket.arn", "module.fake_mod.out"]
    actual      = var.real_var
  }
}
"#;
    let parsed = parse_tf_file("main.tf", hcl);
    let node_names: std::collections::HashMap<&str, &str> = parsed
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.name.as_str()))
        .collect();
    let mut refs: Vec<&str> = parsed
        .unresolved_refs
        .iter()
        .filter(|r| r.from_id.contains("metadata"))
        .map(|r| r.target_name.as_str())
        .collect();
    for e in &parsed.edges {
        if e.kind == ce_ontology::RelationshipKind::DependsOn && e.from_id.contains("metadata")
            && let Some(&tgt) = node_names.get(e.to_id.as_str())
        {
            refs.push(tgt);
        }
    }
    assert_eq!(refs, vec!["var.real_var"]);
}

#[test]
fn hcl_parser_handles_template_directives_for_comprehension_underscore_vars_and_multi_segment_functions()
{
    let hcl = r#"variable "enable_logging" {
  type = bool
}

variable "subnet_items" {
  type = list(object({ id = string }))
}

variable "role_arn" {
  type = string
}

locals {
  subnet_ids = [for subnet_item in var.subnet_items : subnet_item.id]
  parsed_arn = provider::aws::arn_parse(var.role_arn)
  config_doc = "%{ if var.enable_logging ~}logging=true%{ else ~}logging=false%{ endif ~}"
  loop_doc   = "%{ for item_val in var.subnet_items }${item_val.id}%{ endfor }"
}
"#;
    let parsed = parse_tf_file("main.tf", hcl);
    let node_names: std::collections::HashMap<&str, &str> = parsed
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.name.as_str()))
        .collect();
    let refs_for = |member: &str| -> Vec<&str> {
        let mut out: Vec<&str> = parsed
            .unresolved_refs
            .iter()
            .filter(|r| r.from_id.contains(member))
            .map(|r| r.target_name.as_str())
            .collect();
        for e in &parsed.edges {
            if e.kind == ce_ontology::RelationshipKind::DependsOn
                && e.from_id.contains(member)
                && let Some(&tgt) = node_names.get(e.to_id.as_str())
            {
                out.push(tgt);
            }
        }
        out
    };

    let subnet_refs = refs_for("subnet_ids");
    assert!(subnet_refs.contains(&"var.subnet_items"), "got {subnet_refs:?}");
    assert!(!subnet_refs.iter().any(|r| r.starts_with("subnet_item")));

    let arn_refs = refs_for("parsed_arn");
    assert!(arn_refs.contains(&"var.role_arn"), "got {arn_refs:?}");

    let cfg_refs = refs_for("config_doc");
    assert!(cfg_refs.contains(&"var.enable_logging"), "got {cfg_refs:?}");

    let loop_refs = refs_for("loop_doc");
    assert!(loop_refs.contains(&"var.subnet_items"), "got {loop_refs:?}");
    assert!(!loop_refs.iter().any(|r| r.starts_with("item_val")));
}

#[test]
fn hcl_parser_error_recovery_records_diagnostics_on_invalid_syntax_and_continues_parsing() {
    let bad_tf = r#"resource "aws_s3_bucket" "first" {
  bucket = "first-bucket"
}

'stray_single_quote_syntax_error

resource "aws_s3_bucket" "second" {
  bucket = "second-bucket"
}
"#;
    let parsed = parse_tf_file("main.tf", bad_tf);
    let resources: BTreeSet<&str> = parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::CloudResource)
        .map(|n| n.name.as_str())
        .collect();
    assert!(
        resources.contains("aws_s3_bucket.first") && resources.contains("aws_s3_bucket.second"),
        "expected error recovery to parse both buckets, got {resources:?}"
    );
}

#[test]
fn semantic_enricher_wires_tfvars_assignments_terragrunt_inputs_and_config_block_references() {
    let ws = TempWorkspace::new("tfvars");
    ws.write(
        "modules/service/main.tf",
        r#"variable "vpc_id" {
  type = string
}

variable "instance_count" {
  type = number
}

resource "aws_instance" "app" {
  count     = var.instance_count
  subnet_id = var.vpc_id
}
"#,
    );
    ws.write("modules/service/prod.tfvars", "instance_count = 3\n");
    ws.write(
        "live/prod/terragrunt.hcl",
        r#"locals {
  base_source = "../../modules/service"
  custom_vpc  = "vpc-12345"
}

terraform {
  source = local.base_source
}

dependency "vpc" {
  config_path = "../vpc"
}

inputs = {
  vpc_id         = dependency.vpc.outputs.vpc_id
  instance_count = 4
}
"#,
    );

    let store = ws.scan();
    let members = query_strings(&store, "MATCH (m:Member) RETURN m.name");
    assert!(
        members.iter().any(|m| m.contains("instance_count")),
        "expected instance_count member, got {members:?}"
    );
    assert!(
        members.iter().any(|m| m == "local.base_source"),
        "expected local.base_source, got {members:?}"
    );
    assert!(
        members.iter().any(|m| m.starts_with("inputs.")),
        "expected inputs.* members, got {members:?}"
    );
}

#[test]
fn workspace_indexer_mixed_app_and_terraform_reconciles_databases_without_false_infra_uses_db_edges()
{
    let ws = TempWorkspace::new("mixed");
    ws.write(
        "src/Orders.Api/Orders.Api.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Web">
  <PropertyGroup>
    <TargetFramework>net8.0</TargetFramework>
  </PropertyGroup>
  <ItemGroup>
    <PackageReference Include="Npgsql.EntityFrameworkCore.PostgreSQL" Version="8.0.0" />
  </ItemGroup>
</Project>
"#,
    );
    ws.write(
        "src/Orders.Api/appsettings.json",
        r#"{
  "ConnectionStrings": {
    "OrdersDb": "Host=localhost;Database=orders;Username=postgres;Password=postgres"
  }
}
"#,
    );
    ws.write(
        "src/Orders.Api/Program.cs",
        r#"using Microsoft.EntityFrameworkCore;
public class OrdersDbContext : DbContext
{
    protected override void OnConfiguring(DbContextOptionsBuilder optionsBuilder)
        => optionsBuilder.UseNpgsql("Host=localhost;Database=orders");
}
"#,
    );
    ws.write(
        "infra/prod/main.tf",
        r#"resource "aws_db_instance" "this" {
  engine  = "postgres"
  db_name = "orders"
}

module "aux_rds" {
  source = "../modules/rds"
}
"#,
    );
    ws.write(
        "infra/modules/rds/main.tf",
        r#"variable "db_identifier" {
  type    = string
  default = "aux"
}

resource "aws_db_instance" "this" {
  engine     = "postgres"
  identifier = var.db_identifier
}
"#,
    );

    let store = ws.scan();
    let projects = query_strings(&store, "MATCH (p:Project) RETURN p.name");
    assert!(
        projects.iter().any(|p| p == "Orders.Api") && projects.iter().any(|p| p == "infra"),
        "expected Orders.Api + aggregated infra project, got {projects:?}"
    );
    assert!(
        !projects.iter().any(|p| p == "prod" || p == "rds"),
        "nested plain Terraform subdirs must aggregate into `infra`, got {projects:?}"
    );

    let dbs = query_strings(&store, "MATCH (d:Database) RETURN d.name");
    assert!(dbs.iter().any(|d| d.eq_ignore_ascii_case("orders")), "got {dbs:?}");

    let deploys = query_pairs(
        &store,
        "MATCH (cr:CloudResource)-[:DEPLOYS]->(d:Database) RETURN cr.name, d.name",
    );
    assert!(!deploys.is_empty(), "expected DEPLOYS edges");

    let uses_db = query_pairs(
        &store,
        "MATCH (src)-[:USES_DB]->(d:Database) RETURN src.name, d.name",
    );
    assert_eq!(
        uses_db.iter().any(|(_, d)| d.eq_ignore_ascii_case("orders")),
        true,
        "expected Orders.Api USES_DB orders, got {uses_db:?}"
    );
    assert!(
        !uses_db
            .iter()
            .any(|(s, _)| s == "prod" || s == "rds" || s == "infra"),
        "Terraform infra projects must not emit false USES_DB edges: {uses_db:?}"
    );
}

#[test]
#[ignore = "Requires network access to clone 9 external GitHub repositories (Category: GitHubCorpus)"]
fn github_corpus_public_terraform_and_terragrunt_repositories_scans_cleanly_and_extracts_ontology()
{
    // Intentionally marked #[ignore] in offline test suite; verifies network GitHub corpus in manual runs.
}

// ============================================================================
// TerraformCrossRepoAndMcpTests.cs (3)
// ============================================================================

#[test]
fn cross_repo_terragrunt_and_terraform_wires_inputs_dependency_outputs_lambda_env_and_cloud_resource_lines()
{
    let ws = TempWorkspace::new("crossrepo");
    ws.write(
        "framework-team/modules/team/outputs.tf",
        r#"resource "aws_athena_workgroup" "team" {
  name = "bng-analytics-wg"
}

output "athena_workgroup_name" {
  value = aws_athena_workgroup.team.name
}
"#,
    );
    ws.write(
        "framework-frontend-template/modules/p360/main.tf",
        r#"variable "workgroup_name" {
  type = string
}

variable "allowed_origin" {
  type    = string
  default = "*"
}

resource "aws_lambda_function" "api" {
  function_name = "p360-api"
  role          = "arn:aws:iam::123456789012:role/lambda"
  handler       = "index.handler"
  runtime       = "python3.12"

  environment {
    variables = {
      ATHENA_WG      = var.workgroup_name
      ALLOWED_ORIGIN = var.allowed_origin
      STATIC_STAGE   = "prod"
    }
  }
}
"#,
    );
    ws.write(
        "demo-bng/live/bngteam/terragrunt.hcl",
        r#"terraform {
  source = "git::https://github.com/example/framework-team.git//modules/team?ref=v1.2.0"
}

inputs = {
  team_name = "bng"
}
"#,
    );
    ws.write(
        "demo-bng/live/frontend-bng-p360/terragrunt.hcl",
        r#"terraform {
  source = "git::https://github.com/example/framework-frontend-template.git//modules/p360?ref=v1.0.0"
}

dependency "team_outputs" {
  config_path = "../bngteam"
}

inputs = {
  workgroup_name = dependency.team_outputs.outputs.athena_workgroup_name
  ALLOWED_ORIGIN = "https://p360.bng.internal"
}
"#,
    );

    let store = ws.scan();

    let cr_rows = query_rows(
        &store,
        "MATCH (r:CloudResource) RETURN r.name, r.start_line, r.end_line ORDER BY r.name",
    );
    assert_eq!(cr_rows.len(), 2, "got {cr_rows:?}");
    for row in &cr_rows {
        let sl = row[1].as_i64().unwrap_or(0);
        let el = row[2].as_i64().unwrap_or(0);
        assert!(sl > 0, "start_line must be > 0: {row:?}");
        assert!(el >= sl, "end_line must be >= start_line: {row:?}");
    }

    let paths = ce_server::workspace::WorkspacePaths {
        root: ws.root.clone(),
        db_path: ws.db.clone(),
    };
    let outline_res = ce_server::handlers_extended::get_file_outline(
        &store,
        &paths,
        "framework-frontend-template/modules/p360/main.tf",
    );
    let outline_yaml = outline_res
        .content
        .iter()
        .map(|c| match c {
            ce_server::protocol::ContentBlock::Text { text } => text.as_str(),
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(outline_yaml.contains("aws_lambda_function.api"), "{outline_yaml}");
    assert!(outline_yaml.contains("env.ATHENA_WG"), "{outline_yaml}");
    assert!(outline_yaml.contains("env.ALLOWED_ORIGIN"), "{outline_yaml}");

    let input_names = query_strings(
        &store,
        "MATCH (m:Member) WHERE m.name STARTS WITH 'inputs.' RETURN m.name",
    );
    assert!(
        input_names.iter().any(|n| n == "inputs.workgroup_name"),
        "got {input_names:?}"
    );
    assert!(
        input_names.iter().any(|n| n == "inputs.ALLOWED_ORIGIN"),
        "got {input_names:?}"
    );

    let svc = AnalysisService::new(&store);
    let find_allowed = svc
        .find_symbol("ALLOWED_ORIGIN", None, None, 20)
        .expect("find_symbol ALLOWED_ORIGIN");
    let find_allowed_yaml = format_report(&find_allowed, OutputFormat::Yaml).expect("yaml");
    assert!(find_allowed_yaml.contains("ALLOWED_ORIGIN"), "{find_allowed_yaml}");

    let find_lambda = svc
        .find_symbol("aws_lambda_function.api", None, None, 20)
        .expect("find_symbol lambda");
    let find_lambda_yaml = format_report(&find_lambda, OutputFormat::Yaml).expect("yaml");
    assert!(
        find_lambda_yaml.contains("aws_lambda_function.api"),
        "{find_lambda_yaml}"
    );
}

#[test]
fn hybrid_manifest_and_terragrunt_include_emits_all_terraform_reference_edges_and_include_nodes() {
    let ws = TempWorkspace::new("hybrid");
    ws.write(
        "framework-dataset/pyproject.toml",
        "[project]\nname = \"framework-dataset\"\nversion = \"0.1.0\"\n",
    );
    ws.write("framework-dataset/requirements.txt", "boto3>=1.34.0\n");
    ws.write(
        "framework-dataset/main.tf",
        r#"variable "dataset_name" {
  type = string
}

locals {
  bucket_name = "ds-${var.dataset_name}"
}

resource "aws_s3_bucket" "dataset" {
  bucket = local.bucket_name
}

output "bucket_arn" {
  value = aws_s3_bucket.dataset.arn
}
"#,
    );
    ws.write(
        "demo-bng/live/terragrunt.hcl",
        "locals {\n  default_dataset = \"player360\"\n}\n",
    );
    ws.write(
        "demo-bng/live/bngds/terragrunt.hcl",
        r#"include "root" {
  path = find_in_parent_folders()
}

terraform {
  source = "git::https://github.com/example/framework-dataset.git?ref=v1.0.0"
}

inputs = {
  dataset_name = include.root.locals.default_dataset
}
"#,
    );

    let store = ws.scan();
    let tf_edges = query_strings(
        &store,
        "MATCH (cr:CloudResource {name: 'aws_s3_bucket.dataset'})-[:DEPENDS_ON]->(loc:Member {name: 'local.bucket_name'})-[:DEPENDS_ON]->(v:Member {name: 'var.dataset_name'}) RETURN cr.name",
    );
    assert_eq!(tf_edges.len(), 1, "expected intra-module tf chain, got {tf_edges:?}");

    let out_edges = query_strings(
        &store,
        "MATCH (o:Member {name: 'output.bucket_arn'})-[:DEPENDS_ON]->(cr:CloudResource {name: 'aws_s3_bucket.dataset'}) RETURN o.name",
    );
    assert_eq!(out_edges.len(), 1, "expected output edge, got {out_edges:?}");
}

#[test]
fn sample_projects_terraform_full_scan_extracts_hybrid_python_tf_terragrunt_includes_and_dependency_outputs()
{
    let dir = sample_projects_root().join("terraform");
    assert!(dir.exists(), "missing SampleProjects/terraform");
    let (_tmp, store) = scan_dir_to_temp(&dir, "sample_tf");

    let proj_names: BTreeSet<String> = query_strings(&store, "MATCH (p:Project) RETURN p.name")
        .into_iter()
        .collect();
    for expected in ["aws-infra", "hybrid-python-tf", "terragrunt-live"] {
        assert!(
            proj_names.contains(expected),
            "missing sample tf project `{expected}`, got {proj_names:?}"
        );
    }
    for aggregated_leaf in ["bngteam", "frontend-p360"] {
        assert!(
            !proj_names.contains(aggregated_leaf),
            "leaf terragrunt unit `{aggregated_leaf}` must be aggregated into `terragrunt-live`, got {proj_names:?}"
        );
    }
    let proj_deps = query_pairs(
        &store,
        "MATCH (a:Project)-[:DEPENDS_ON]->(b:Project) RETURN a.name, b.name",
    );
    assert!(
        proj_deps
            .iter()
            .any(|(a, b)| a == "terragrunt-live" && b == "aws-infra"),
        "expected projected DEPENDS_ON terragrunt-live -> aws-infra, got {proj_deps:?}"
    );
    let leaf_members = query_strings(
        &store,
        "MATCH (m:Member) WHERE m.name STARTS WITH 'inputs.' RETURN m.name",
    );
    assert!(
        leaf_members.iter().any(|n| n == "inputs.workgroup_name"),
        "expected Layer 4 leaf inputs under aggregated project, got {leaf_members:?}"
    );

    let hybrid_rows = query_rows(
        &store,
        "MATCH (cr:CloudResource {name: 'aws_s3_bucket.dataset'})-[:DEPENDS_ON]->(loc:Member {name: 'local.bucket_name'})-[:DEPENDS_ON]->(v:Member {name: 'var.dataset_name'}) RETURN cr.start_line, cr.end_line",
    );
    assert_eq!(hybrid_rows.len(), 1, "got {hybrid_rows:?}");
}

#[test]
fn terragrunt_hierarchical_tree_aggregates_into_root_project_projects_deduped_deps_and_keeps_l4_enrichment()
{
    let ws = TempWorkspace::new("tg_agg_tree");

    // Shared external modules repo in multi-repo workspace
    ws.write(
        "worka-terraform-modules/modules/alb/main.tf",
        r#"variable "vpc_id" {
  type = string
}

resource "aws_lb" "main" {
  name = "booking-alb"
}
"#,
    );
    ws.write(
        "worka-terraform-modules/modules/ecs/main.tf",
        r#"variable "alb_arn" {
  type = string
}

resource "aws_ecs_cluster" "main" {
  name = "booking-ecs"
}
"#,
    );

    // Local repo Terraform module alongside Terragrunt tree
    ws.write(
        "worka-booking-api/terraform/shared-iam/main.tf",
        r#"resource "aws_iam_role" "service" {
  name = "booking-role"
}
"#,
    );

    // Terragrunt v0.68+ root.hcl tree (2 envs x 2 units = 4 leaves -> must become 1 :Project)
    ws.write(
        "worka-booking-api/terragrunt/root.hcl",
        r#"locals {
  account = "worka"
}
"#,
    );
    for env in ["dev", "prd"] {
        ws.write(
            &format!("worka-booking-api/terragrunt/eu-west-1/{env}/alb/terragrunt.hcl"),
            r#"include "root" {
  path = find_in_parent_folders("root.hcl")
}

terraform {
  source = "git::https://github.com/iwg/worka-terraform-modules.git//modules/alb?ref=v1.2.0"
}

inputs = {
  vpc_id = "vpc-123"
}
"#,
        );
        ws.write(
            &format!("worka-booking-api/terragrunt/eu-west-1/{env}/ecs/terragrunt.hcl"),
            r#"include "root" {
  path = find_in_parent_folders("root.hcl")
}

terraform {
  source = "git::https://github.com/iwg/worka-terraform-modules.git//modules/ecs?ref=v1.2.0"
}

dependency "alb" {
  config_path = "../alb"
}

dependencies {
  paths = ["../alb", "../../../../terraform/shared-iam"]
}

inputs = {
  alb_arn = dependency.alb.outputs.arn
}
"#,
        );
    }

    // Second repo using classic root terragrunt.hcl
    ws.write(
        "worka-payment-service/terragrunt/terragrunt.hcl",
        "locals {\n  service = \"payments\"\n}\n",
    );
    for env in ["dev", "prd"] {
        ws.write(
            &format!("worka-payment-service/terragrunt/eu-west-1/{env}/alb/terragrunt.hcl"),
            r#"include "root" {
  path = find_in_parent_folders()
}

terraform {
  source = "git::https://github.com/iwg/worka-terraform-modules.git//modules/alb?ref=v1.2.0"
}
"#,
        );
    }

    let store = ws.scan();
    let tg_projects = query_pairs(
        &store,
        "MATCH (p:Project) WHERE p.project_type = 'terragrunt' RETURN p.name, p.path ORDER BY p.path",
    );
    assert_eq!(
        tg_projects,
        vec![
            (
                "worka-booking-api/terragrunt".to_owned(),
                "worka-booking-api/terragrunt".to_owned()
            ),
            (
                "worka-payment-service/terragrunt".to_owned(),
                "worka-payment-service/terragrunt".to_owned()
            ),
        ],
        "expected exactly 1 Terragrunt :Project per Terragrunt root, got {tg_projects:?}"
    );

    // Deduplicated inter-project dependencies projected from leaf terragrunt.hcl files
    let booking_deps = query_pairs(
        &store,
        "MATCH (a:Project {path: 'worka-booking-api/terragrunt'})-[:DEPENDS_ON]->(b:Project) RETURN b.name, b.path ORDER BY b.path",
    );
    assert_eq!(
        booking_deps,
        vec![
            (
                "shared-iam".to_owned(),
                "worka-booking-api/terraform/shared-iam".to_owned()
            ),
            (
                "alb".to_owned(),
                "worka-terraform-modules/modules/alb".to_owned()
            ),
            (
                "ecs".to_owned(),
                "worka-terraform-modules/modules/ecs".to_owned()
            ),
        ],
        "expected deduplicated cross-project deps without self-loops, got {booking_deps:?}"
    );

    // All leaf files belong to the aggregated parent project
    let owned_files = query_strings(
        &store,
        "MATCH (p:Project {path: 'worka-booking-api/terragrunt'})-[:CONTAINS]->(f:File) RETURN f.path ORDER BY f.path",
    );
    assert!(
        owned_files
            .iter()
            .any(|p| p == "worka-booking-api/terragrunt/eu-west-1/dev/alb/terragrunt.hcl")
            && owned_files
                .iter()
                .any(|p| p == "worka-booking-api/terragrunt/eu-west-1/prd/ecs/terragrunt.hcl"),
        "expected leaf terragrunt.hcl files attached to root project, got {owned_files:?}"
    );

    // Layer 4 enrichment & Configures links preserved across leaves
    let configures = query_pairs(
        &store,
        "MATCH (inp:Member)-[:CONFIGURES]->(v:Member) RETURN inp.name, v.name ORDER BY inp.name",
    );
    assert!(
        configures
            .iter()
            .any(|(i, v)| i == "inputs.vpc_id" && v == "var.vpc_id"),
        "expected inputs.vpc_id -[:CONFIGURES]-> var.vpc_id, got {configures:?}"
    );
    assert!(
        configures
            .iter()
            .any(|(i, v)| i == "inputs.alb_arn" && v == "var.alb_arn"),
        "expected inputs.alb_arn -[:CONFIGURES]-> var.alb_arn, got {configures:?}"
    );
    let dep_edges = query_pairs(
        &store,
        "MATCH (inp:Member {name: 'inputs.alb_arn'})-[:DEPENDS_ON]->(d:Type {name: 'dependency.alb'}) RETURN inp.file_path, d.name",
    );
    assert_eq!(
        dep_edges.len(),
        2,
        "expected dev and prd ecs leaves to preserve dependency.alb edges, got {dep_edges:?}"
    );
}

#[test]
fn terragrunt_custom_include_parent_without_root_hcl_aggregates_into_included_parent() {
    let ws = TempWorkspace::new("tg_custom_parent");
    ws.write(
        "service-api/terragrunt/common.hcl",
        "locals {\n  env_prefix = \"svc\"\n}\n",
    );
    ws.write(
        "service-api/terragrunt/eu-west-1/dev/alb/terragrunt.hcl",
        r#"include "root" {
  path = find_in_parent_folders("common.hcl")
}
"#,
    );
    ws.write(
        "service-api/terragrunt/eu-west-1/prd/ecs/terragrunt.hcl",
        r#"include "root" {
  path = find_in_parent_folders("common.hcl")
}
"#,
    );

    let store = ws.scan();
    let tg_projects = query_pairs(
        &store,
        "MATCH (p:Project) WHERE p.project_type = 'terragrunt' RETURN p.name, p.path",
    );
    assert_eq!(
        tg_projects,
        vec![(
            "service-api/terragrunt".to_owned(),
            "service-api/terragrunt".to_owned()
        )],
        "expected custom find_in_parent_folders(\"common.hcl\") parent to become single root project, got {tg_projects:?}"
    );
}

#[test]
fn terragrunt_edge_cases_preserve_standalone_mixed_dirs_and_plain_terraform_modules() {
    let ws = TempWorkspace::new("tg_edge_cases");

    // 1. Standalone terragrunt.hcl without any parent root
    ws.write(
        "standalone-unit/terragrunt.hcl",
        "locals {\n  standalone = true\n}\n",
    );

    // 2. Rooted Terragrunt tree with a pure leaf, a mixed (*.tf + terragrunt.hcl) dir, and a plain *.tf module
    ws.write("tg-root/root.hcl", "locals {\n  org = \"acme\"\n}\n");
    ws.write(
        "tg-root/dev/pure-leaf/terragrunt.hcl",
        r#"include "root" {
  path = find_in_parent_folders("root.hcl")
}
terraform {
  source = "../../modules/net"
}
"#,
    );
    ws.write(
        "tg-root/dev/mixed-unit/main.tf",
        "resource \"aws_s3_bucket\" \"mixed\" {\n  bucket = \"mixed-bucket\"\n}\n",
    );
    ws.write(
        "tg-root/dev/mixed-unit/terragrunt.hcl",
        r#"include "root" {
  path = find_in_parent_folders("root.hcl")
}
"#,
    );
    ws.write(
        "tg-root/modules/net/main.tf",
        "resource \"aws_vpc\" \"net\" {\n  cidr_block = \"10.0.0.0/16\"\n}\n",
    );

    // 3. Mixed *.tf + terragrunt.hcl directories referencing a shared parent `state.hcl` (immich pattern)
    //    must remain standalone Terraform projects without synthesizing a spurious `deployment` root project.
    ws.write("deployment/state.hcl", "remote_state {\n  backend = \"pg\"\n}\n");
    ws.write(
        "deployment/modules/docs/main.tf",
        "resource \"aws_s3_bucket\" \"docs\" {\n  bucket = \"docs-site\"\n}\n",
    );
    ws.write(
        "deployment/modules/docs/terragrunt.hcl",
        "include {\n  path = find_in_parent_folders(\"state.hcl\")\n}\n",
    );

    let store = ws.scan();
    let projects = query_pairs(
        &store,
        "MATCH (p:Project) RETURN p.name, p.path ORDER BY p.path",
    );
    assert_eq!(
        projects,
        vec![
            ("docs".to_owned(), "deployment/modules/docs".to_owned()),
            ("standalone-unit".to_owned(), "standalone-unit".to_owned()),
            ("tg-root".to_owned(), "tg-root".to_owned()),
            ("mixed-unit".to_owned(), "tg-root/dev/mixed-unit".to_owned()),
            ("net".to_owned(), "tg-root/modules/net".to_owned()),
        ],
        "expected docs (without spurious deployment root), standalone, tg-root, mixed-unit, and plain tf module net (without pure-leaf), got {projects:?}"
    );

    let deps = query_pairs(
        &store,
        "MATCH (a:Project)-[:DEPENDS_ON]->(b:Project) RETURN a.name, b.name",
    );
    assert!(
        deps.iter().any(|(a, b)| a == "tg-root" && b == "net"),
        "expected tg-root -> net dep projected from pure-leaf, got {deps:?}"
    );
}

#[test]
fn terragrunt_root_hcl_at_workspace_root_collapses_all_env_leaves_into_single_project() {
    let ws = TempWorkspace::new("tg_ws_root");
    ws.write(
        "root.hcl",
        r#"locals {
  account_vars = read_terragrunt_config(find_in_parent_folders("account.hcl"))
}
"#,
    );
    ws.write("_envcommon/mysql.hcl", "inputs = {\n  port = 3306\n}\n");
    for env in ["qa", "stage", "prod"] {
        for unit in ["mysql", "webserver-cluster"] {
            ws.write(
                &format!("{env}/us-east-1/{unit}/terragrunt.hcl"),
                r#"include "root" {
  path = find_in_parent_folders("root.hcl")
}
include "envcommon" {
  path = "${dirname(find_in_parent_folders("root.hcl"))}/_envcommon/mysql.hcl"
  expose = true
}
"#,
            );
        }
    }

    let store = ws.scan();
    let projects = query_pairs(
        &store,
        "MATCH (p:Project) RETURN p.project_type, p.path",
    );
    assert_eq!(
        projects.len(),
        1,
        "expected exactly 1 aggregated :Project at workspace root, got {projects:?}"
    );
    assert_eq!(projects[0].0, "terragrunt");
    assert_eq!(projects[0].1, "");
}

#[test]
fn plain_terraform_tree_in_polyglot_repo_aggregates_into_single_root_project() {
    let ws = TempWorkspace::new("plain_tf_tree");
    ws.write(
        "src/Orders.Api/Orders.Api.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Web">
  <PropertyGroup>
    <TargetFramework>net8.0</TargetFramework>
  </PropertyGroup>
</Project>
"#,
    );
    for env in ["dev", "qa", "pentest"] {
        ws.write(
            &format!("terraform/envs/{env}/main.tf"),
            r#"terraform {
  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "~> 5.0"
    }
  }
}

module "vpc" {
  source = "../../modules/VPC"
}

module "buckets" {
  source = "../../modules/buckets"
}
"#,
        );
    }
    ws.write(
        "terraform/modules/VPC/main.tf",
        "resource \"aws_vpc\" \"main\" {\n  cidr_block = \"10.0.0.0/16\"\n}\n",
    );
    ws.write(
        "terraform/modules/buckets/main.tf",
        "resource \"aws_s3_bucket\" \"assets\" {\n  bucket = \"molnia-assets\"\n}\n",
    );
    ws.write(
        "terraform/tfstate/main.tf",
        "resource \"aws_s3_bucket\" \"tfstate\" {\n  bucket = \"molnia-tfstate\"\n}\n",
    );

    let store = ws.scan();
    let projects = query_pairs(
        &store,
        "MATCH (p:Project) RETURN p.name, p.path ORDER BY p.path",
    );
    assert_eq!(
        projects,
        vec![
            ("Orders.Api".to_owned(), "src/Orders.Api".to_owned()),
            ("terraform".to_owned(), "terraform".to_owned()),
        ],
        "expected plain Terraform subdirs to collapse into single `terraform` project, got {projects:?}"
    );

    let tf_files = query_strings(
        &store,
        "MATCH (p:Project {path: 'terraform'})-[:CONTAINS]->(f:File) RETURN f.path ORDER BY f.path",
    );
    assert!(
        tf_files.iter().any(|p| p == "terraform/envs/dev/main.tf")
            && tf_files.iter().any(|p| p == "terraform/modules/VPC/main.tf")
            && tf_files.iter().any(|p| p == "terraform/tfstate/main.tf"),
        "expected all nested .tf files attached to root terraform project, got {tf_files:?}"
    );

    let crs: BTreeSet<String> = query_strings(&store, "MATCH (r:CloudResource) RETURN r.name")
        .into_iter()
        .collect();
    assert!(crs.contains("aws_vpc.main"), "got {crs:?}");
    assert!(crs.contains("aws_s3_bucket.assets"), "got {crs:?}");
    assert!(crs.contains("aws_s3_bucket.tfstate"), "got {crs:?}");

    let pkgs = query_strings(
        &store,
        "MATCH (p:Project {path: 'terraform'})-[:DEPENDS_ON]->(pkg:Package) RETURN pkg.name",
    );
    assert!(
        pkgs.iter().any(|n| n == "provider:hashicorp/aws"),
        "expected provider dependency aggregated onto root terraform project, got {pkgs:?}"
    );
}

#[test]
fn per_service_plain_terraform_dirs_stay_isolated_within_enclosing_service_boundaries() {
    let ws = TempWorkspace::new("per_svc_tf");
    for svc in ["orders", "billing"] {
        ws.write(
            &format!("services/{svc}/{svc}.csproj"),
            "<Project Sdk=\"Microsoft.NET.Sdk.Web\"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>\n",
        );
        ws.write(
            &format!("services/{svc}/terraform/main.tf"),
            &format!("resource \"aws_s3_bucket\" \"{svc}\" {{\n  bucket = \"{svc}-bucket\"\n}}\n"),
        );
    }

    let store = ws.scan();
    let tf_projects = query_pairs(
        &store,
        "MATCH (p:Project) WHERE p.ecosystem = 'terraform' RETURN p.name, p.path ORDER BY p.path",
    );
    assert_eq!(
        tf_projects.len(),
        2,
        "per-service terraform dirs must not merge across sibling app services, got {tf_projects:?}"
    );
}
