//! Cloud resource classification catalog (ports `CloudResourceCatalog.cs` +
//! extended AWS, GCP, Azure, Cloudflare, Kubernetes, Helm, Datadog, and GitHub mappings).

use std::borrow::Cow;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InfraCategory {
    CloudResource,
    Database,
    Topic,
    DataSet,
    Table,
    Endpoint,
    Job,
    Policy,
}

#[derive(Debug, Clone)]
pub struct InfraClassification {
    pub category: InfraCategory,
    pub provider: String,
    pub resource_role: &'static str,
    pub db_system: Option<&'static str>,
    pub broker_engine: Option<&'static str>,
}

#[derive(Debug, Clone)]
pub struct CloudProviderInfo {
    pub provider_id: String,
    pub display_name: String,
    pub category: &'static str,
}

/// Classifies a Terraform/OpenTofu resource type (e.g. `aws_db_instance`, `google_bigquery_dataset`,
/// `cloudflare_d1_database`, `cloudflare_queue`, `kubernetes_ingress_v1`).
pub fn classify_resource(resource_type: &str) -> InfraClassification {
    let trimmed = resource_type.trim();
    if trimmed.is_empty() {
        return InfraClassification {
            category: InfraCategory::CloudResource,
            provider: "cloud".to_owned(),
            resource_role: "infrastructure",
            db_system: None,
            broker_engine: None,
        };
    }

    let lower = trimmed.to_ascii_lowercase();

    // 1. Exact DataSet / Table mappings (GCP BigQuery, AWS Glue/Athena)
    match lower.as_str() {
        "google_bigquery_dataset" | "aws_glue_catalog_database" => {
            return InfraClassification {
                category: InfraCategory::DataSet,
                provider: infer_provider(&lower),
                resource_role: "analytics",
                db_system: Some("analytics"),
                broker_engine: None,
            };
        }
        "google_bigquery_table" | "aws_glue_catalog_table" => {
            return InfraClassification {
                category: InfraCategory::Table,
                provider: infer_provider(&lower),
                resource_role: "analytics",
                db_system: Some("analytics"),
                broker_engine: None,
            };
        }
        _ => {}
    }

    // 2. Exact Database mappings (AWS, GCP, Azure, Cloudflare, DigitalOcean)
    if let Some((db_kind, provider)) = lookup_database(&lower) {
        return InfraClassification {
            category: InfraCategory::Database,
            provider: provider.to_owned(),
            resource_role: "database",
            db_system: Some(db_kind),
            broker_engine: None,
        };
    }

    // 3. Exact Topic / Queue / Messaging mappings (AWS, GCP, Azure, Cloudflare)
    if let Some((broker_kind, provider)) = lookup_topic(&lower) {
        return InfraClassification {
            category: InfraCategory::Topic,
            provider: provider.to_owned(),
            resource_role: "messaging",
            db_system: None,
            broker_engine: Some(broker_kind),
        };
    }

    // 4. Exact Endpoint / Route / Ingress mappings
    if is_endpoint_resource(&lower) {
        return InfraClassification {
            category: InfraCategory::Endpoint,
            provider: infer_provider(&lower),
            resource_role: infer_resource_role(&lower),
            db_system: None,
            broker_engine: None,
        };
    }

    // 5. Exact Job / Scheduled Cron mappings
    if is_job_resource(&lower) {
        return InfraClassification {
            category: InfraCategory::Job,
            provider: infer_provider(&lower),
            resource_role: "compute",
            db_system: None,
            broker_engine: None,
        };
    }

    // 6. Exact Policy / IAM / WAF mappings
    if is_policy_resource(&lower) {
        return InfraClassification {
            category: InfraCategory::Policy,
            provider: infer_provider(&lower),
            resource_role: infer_resource_role(&lower),
            db_system: None,
            broker_engine: None,
        };
    }

    InfraClassification {
        category: InfraCategory::CloudResource,
        provider: infer_provider(&lower),
        resource_role: infer_resource_role(&lower),
        db_system: None,
        broker_engine: None,
    }
}

fn lookup_database(lower: &str) -> Option<(&'static str, &'static str)> {
    match lower {
        // AWS
        "aws_db_instance" | "aws_rds_cluster" | "aws_rds_cluster_instance" => {
            Some(("relational", "aws"))
        }
        "aws_dynamodb_table" => Some(("keyvalue", "aws")),
        "aws_elasticache_cluster"
        | "aws_elasticache_replication_group"
        | "aws_memorydb_cluster" => Some(("cache", "aws")),
        "aws_docdb_cluster" => Some(("document", "aws")),
        "aws_neptune_cluster" => Some(("graph", "aws")),
        "aws_opensearch_domain" | "aws_elasticsearch_domain" => Some(("search", "aws")),
        "aws_redshift_cluster" => Some(("analytics", "aws")),

        // GCP
        "google_sql_database_instance"
        | "google_sql_database"
        | "google_spanner_instance"
        | "google_spanner_database"
        | "google_alloydb_cluster"
        | "google_alloydb_instance" => Some(("relational", "gcp")),
        "google_bigtable_instance"
        | "google_bigtable_table"
        | "google_datastore_index" => Some(("keyvalue", "gcp")),
        "google_firestore_database" | "google_firestore_document" => Some(("document", "gcp")),
        "google_redis_instance"
        | "google_redis_cluster"
        | "google_memcache_instance"
        | "google_memorystore_instance" => Some(("cache", "gcp")),

        // Azure
        "azurerm_mssql_server"
        | "azurerm_mssql_database"
        | "azurerm_postgresql_server"
        | "azurerm_postgresql_flexible_server"
        | "azurerm_postgresql_flexible_server_database"
        | "azurerm_mysql_server"
        | "azurerm_mysql_flexible_server" => Some(("relational", "azure")),
        "azurerm_cosmosdb_account"
        | "azurerm_cosmosdb_sql_database"
        | "azurerm_cosmosdb_mongo_database" => Some(("document", "azure")),
        "azurerm_redis_cache" => Some(("cache", "azure")),
        "azurerm_search_service" => Some(("search", "azure")),

        // Cloudflare
        "cloudflare_d1_database" | "cloudflare_hyperdrive_config" | "d1_database" => {
            Some(("relational", "cloudflare"))
        }
        "cloudflare_workers_kv_namespace" | "cloudflare_workers_kv" | "kv_namespace" => {
            Some(("keyvalue", "cloudflare"))
        }

        // DigitalOcean
        "digitalocean_database_cluster" => Some(("relational", "digitalocean")),

        _ => None,
    }
}

fn lookup_topic(lower: &str) -> Option<(&'static str, &'static str)> {
    match lower {
        // AWS
        "aws_sqs_queue" => Some(("sqs", "aws")),
        "aws_sns_topic" => Some(("sns", "aws")),
        "aws_kinesis_stream" | "aws_msk_cluster" | "aws_msk_serverless_cluster" => {
            Some(("kafka", "aws"))
        }
        "aws_mq_broker" => Some(("rabbitmq", "aws")),
        "aws_cloudwatch_event_bus" => Some(("eventgrid", "aws")),

        // GCP
        "google_pubsub_topic"
        | "google_pubsub_subscription"
        | "google_pubsub_lite_topic"
        | "google_pubsub_lite_subscription" => Some(("pubsub", "gcp")),
        "google_cloud_tasks_queue" => Some(("cloud_tasks", "gcp")),
        "google_eventarc_trigger" | "google_eventarc_channel" => Some(("eventarc", "gcp")),

        // Azure
        "azurerm_servicebus_namespace"
        | "azurerm_servicebus_queue"
        | "azurerm_servicebus_topic" => Some(("servicebus", "azure")),
        "azurerm_eventhub_namespace" | "azurerm_eventhub" => Some(("kafka", "azure")),
        "azurerm_eventgrid_topic" | "azurerm_eventgrid_domain" => Some(("eventgrid", "azure")),

        // Cloudflare
        "cloudflare_queue" | "cloudflare_queue_consumer" | "queue" => {
            Some(("cloudflare_queues", "cloudflare"))
        }

        _ => None,
    }
}

fn is_endpoint_resource(lower: &str) -> bool {
    matches!(
        lower,
        "cloudflare_worker_route"
            | "cloudflare_workers_route"
            | "cloudflare_worker_domain"
            | "cloudflare_workers_custom_domain"
            | "cloudflare_pages_domain"
            | "aws_api_gateway_rest_api"
            | "aws_api_gateway_resource"
            | "aws_api_gateway_method"
            | "aws_apigatewayv2_api"
            | "aws_apigatewayv2_route"
            | "google_api_gateway_api"
            | "google_api_gateway_gateway"
            | "google_api_gateway_api_config"
            | "google_apigee_organization"
            | "google_apigee_instance"
            | "google_endpoints_service"
            | "google_compute_url_map"
            | "google_compute_region_url_map"
            | "google_compute_backend_service"
            | "google_compute_region_backend_service"
            | "google_compute_backend_bucket"
            | "google_compute_global_forwarding_rule"
            | "google_compute_forwarding_rule"
            | "google_compute_target_https_proxy"
            | "google_compute_target_http_proxy"
            | "azurerm_api_management_api"
            | "kubernetes_ingress"
            | "kubernetes_ingress_v1"
            | "kubernetes_service"
            | "kubernetes_service_v1"
    )
}

fn is_job_resource(lower: &str) -> bool {
    matches!(
        lower,
        "cloudflare_worker_cron_trigger"
            | "cloudflare_workers_cron_trigger"
            | "google_cloud_scheduler_job"
            | "google_cloud_run_v2_job"
            | "google_dataflow_job"
            | "google_dataflow_flex_template_job"
            | "google_dataproc_job"
            | "google_workflows_workflow"
            | "google_cloudbuild_trigger"
            | "google_batch_job"
            | "kubernetes_cron_job"
            | "kubernetes_cron_job_v1"
            | "kubernetes_job"
            | "kubernetes_job_v1"
            | "aws_cloudwatch_event_rule"
            | "aws_scheduler_schedule"
            | "azurerm_container_app_job"
    )
}

fn is_policy_resource(lower: &str) -> bool {
    matches!(
        lower,
        "aws_iam_policy"
            | "aws_iam_role_policy"
            | "aws_s3_bucket_policy"
            | "aws_wafv2_web_acl"
            | "cloudflare_access_policy"
            | "cloudflare_zero_trust_access_policy"
            | "cloudflare_ruleset"
            | "google_project_iam_policy"
            | "google_project_iam_binding"
            | "google_project_iam_member"
            | "google_folder_iam_policy"
            | "google_folder_iam_binding"
            | "google_organization_iam_policy"
            | "google_organization_iam_binding"
            | "google_service_account_iam_policy"
            | "google_service_account_iam_binding"
            | "google_service_account_iam_member"
            | "google_storage_bucket_iam_binding"
            | "google_storage_bucket_iam_member"
            | "google_compute_security_policy"
            | "google_org_policy_policy"
            | "google_binary_authorization_policy"
            | "google_iap_web_iam_binding"
            | "azurerm_role_assignment"
            | "kubernetes_network_policy"
            | "kubernetes_network_policy_v1"
    )
}

/// Infers canonical provider slug from a Terraform resource type or provider name.
pub fn infer_provider(resource_type_or_name: &str) -> String {
    let trimmed = resource_type_or_name.trim();
    if trimmed.is_empty() {
        return "cloud".to_owned();
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("aws_") || lower == "aws" {
        return "aws".to_owned();
    }
    if lower.starts_with("google_")
        || matches!(lower.as_str(), "google" | "google-beta" | "gcp")
    {
        return "gcp".to_owned();
    }
    if lower.starts_with("azurerm_")
        || lower.starts_with("azuread_")
        || matches!(lower.as_str(), "azurerm" | "azuread" | "azapi" | "azure")
    {
        return "azure".to_owned();
    }
    if lower.starts_with("kubernetes_")
        || lower.starts_with("helm_")
        || lower.starts_with("kubectl_")
        || matches!(lower.as_str(), "kubernetes" | "helm" | "kubectl")
    {
        return "kubernetes".to_owned();
    }
    if lower.starts_with("digitalocean_") || lower == "digitalocean" {
        return "digitalocean".to_owned();
    }
    if lower.starts_with("cloudflare_") || lower == "cloudflare" {
        return "cloudflare".to_owned();
    }
    if lower.starts_with("datadog_") || lower == "datadog" {
        return "datadog".to_owned();
    }
    if lower.starts_with("github_") || lower == "github" {
        return "github".to_owned();
    }
    match lower.find('_') {
        Some(idx) if idx > 0 => lower[..idx].to_owned(),
        _ => lower,
    }
}

/// Returns `true` when `raw` identifies a local/utility Terraform provider (`null`, `random`,
/// `local`, `external`, `http`, `time`, `template`, `tls`, `archive`) that does not represent
/// an external cloud platform and should not emit a `Cloud` node.
pub fn is_utility_provider(raw: &str) -> bool {
    matches!(
        infer_provider(raw).as_str(),
        "null" | "random" | "local" | "external" | "http" | "time" | "template" | "tls" | "archive"
    )
}

/// Resolves display name and category tier for a cloud/infrastructure provider.
pub fn resolve_cloud_provider(raw: &str) -> CloudProviderInfo {
    let provider_id = infer_provider(raw);
    let (display_name, category) = match provider_id.as_str() {
        "aws" => ("AWS", "hyperscaler"),
        "gcp" => ("GCP", "hyperscaler"),
        "azure" => ("Azure", "hyperscaler"),
        "cloudflare" => ("Cloudflare", "edge"),
        "kubernetes" => ("kubernetes", "orchestrator"),
        "digitalocean" => ("DigitalOcean", "cloud"),
        "datadog" => ("Datadog", "observability"),
        "github" => ("GitHub", "devops"),
        "vercel" => ("Vercel", "edge"),
        "fastly" => ("Fastly", "edge"),
        "snowflake" => ("Snowflake", "data"),
        "confluent" => ("Confluent", "messaging"),
        "mongodbatlas" => ("MongoDB Atlas", "database"),
        "vault" => ("HashiCorp Vault", "security"),
        "okta" => ("Okta", "identity"),
        "auth0" => ("Auth0", "identity"),
        _ => {
            return CloudProviderInfo {
                display_name: provider_id.clone(),
                provider_id,
                category: "cloud",
            };
        }
    };
    CloudProviderInfo {
        provider_id,
        display_name: display_name.to_owned(),
        category,
    }
}

/// Infers semantic role (`storage`, `compute`, `network`, `secrets`, `identity`, etc.).
pub fn infer_resource_role(lower: &str) -> &'static str {
    if lower.contains("_iam_")
        || lower.contains("cognito")
        || lower.contains("identity")
        || lower.contains("role_assignment")
        || lower.contains("service_account")
        || lower.starts_with("google_iap_")
        || lower.starts_with("google_beyondcorp_")
    {
        return "identity";
    }

    if lower.contains("_s3_")
        || lower.contains("storage_bucket")
        || lower.contains("storage_account")
        || lower.contains("storage_container")
        || lower.contains("_efs_")
        || lower.contains("r2_bucket")
        || lower.contains("persistent_volume")
        || lower.contains("filestore")
        || lower.contains("compute_disk")
        || lower.contains("compute_region_disk")
        || lower.starts_with("google_backup_dr_")
    {
        return "storage";
    }

    if lower.contains("secret")
        || lower.contains("key_vault")
        || lower.contains("_kms_")
        || lower.contains("ssm_parameter")
        || lower.contains("certificate")
        || lower == "random_password"
        || lower == "random_bytes"
        || lower == "random_string"
        || lower == "kubernetes_config_map"
        || lower == "kubernetes_namespace"
    {
        return "secrets";
    }

    if lower.contains("_sql_")
        || lower.contains("alloydb")
        || lower.contains("spanner")
        || lower.contains("firestore")
        || lower.contains("bigtable")
        || lower.contains("datastore")
        || lower.contains("memorystore")
        || lower.ends_with("_database")
    {
        return "database";
    }

    if lower.contains("bigquery")
        || lower.contains("dataform")
        || lower.contains("dataplex")
        || lower.contains("looker")
    {
        return "analytics";
    }

    if lower.contains("waf")
        || lower.contains("shield")
        || lower.contains("guardduty")
        || lower.contains("ruleset")
        || lower.contains("access_policy")
        || lower.contains("security_policy")
        || lower.contains("org_policy")
        || lower.contains("binary_authorization")
        || lower.contains("recaptcha")
        || lower.starts_with("google_scc_")
    {
        return "security";
    }

    if lower.contains("lambda")
        || lower.contains("function")
        || lower.contains("worker_script")
        || lower.contains("workers_script")
        || lower.contains("pages_project")
        || lower.contains("cloud_run")
        || lower.contains("_ecs_")
        || lower.contains("_eks_")
        || lower.contains("_aks_")
        || lower.contains("_gke_")
        || lower.contains("container_cluster")
        || lower.contains("container_node_pool")
        || lower.contains("kubernetes_deployment")
        || lower.contains("kubernetes_stateful_set")
        || lower.contains("kubernetes_daemonset")
        || lower.contains("helm_release")
        || lower.contains("app_engine")
        || lower.contains("cloudbuild")
        || lower.contains("cloud_deploy")
        || lower.contains("workflows_")
        || lower.contains("composer_")
        || lower.contains("dataproc")
        || lower.contains("dataflow")
        || lower.contains("vertex_ai")
        || lower.contains("notebooks_")
        || lower.contains("batch_job")
        || lower.contains("instance")
        || lower.contains("app_service")
        || lower.contains("linux_web_app")
    {
        return "compute";
    }

    if lower.contains("cloudfront") || lower.contains("cdn") {
        return "cdn";
    }

    if lower.contains("route53")
        || lower.contains("dns")
        || lower == "cloudflare_record"
        || lower == "cloudflare_zone"
        || lower == "cloudflare_zones"
    {
        return "dns";
    }

    if lower.contains("vpc")
        || lower.contains("subnet")
        || lower.contains("security_group")
        || lower.contains("network")
        || lower.contains("_lb")
        || lower.contains("alb")
        || lower.contains("api_gateway")
        || lower.contains("apigateway")
        || lower.contains("apigee")
        || lower.contains("endpoints_service")
        || lower.contains("ingress")
        || lower.contains("firewall")
        || lower.contains("forwarding_rule")
        || lower.contains("url_map")
        || lower.contains("backend_service")
        || lower.contains("backend_bucket")
        || lower.contains("target_https_proxy")
        || lower.contains("target_http_proxy")
        || lower.contains("compute_router")
        || lower.contains("compute_address")
        || lower.contains("compute_global_address")
        || lower.contains("worker_route")
        || lower.contains("workers_route")
        || lower.contains("tunnel")
        || lower == "kubernetes_service"
        || lower == "kubernetes_service_v1"
    {
        return "network";
    }

    if lower.contains("ecr")
        || lower.contains("container_registry")
        || lower.contains("artifact_registry")
    {
        return "container";
    }

    if lower.contains("cloudwatch")
        || lower.contains("monitor")
        || lower.contains("log_")
        || lower.contains("logging_")
        || lower.contains("cloud_trace")
        || lower.contains("error_reporting")
        || lower.starts_with("datadog_")
    {
        return "monitoring";
    }

    "infrastructure"
}

/// Infers canonical database engine name from explicit `engine` attribute or resource type.
pub fn infer_database_engine<'a>(
    resource_type: &str,
    explicit_engine: Option<&'a str>,
) -> Option<Cow<'a, str>> {
    if let Some(eng) = explicit_engine.map(str::trim).filter(|s| !s.is_empty()) {
        let lower = eng.to_ascii_lowercase();
        if let Some(norm) = infer_engine_from_text(&lower) {
            return Some(Cow::Borrowed(norm));
        }
        return Some(Cow::Owned(lower));
    }

    let lower = resource_type.to_ascii_lowercase();
    if let Some(norm) = infer_engine_from_text(&lower) {
        return Some(Cow::Borrowed(norm));
    }
    lookup_database(&lower).map(|(db_kind, _)| Cow::Borrowed(db_kind))
}

fn infer_engine_from_text(lower: &str) -> Option<&'static str> {
    if lower.contains("postgres") || lower.contains("alloydb") {
        return Some("postgres");
    }
    if lower.contains("mysql") || lower.contains("mariadb") {
        return Some("mysql");
    }
    if lower.contains("mssql") || lower.contains("sqlserver") || lower.contains("sql_server") {
        return Some("sqlserver");
    }
    if lower.contains("oracle") {
        return Some("oracle");
    }
    if lower.contains("dynamodb") {
        return Some("dynamodb");
    }
    if lower.contains("redis") || lower.contains("elasticache") || lower.contains("memorystore") {
        return Some("redis");
    }
    if lower.contains("docdb") || lower.contains("mongo") {
        return Some("mongodb");
    }
    if lower.contains("opensearch") || lower.contains("elasticsearch") {
        return Some("elasticsearch");
    }
    if lower.contains("redshift") {
        return Some("redshift");
    }
    if lower.contains("bigquery") {
        return Some("bigquery");
    }
    if lower.contains("spanner") {
        return Some("spanner");
    }
    if lower.contains("firestore") {
        return Some("firestore");
    }
    if lower.contains("bigtable") {
        return Some("bigtable");
    }
    if lower.contains("cosmosdb") {
        return Some("cosmosdb");
    }
    if lower.contains("neptune") {
        return Some("neptune");
    }
    if lower.contains("d1_database") || lower.contains("sqlite") {
        return Some("sqlite");
    }
    if lower.contains("workers_kv") {
        return Some("cloudflare_kv");
    }
    None
}

/// Returns `true` if a Terraform module `source` string points to a local relative directory.
pub fn is_local_module_source(source: &str) -> bool {
    let s = source.trim();
    s.starts_with("./")
        || s.starts_with("../")
        || s.starts_with(".\\")
        || s.starts_with("..\\")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gcp_terraform_catalog_covers_core_service_families() {
        let cases = [
            ("google_sql_database", InfraCategory::Database, "database"),
            ("google_sql_user", InfraCategory::CloudResource, "database"),
            ("google_alloydb_cluster", InfraCategory::Database, "database"),
            ("google_memorystore_instance", InfraCategory::Database, "database"),
            ("google_spanner_database", InfraCategory::Database, "database"),
            ("google_bigtable_table", InfraCategory::Database, "database"),
            ("google_firestore_database", InfraCategory::Database, "database"),
            ("google_bigquery_dataset", InfraCategory::DataSet, "analytics"),
            ("google_bigquery_table", InfraCategory::Table, "analytics"),
            ("google_pubsub_topic", InfraCategory::Topic, "messaging"),
            ("google_cloud_tasks_queue", InfraCategory::Topic, "messaging"),
            ("google_eventarc_trigger", InfraCategory::Topic, "messaging"),
            ("google_compute_url_map", InfraCategory::Endpoint, "network"),
            ("google_compute_backend_service", InfraCategory::Endpoint, "network"),
            ("google_compute_global_forwarding_rule", InfraCategory::Endpoint, "network"),
            ("google_cloud_run_v2_job", InfraCategory::Job, "compute"),
            ("google_dataflow_job", InfraCategory::Job, "compute"),
            ("google_workflows_workflow", InfraCategory::Job, "compute"),
            ("google_cloudbuild_trigger", InfraCategory::Job, "compute"),
            ("google_compute_security_policy", InfraCategory::Policy, "security"),
            ("google_storage_bucket_iam_binding", InfraCategory::Policy, "identity"),
            ("google_service_account_iam_binding", InfraCategory::Policy, "identity"),
            ("google_storage_bucket", InfraCategory::CloudResource, "storage"),
            ("google_filestore_instance", InfraCategory::CloudResource, "storage"),
            ("google_secret_manager_secret", InfraCategory::CloudResource, "secrets"),
            ("google_kms_crypto_key", InfraCategory::CloudResource, "secrets"),
            ("google_vertex_ai_endpoint", InfraCategory::CloudResource, "compute"),
            ("google_artifact_registry_repository", InfraCategory::CloudResource, "container"),
            ("google_logging_project_sink", InfraCategory::CloudResource, "monitoring"),
            ("google_dns_record_set", InfraCategory::CloudResource, "dns"),
        ];

        for (res_type, expected_cat, expected_role) in cases {
            let c = classify_resource(res_type);
            assert_eq!(c.provider, "gcp", "provider mismatch for {res_type}");
            assert_eq!(c.category, expected_cat, "category mismatch for {res_type}");
            assert_eq!(c.resource_role, expected_role, "role mismatch for {res_type}");
        }
        assert_eq!(
            infer_database_engine("google_alloydb_cluster", None).as_deref(),
            Some("postgres")
        );
    }
}
