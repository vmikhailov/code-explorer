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

    // 1. Exact DataSet / Table mappings (GCP BigQuery, AWS Glue/Athena/Timestream, Azure Synapse/Kusto/Cosmos)
    match lower.as_str() {
        "google_bigquery_dataset"
        | "aws_glue_catalog_database"
        | "aws_athena_database"
        | "aws_lakeformation_resource"
        | "azurerm_synapse_workspace"
        | "azurerm_synapse_sql_pool"
        | "azurerm_kusto_database"
        | "azurerm_data_factory" => {
            return InfraClassification {
                category: InfraCategory::DataSet,
                provider: infer_provider(&lower),
                resource_role: "analytics",
                db_system: Some("analytics"),
                broker_engine: None,
            };
        }
        "google_bigquery_table"
        | "aws_glue_catalog_table"
        | "aws_timestreamwrite_table"
        | "azurerm_storage_table"
        | "azurerm_cosmosdb_sql_container"
        | "azurerm_cosmosdb_mongo_collection"
        | "azurerm_cosmosdb_table" => {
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
        "aws_db_instance"
        | "aws_rds_cluster"
        | "aws_rds_cluster_instance"
        | "aws_rds_global_cluster"
        | "aws_db_proxy" => Some(("relational", "aws")),
        "aws_dynamodb_table" | "aws_keyspaces_table" | "aws_keyspaces_keyspace" => {
            Some(("keyvalue", "aws"))
        }
        "aws_elasticache_cluster"
        | "aws_elasticache_replication_group"
        | "aws_elasticache_serverless_cache"
        | "aws_memorydb_cluster"
        | "aws_dax_cluster" => Some(("cache", "aws")),
        "aws_docdb_cluster" | "aws_docdb_cluster_instance" => Some(("document", "aws")),
        "aws_neptune_cluster" | "aws_neptune_cluster_instance" => Some(("graph", "aws")),
        "aws_opensearch_domain"
        | "aws_opensearchserverless_collection"
        | "aws_elasticsearch_domain" => Some(("search", "aws")),
        "aws_redshift_cluster"
        | "aws_redshiftserverless_workgroup"
        | "aws_redshiftserverless_namespace"
        | "aws_timestreamwrite_database" => Some(("analytics", "aws")),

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
        | "azurerm_mssql_elasticpool"
        | "azurerm_mssql_managed_instance"
        | "azurerm_sql_server"
        | "azurerm_sql_database"
        | "azurerm_postgresql_server"
        | "azurerm_postgresql_database"
        | "azurerm_postgresql_flexible_server"
        | "azurerm_postgresql_flexible_server_database"
        | "azurerm_mysql_server"
        | "azurerm_mysql_database"
        | "azurerm_mysql_flexible_server"
        | "azurerm_mysql_flexible_database"
        | "azurerm_mariadb_server" => Some(("relational", "azure")),
        "azurerm_cosmosdb_account"
        | "azurerm_cosmosdb_sql_database"
        | "azurerm_cosmosdb_mongo_database"
        | "azurerm_cosmosdb_gremlin_database"
        | "azurerm_cosmosdb_cassandra_keyspace" => Some(("document", "azure")),
        "azurerm_redis_cache"
        | "azurerm_redis_enterprise_cluster"
        | "azurerm_redis_enterprise_database" => Some(("cache", "azure")),
        "azurerm_search_service" => Some(("search", "azure")),
        "azurerm_kusto_cluster" => Some(("analytics", "azure")),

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
        "aws_sns_topic" | "aws_sns_topic_subscription" => Some(("sns", "aws")),
        "aws_kinesis_stream"
        | "aws_kinesis_firehose_delivery_stream"
        | "aws_msk_cluster"
        | "aws_msk_serverless_cluster" => Some(("kafka", "aws")),
        "aws_mq_broker" => Some(("rabbitmq", "aws")),
        "aws_cloudwatch_event_bus" | "aws_pipes_pipe" => Some(("eventgrid", "aws")),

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
        | "azurerm_servicebus_topic"
        | "azurerm_servicebus_subscription" => Some(("servicebus", "azure")),
        "azurerm_eventhub_namespace"
        | "azurerm_eventhub"
        | "azurerm_eventhub_consumer_group" => Some(("kafka", "azure")),
        "azurerm_eventgrid_topic"
        | "azurerm_eventgrid_domain"
        | "azurerm_eventgrid_system_topic"
        | "azurerm_eventgrid_event_subscription" => Some(("eventgrid", "azure")),
        "azurerm_storage_queue" => Some(("azure_queue", "azure")),
        "azurerm_signalr_service" | "azurerm_web_pubsub" => Some(("signalr", "azure")),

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
            | "aws_api_gateway_stage"
            | "aws_apigatewayv2_api"
            | "aws_apigatewayv2_route"
            | "aws_apigatewayv2_stage"
            | "aws_appsync_graphql_api"
            | "aws_lb"
            | "aws_alb"
            | "aws_lb_listener"
            | "aws_lb_listener_rule"
            | "aws_lb_target_group"
            | "aws_lambda_function_url"
            | "aws_vpclattice_service"
            | "aws_cloudfront_distribution"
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
            | "azurerm_api_management"
            | "azurerm_api_management_api"
            | "azurerm_api_management_api_operation"
            | "azurerm_api_management_backend"
            | "azurerm_application_gateway"
            | "azurerm_frontdoor"
            | "azurerm_cdn_frontdoor_endpoint"
            | "azurerm_cdn_frontdoor_route"
            | "azurerm_lb"
            | "azurerm_lb_rule"
            | "azurerm_traffic_manager_profile"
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
            | "aws_sfn_state_machine"
            | "aws_batch_job_definition"
            | "aws_batch_job_queue"
            | "aws_glue_job"
            | "aws_glue_crawler"
            | "aws_codebuild_project"
            | "aws_codepipeline"
            | "aws_emr_cluster"
            | "aws_emrserverless_application"
            | "aws_datasync_task"
            | "azurerm_container_app_job"
            | "azurerm_logic_app_workflow"
            | "azurerm_logic_app_standard"
            | "azurerm_data_factory_pipeline"
            | "azurerm_data_factory_trigger_schedule"
            | "azurerm_batch_account"
            | "azurerm_batch_pool"
            | "azurerm_automation_runbook"
            | "azurerm_automation_schedule"
            | "azurerm_stream_analytics_job"
    )
}

fn is_policy_resource(lower: &str) -> bool {
    matches!(
        lower,
        "aws_iam_policy"
            | "aws_iam_role_policy"
            | "aws_iam_role_policy_attachment"
            | "aws_s3_bucket_policy"
            | "aws_sqs_queue_policy"
            | "aws_sns_topic_policy"
            | "aws_kms_key_policy"
            | "aws_secretsmanager_secret_policy"
            | "aws_wafv2_web_acl"
            | "aws_organizations_policy"
            | "aws_security_group"
            | "aws_network_acl"
            | "aws_cognito_user_pool"
            | "aws_verifiedpermissions_policy"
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
            | "azurerm_role_definition"
            | "azurerm_policy_assignment"
            | "azurerm_policy_definition"
            | "azurerm_key_vault_access_policy"
            | "azurerm_web_application_firewall_policy"
            | "azurerm_network_security_group"
            | "azurerm_firewall_policy"
            | "azuread_application"
            | "azuread_service_principal"
            | "azuread_conditional_access_policy"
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
        || lower.contains("role_definition")
        || lower.contains("service_account")
        || lower.starts_with("azuread_")
        || lower.starts_with("google_iap_")
        || lower.starts_with("google_beyondcorp_")
    {
        return "identity";
    }

    if lower.contains("_s3_")
        || lower.contains("storage_bucket")
        || lower.contains("storage_account")
        || lower.contains("storage_container")
        || lower.contains("storage_share")
        || lower.contains("storage_blob")
        || lower.contains("_efs_")
        || lower.contains("_ebs_")
        || lower.contains("_fsx_")
        || lower.contains("managed_disk")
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
        || lower.contains("app_configuration")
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
        || lower.contains("cosmosdb")
        || lower.contains("dynamodb")
        || lower.contains("_rds_")
        || lower.ends_with("_database")
    {
        return "database";
    }

    if lower.contains("bigquery")
        || lower.contains("dataform")
        || lower.contains("dataplex")
        || lower.contains("looker")
        || lower.contains("synapse")
        || lower.contains("kusto")
        || lower.contains("data_factory")
        || lower.contains("athena")
        || lower.contains("glue_")
        || lower.contains("redshift")
        || lower.contains("lakeformation")
    {
        return "analytics";
    }

    if lower.contains("waf")
        || lower.contains("shield")
        || lower.contains("guardduty")
        || lower.contains("macie")
        || lower.contains("securityhub")
        || lower.contains("verifiedpermissions")
        || lower.contains("ruleset")
        || lower.contains("access_policy")
        || lower.contains("security_policy")
        || lower.contains("firewall_policy")
        || lower.contains("policy_assignment")
        || lower.contains("policy_definition")
        || lower.contains("org_policy")
        || lower.contains("organizations_policy")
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
        || lower.contains("apprunner")
        || lower.contains("amplify")
        || lower.contains("bedrock")
        || lower.contains("sagemaker")
        || lower.contains("cognitive_account")
        || lower.contains("machine_learning")
        || lower.contains("container_app")
        || lower.contains("container_group")
        || lower.contains("kubernetes_cluster")
        || lower.contains("container_cluster")
        || lower.contains("container_node_pool")
        || lower.contains("kubernetes_deployment")
        || lower.contains("kubernetes_stateful_set")
        || lower.contains("kubernetes_daemonset")
        || lower.contains("helm_release")
        || lower.contains("app_engine")
        || lower.contains("cloudbuild")
        || lower.contains("codebuild")
        || lower.contains("codepipeline")
        || lower.contains("cloud_deploy")
        || lower.contains("workflows_")
        || lower.contains("sfn_state_machine")
        || lower.contains("logic_app")
        || lower.contains("composer_")
        || lower.contains("dataproc")
        || lower.contains("dataflow")
        || lower.contains("emr_")
        || lower.contains("vertex_ai")
        || lower.contains("notebooks_")
        || lower.contains("batch_")
        || lower.contains("instance")
        || lower.contains("virtual_machine")
        || lower.contains("app_service")
        || lower.contains("linux_web_app")
        || lower.contains("windows_web_app")
        || lower.contains("spring_cloud")
    {
        return "compute";
    }

    if lower.contains("cloudfront") || lower.contains("frontdoor") || lower.contains("cdn") {
        return "cdn";
    }

    if lower.contains("route53")
        || lower.contains("dns")
        || lower.contains("traffic_manager")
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
        || lower.contains("api_management")
        || lower.contains("application_gateway")
        || lower.contains("appsync")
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
        || lower.contains("xray")
        || lower.contains("monitor")
        || lower.contains("application_insights")
        || lower.contains("log_analytics")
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

/// Classifies an Azure ARM / Bicep resource type (e.g. `Microsoft.Sql/servers/databases@2023-05-01`,
/// `Microsoft.ServiceBus/namespaces/queues`, `Microsoft.DocumentDB/databaseAccounts`).
///
/// Reused by both the Bicep UAST hook (`dotnet/hooks.rs`) and Azure ARM JSON templates (`infra_hooks.rs`).
pub fn classify_azure_arm_resource(resource_type: &str) -> InfraClassification {
    let base = resource_type
        .trim()
        .split('@')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();

    // 1. Databases
    let db = match base.as_str() {
        "microsoft.sql/servers"
        | "microsoft.sql/servers/databases"
        | "microsoft.sql/servers/elasticpools"
        | "microsoft.sql/managedinstances"
        | "microsoft.sql/managedinstances/databases" => Some("sqlserver"),
        "microsoft.dbforpostgresql/servers"
        | "microsoft.dbforpostgresql/servers/databases"
        | "microsoft.dbforpostgresql/flexibleservers"
        | "microsoft.dbforpostgresql/flexibleservers/databases" => Some("postgres"),
        "microsoft.dbformysql/servers"
        | "microsoft.dbformysql/servers/databases"
        | "microsoft.dbformysql/flexibleservers"
        | "microsoft.dbformysql/flexibleservers/databases"
        | "microsoft.dbformariadb/servers" => Some("mysql"),
        "microsoft.documentdb/databaseaccounts"
        | "microsoft.documentdb/databaseaccounts/sqldatabases"
        | "microsoft.documentdb/databaseaccounts/mongodbdatabases"
        | "microsoft.documentdb/databaseaccounts/gremlindatabases"
        | "microsoft.documentdb/databaseaccounts/cassandrakeyspaces" => Some("cosmosdb"),
        "microsoft.cache/redis" | "microsoft.cache/redisenterprise" => Some("redis"),
        "microsoft.search/searchservices" => Some("search"),
        "microsoft.kusto/clusters" => Some("kusto"),
        _ => None,
    };
    if let Some(eng) = db {
        return InfraClassification {
            category: InfraCategory::Database,
            provider: "azure".to_owned(),
            resource_role: "database",
            db_system: Some(eng),
            broker_engine: None,
        };
    }

    // 2. DataSet / Table (Synapse, Kusto, Cosmos containers, Storage tables)
    match base.as_str() {
        "microsoft.synapse/workspaces"
        | "microsoft.synapse/workspaces/sqlpools"
        | "microsoft.kusto/clusters/databases"
        | "microsoft.datafactory/factories" => {
            return InfraClassification {
                category: InfraCategory::DataSet,
                provider: "azure".to_owned(),
                resource_role: "analytics",
                db_system: Some("analytics"),
                broker_engine: None,
            };
        }
        "microsoft.documentdb/databaseaccounts/sqldatabases/containers"
        | "microsoft.documentdb/databaseaccounts/mongodbdatabases/collections"
        | "microsoft.storage/storageaccounts/tableservices/tables" => {
            return InfraClassification {
                category: InfraCategory::Table,
                provider: "azure".to_owned(),
                resource_role: "database",
                db_system: Some("nosql"),
                broker_engine: None,
            };
        }
        _ => {}
    }

    // 3. Topics / Queues / Messaging
    let broker = match base.as_str() {
        "microsoft.servicebus/namespaces"
        | "microsoft.servicebus/namespaces/queues"
        | "microsoft.servicebus/namespaces/topics"
        | "microsoft.servicebus/namespaces/topics/subscriptions" => Some("servicebus"),
        "microsoft.eventhub/namespaces"
        | "microsoft.eventhub/namespaces/eventhubs"
        | "microsoft.eventhub/namespaces/eventhubs/consumergroups" => Some("eventhub"),
        "microsoft.eventgrid/topics"
        | "microsoft.eventgrid/domains"
        | "microsoft.eventgrid/systemtopics"
        | "microsoft.eventgrid/eventsubscriptions" => Some("eventgrid"),
        "microsoft.storage/storageaccounts/queueservices/queues" => Some("azure_queue"),
        "microsoft.signalrservice/signalr" | "microsoft.signalrservice/webpubsub" => {
            Some("signalr")
        }
        _ => None,
    };
    if let Some(br) = broker {
        return InfraClassification {
            category: InfraCategory::Topic,
            provider: "azure".to_owned(),
            resource_role: "messaging",
            db_system: None,
            broker_engine: Some(br),
        };
    }

    // 4. Endpoints / Gateways / Front Door
    if matches!(
        base.as_str(),
        "microsoft.apimanagement/service"
            | "microsoft.apimanagement/service/apis"
            | "microsoft.apimanagement/service/apis/operations"
            | "microsoft.network/applicationgateways"
            | "microsoft.network/frontdoors"
            | "microsoft.cdn/profiles/afdendpoints"
            | "microsoft.network/loadbalancers"
            | "microsoft.network/trafficmanagerprofiles"
    ) {
        return InfraClassification {
            category: InfraCategory::Endpoint,
            provider: "azure".to_owned(),
            resource_role: "network",
            db_system: None,
            broker_engine: None,
        };
    }

    // 5. Jobs / Workflows / Pipelines
    if matches!(
        base.as_str(),
        "microsoft.app/jobs"
            | "microsoft.logic/workflows"
            | "microsoft.datafactory/factories/pipelines"
            | "microsoft.batch/batchaccounts"
            | "microsoft.batch/batchaccounts/pools"
            | "microsoft.automation/automationaccounts/runbooks"
            | "microsoft.streamanalytics/streamingjobs"
    ) {
        return InfraClassification {
            category: InfraCategory::Job,
            provider: "azure".to_owned(),
            resource_role: "compute",
            db_system: None,
            broker_engine: None,
        };
    }

    // 6. Policies / IAM / WAF
    if matches!(
        base.as_str(),
        "microsoft.authorization/roleassignments"
            | "microsoft.authorization/roledefinitions"
            | "microsoft.authorization/policyassignments"
            | "microsoft.authorization/policydefinitions"
            | "microsoft.network/frontdoorwebapplicationfirewallpolicies"
            | "microsoft.network/applicationgatewaywebapplicationfirewallpolicies"
            | "microsoft.network/networksecuritygroups"
            | "microsoft.network/firewallpolicies"
            | "microsoft.keyvault/vaults/accesspolicies"
    ) {
        let role = if base.starts_with("microsoft.authorization/") {
            "identity"
        } else {
            "security"
        };
        return InfraClassification {
            category: InfraCategory::Policy,
            provider: "azure".to_owned(),
            resource_role: role,
            db_system: None,
            broker_engine: None,
        };
    }

    // 7. Remaining CloudResources with precise semantic roles
    let role = if base.starts_with("microsoft.storage/") {
        "storage"
    } else if base.starts_with("microsoft.keyvault/")
        || base.starts_with("microsoft.appconfiguration/")
    {
        "secrets"
    } else if base.starts_with("microsoft.managedidentity/")
        || base.starts_with("microsoft.authorization/")
    {
        "identity"
    } else if base.starts_with("microsoft.containerregistry/") {
        "container"
    } else if base.starts_with("microsoft.insights/")
        || base.starts_with("microsoft.operationalinsights/")
    {
        "monitoring"
    } else if base.starts_with("microsoft.network/dnszones")
        || base.starts_with("microsoft.network/privatednszones")
    {
        "dns"
    } else if base.starts_with("microsoft.cdn/") {
        "cdn"
    } else if base.starts_with("microsoft.network/") {
        "network"
    } else if base.starts_with("microsoft.web/")
        || base.starts_with("microsoft.app/")
        || base.starts_with("microsoft.compute/")
        || base.starts_with("microsoft.containerservice/")
        || base.starts_with("microsoft.containerinstance/")
        || base.starts_with("microsoft.cognitiveservices/")
        || base.starts_with("microsoft.machinelearningservices/")
        || base.starts_with("microsoft.appplatform/")
    {
        "compute"
    } else {
        "infrastructure"
    };

    InfraClassification {
        category: InfraCategory::CloudResource,
        provider: "azure".to_owned(),
        resource_role: role,
        db_system: None,
        broker_engine: None,
    }
}

/// Classifies an AWS CloudFormation / SAM resource type (e.g. `AWS::RDS::DBInstance`,
/// `AWS::DynamoDB::Table`, `AWS::StepFunctions::StateMachine`, `AWS::Bedrock::Agent`).
pub fn classify_aws_cfn_resource(resource_type: &str) -> InfraClassification {
    let trimmed = resource_type.trim();
    match trimmed {
        // Tables & DataSets
        "AWS::DynamoDB::Table"
        | "AWS::DynamoDB::GlobalTable"
        | "AWS::Serverless::SimpleTable"
        | "AWS::Glue::Table"
        | "AWS::Timestream::Table"
        | "AWS::Cassandra::Table" => InfraClassification {
            category: InfraCategory::Table,
            provider: "aws".to_owned(),
            resource_role: "database",
            db_system: Some(if trimmed.contains("DynamoDB") || trimmed.contains("SimpleTable") {
                "dynamodb"
            } else {
                "analytics"
            }),
            broker_engine: None,
        },
        "AWS::Glue::Database" | "AWS::Athena::WorkGroup" | "AWS::LakeFormation::Resource" => {
            InfraClassification {
                category: InfraCategory::DataSet,
                provider: "aws".to_owned(),
                resource_role: "analytics",
                db_system: Some("analytics"),
                broker_engine: None,
            }
        }
        // Databases
        "AWS::RDS::DBInstance"
        | "AWS::RDS::DBCluster"
        | "AWS::RDS::GlobalCluster"
        | "AWS::RDS::DBProxy" => InfraClassification {
            category: InfraCategory::Database,
            provider: "aws".to_owned(),
            resource_role: "database",
            db_system: Some("rds"),
            broker_engine: None,
        },
        "AWS::ElastiCache::CacheCluster"
        | "AWS::ElastiCache::ReplicationGroup"
        | "AWS::ElastiCache::ServerlessCache"
        | "AWS::MemoryDB::Cluster"
        | "AWS::DAX::Cluster" => InfraClassification {
            category: InfraCategory::Database,
            provider: "aws".to_owned(),
            resource_role: "database",
            db_system: Some("redis"),
            broker_engine: None,
        },
        "AWS::DocDB::DBCluster" | "AWS::DocDB::DBInstance" => InfraClassification {
            category: InfraCategory::Database,
            provider: "aws".to_owned(),
            resource_role: "database",
            db_system: Some("mongodb"),
            broker_engine: None,
        },
        "AWS::Neptune::DBCluster" | "AWS::Neptune::DBInstance" => InfraClassification {
            category: InfraCategory::Database,
            provider: "aws".to_owned(),
            resource_role: "database",
            db_system: Some("neptune"),
            broker_engine: None,
        },
        "AWS::OpenSearchService::Domain"
        | "AWS::OpenSearchServerless::Collection"
        | "AWS::Elasticsearch::Domain" => InfraClassification {
            category: InfraCategory::Database,
            provider: "aws".to_owned(),
            resource_role: "database",
            db_system: Some("elasticsearch"),
            broker_engine: None,
        },
        "AWS::Redshift::Cluster"
        | "AWS::RedshiftServerless::Workgroup"
        | "AWS::Timestream::Database" => InfraClassification {
            category: InfraCategory::Database,
            provider: "aws".to_owned(),
            resource_role: "database",
            db_system: Some("redshift"),
            broker_engine: None,
        },
        // Topics & Queues
        "AWS::SQS::Queue" => InfraClassification {
            category: InfraCategory::Topic,
            provider: "aws".to_owned(),
            resource_role: "messaging",
            db_system: None,
            broker_engine: Some("sqs"),
        },
        "AWS::SNS::Topic" | "AWS::SNS::Subscription" => InfraClassification {
            category: InfraCategory::Topic,
            provider: "aws".to_owned(),
            resource_role: "messaging",
            db_system: None,
            broker_engine: Some("sns"),
        },
        "AWS::Kinesis::Stream"
        | "AWS::KinesisFirehose::DeliveryStream"
        | "AWS::MSK::Cluster"
        | "AWS::MSK::ServerlessCluster" => InfraClassification {
            category: InfraCategory::Topic,
            provider: "aws".to_owned(),
            resource_role: "messaging",
            db_system: None,
            broker_engine: Some("kafka"),
        },
        "AWS::AmazonMQ::Broker" => InfraClassification {
            category: InfraCategory::Topic,
            provider: "aws".to_owned(),
            resource_role: "messaging",
            db_system: None,
            broker_engine: Some("rabbitmq"),
        },
        "AWS::Events::EventBus" | "AWS::Pipes::Pipe" => InfraClassification {
            category: InfraCategory::Topic,
            provider: "aws".to_owned(),
            resource_role: "messaging",
            db_system: None,
            broker_engine: Some("eventbridge"),
        },
        // Endpoints & Gateways
        "AWS::ApiGateway::RestApi"
        | "AWS::ApiGateway::Resource"
        | "AWS::ApiGateway::Method"
        | "AWS::ApiGatewayV2::Api"
        | "AWS::ApiGatewayV2::Route"
        | "AWS::Serverless::Api"
        | "AWS::Serverless::HttpApi"
        | "AWS::AppSync::GraphQLApi"
        | "AWS::ElasticLoadBalancingV2::LoadBalancer"
        | "AWS::ElasticLoadBalancingV2::Listener"
        | "AWS::Lambda::Url"
        | "AWS::VpcLattice::Service"
        | "AWS::CloudFront::Distribution" => InfraClassification {
            category: InfraCategory::Endpoint,
            provider: "aws".to_owned(),
            resource_role: "network",
            db_system: None,
            broker_engine: None,
        },
        // Jobs & Workflows
        "AWS::Events::Rule"
        | "AWS::Scheduler::Schedule"
        | "AWS::StepFunctions::StateMachine"
        | "AWS::Serverless::StateMachine"
        | "AWS::Batch::JobDefinition"
        | "AWS::Batch::JobQueue"
        | "AWS::Glue::Job"
        | "AWS::Glue::Crawler"
        | "AWS::CodeBuild::Project"
        | "AWS::CodePipeline::Pipeline"
        | "AWS::EMR::Cluster"
        | "AWS::EMRServerless::Application" => InfraClassification {
            category: InfraCategory::Job,
            provider: "aws".to_owned(),
            resource_role: "compute",
            db_system: None,
            broker_engine: None,
        },
        // Policies & Security
        "AWS::IAM::Policy"
        | "AWS::IAM::ManagedPolicy"
        | "AWS::S3::BucketPolicy"
        | "AWS::SQS::QueuePolicy"
        | "AWS::SNS::TopicPolicy"
        | "AWS::KMS::Key"
        | "AWS::WAFv2::WebACL"
        | "AWS::EC2::SecurityGroup"
        | "AWS::Cognito::UserPool" => InfraClassification {
            category: InfraCategory::Policy,
            provider: "aws".to_owned(),
            resource_role: if trimmed.starts_with("AWS::IAM::") || trimmed.starts_with("AWS::Cognito::") {
                "identity"
            } else {
                "security"
            },
            db_system: None,
            broker_engine: None,
        },
        _ => {
            let role = if trimmed.starts_with("AWS::S3::")
                || trimmed.starts_with("AWS::EFS::")
                || trimmed.starts_with("AWS::FSx::")
            {
                "storage"
            } else if trimmed.starts_with("AWS::SecretsManager::")
                || trimmed.starts_with("AWS::SSM::")
                || trimmed.starts_with("AWS::KMS::")
            {
                "secrets"
            } else if trimmed.starts_with("AWS::IAM::") || trimmed.starts_with("AWS::Cognito::") {
                "identity"
            } else if trimmed.starts_with("AWS::ECR::") {
                "container"
            } else if trimmed.starts_with("AWS::CloudWatch::")
                || trimmed.starts_with("AWS::Logs::")
                || trimmed.starts_with("AWS::XRay::")
            {
                "monitoring"
            } else if trimmed.starts_with("AWS::Route53::") {
                "dns"
            } else if trimmed.starts_with("AWS::Lambda::")
                || trimmed.starts_with("AWS::Serverless::")
                || trimmed.starts_with("AWS::ECS::")
                || trimmed.starts_with("AWS::EKS::")
                || trimmed.starts_with("AWS::EC2::Instance")
                || trimmed.starts_with("AWS::AppRunner::")
                || trimmed.starts_with("AWS::Bedrock::")
                || trimmed.starts_with("AWS::SageMaker::")
            {
                "compute"
            } else if trimmed.starts_with("AWS::EC2::") || trimmed.starts_with("AWS::VpcLattice::")
            {
                "network"
            } else {
                "infrastructure"
            };
            InfraClassification {
                category: InfraCategory::CloudResource,
                provider: "aws".to_owned(),
                resource_role: role,
                db_system: None,
                broker_engine: None,
            }
        }
    }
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

    #[test]
    fn aws_and_azure_terraform_arm_and_cfn_catalogs_cover_core_service_families() {
        let aws_tf = [
            ("aws_rds_global_cluster", InfraCategory::Database, "database"),
            ("aws_elasticache_serverless_cache", InfraCategory::Database, "database"),
            ("aws_opensearchserverless_collection", InfraCategory::Database, "database"),
            ("aws_glue_catalog_database", InfraCategory::DataSet, "analytics"),
            ("aws_timestreamwrite_table", InfraCategory::Table, "analytics"),
            ("aws_kinesis_firehose_delivery_stream", InfraCategory::Topic, "messaging"),
            ("aws_appsync_graphql_api", InfraCategory::Endpoint, "network"),
            ("aws_sfn_state_machine", InfraCategory::Job, "compute"),
            ("aws_cognito_user_pool", InfraCategory::Policy, "identity"),
            ("aws_bedrock_agent", InfraCategory::CloudResource, "compute"),
        ];
        for (res_type, cat, role) in aws_tf {
            let c = classify_resource(res_type);
            assert_eq!(c.provider, "aws", "aws tf provider for {res_type}");
            assert_eq!(c.category, cat, "aws tf category for {res_type}");
            assert_eq!(c.resource_role, role, "aws tf role for {res_type}");
        }

        let az_tf = [
            ("azurerm_mssql_managed_instance", InfraCategory::Database, "database"),
            ("azurerm_redis_enterprise_cluster", InfraCategory::Database, "database"),
            ("azurerm_synapse_workspace", InfraCategory::DataSet, "analytics"),
            ("azurerm_cosmosdb_sql_container", InfraCategory::Table, "analytics"),
            ("azurerm_servicebus_subscription", InfraCategory::Topic, "messaging"),
            ("azurerm_signalr_service", InfraCategory::Topic, "messaging"),
            ("azurerm_application_gateway", InfraCategory::Endpoint, "network"),
            ("azurerm_logic_app_workflow", InfraCategory::Job, "compute"),
            ("azuread_conditional_access_policy", InfraCategory::Policy, "identity"),
            ("azurerm_cognitive_account", InfraCategory::CloudResource, "compute"),
        ];
        for (res_type, cat, role) in az_tf {
            let c = classify_resource(res_type);
            assert_eq!(c.provider, "azure", "azure tf provider for {res_type}");
            assert_eq!(c.category, cat, "azure tf category for {res_type}");
            assert_eq!(c.resource_role, role, "azure tf role for {res_type}");
        }

        let arm_cases = [
            ("Microsoft.Sql/servers/databases@2023-05-01", InfraCategory::Database),
            ("Microsoft.DocumentDB/databaseAccounts@2023-04-15", InfraCategory::Database),
            ("Microsoft.ServiceBus/namespaces/queues@2022-10-01", InfraCategory::Topic),
            ("Microsoft.ApiManagement/service/apis@2023-03-01", InfraCategory::Endpoint),
            ("Microsoft.App/jobs@2023-05-01", InfraCategory::Job),
            ("Microsoft.Authorization/roleAssignments@2022-04-01", InfraCategory::Policy),
            ("Microsoft.KeyVault/vaults@2023-07-01", InfraCategory::CloudResource),
        ];
        for (res_type, cat) in arm_cases {
            let c = classify_azure_arm_resource(res_type);
            assert_eq!(c.provider, "azure", "arm provider for {res_type}");
            assert_eq!(c.category, cat, "arm category for {res_type}");
        }

        let cfn_cases = [
            ("AWS::RDS::DBCluster", InfraCategory::Database),
            ("AWS::DynamoDB::Table", InfraCategory::Table),
            ("AWS::SQS::Queue", InfraCategory::Topic),
            ("AWS::AppSync::GraphQLApi", InfraCategory::Endpoint),
            ("AWS::StepFunctions::StateMachine", InfraCategory::Job),
            ("AWS::WAFv2::WebACL", InfraCategory::Policy),
        ];
        for (res_type, cat) in cfn_cases {
            let c = classify_aws_cfn_resource(res_type);
            assert_eq!(c.provider, "aws", "cfn provider for {res_type}");
            assert_eq!(c.category, cat, "cfn category for {res_type}");
        }
    }
}
