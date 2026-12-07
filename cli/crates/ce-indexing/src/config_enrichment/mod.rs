//! Layer 4 configuration & environment enrichment pass.
//!
//! Port of C# `ConfigurationParser.cs` + `EnvFileParser.cs` + Cloudflare Wrangler bindings.
//! Parses `.env*`, `wrangler.{toml,jsonc,json}`, `appsettings*.json`, `docker-compose.y(a)ml`,
//! and standard YAML/properties configuration files to emit `Database`, `DataSet`,
//! `ExternalService`, `Topic`, and `CloudResource` nodes along with `UsesDb`, `ServiceCall`,
//! `Publishes`, `Consumes`, `UsesCloud`, and `DeclaredIn` edges from their owning `Project`
//! (and concrete `Workload`, or `Workspace` if unowned).

use std::path::Path;

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::ids;
use ce_parsers_shared::{ExtractedEdge, ExtractedNode};
use rustc_hash::FxHashSet;
use serde_json::json;

use crate::options::{is_default_ignored_dir, NON_PROJECT_DIRS};
use crate::projects::ProjectIndex;

/// Non-production / local / placeholder hosts excluded from `ExternalService` nodes.
const IGNORED_HOSTS: &[&str] = &[
    "localhost",
    "127.0.0.1",
    "0.0.0.0",
    "::1",
    "host.docker.internal",
    "example.com",
    "example.org",
    "example.net",
    "test.local",
    "local.test",
    "invalid",
    "json-schema.org",
    "www.w3.org",
    "w3.org",
    "schemas.microsoft.com",
    "schemas.xmlsoap.org",
    "purl.org",
    "creativecommons.org",
    "opensource.org",
    "spdx.org",
    "apache.org",
    "www.apache.org",
];

/// Infrastructure-only leaf keys ignored when extracting broker topic/queue names.
const IGNORED_BROKER_KEYS: &[&str] = &[
    "host",
    "hostname",
    "port",
    "addr",
    "address",
    "addresses",
    "brokers",
    "broker",
    "servers",
    "bootstrap_servers",
    "bootstrap-servers",
    "bootstrapservers",
    "url",
    "uri",
    "dsn",
    "user",
    "username",
    "pass",
    "password",
    "secret",
    "token",
    "ssl",
    "tls",
    "tls_verify",
    "vhost",
    "enabled",
    "version",
    "image",
    "dockerfile",
    "group",
    "group_id",
    "groupid",
    "consumer_group",
    "client_id",
    "clientid",
    "retries",
    "timeout",
    "prefetch",
    "heartbeat",
    "heap_opts",
    "listeners",
    "advertised_listeners",
    "quorum_voters",
    "protocol",
    "mechanism",
    "sasl",
    "default",
    "project",
    "project_id",
    "projectid",
    "region",
    "zone",
    "location",
    "credentials",
    "key_file",
    "keyfile",
    "emulator_host",
    "api_key",
    "apikey",
    "endpoint",
    "ack_deadline",
    "max_messages",
    "container_name",
    "restart",
    "ports",
    "expose",
    "command",
    "entrypoint",
    "platform",
];

/// Generic config key/value words that should not become standalone database or dataset names.
const GENERIC_RESOURCE_NAMES: &[&str] = &[
    "true",
    "false",
    "null",
    "none",
    "nil",
    "undefined",
    "string",
    "str",
    "int",
    "integer",
    "boolean",
    "bool",
    "object",
    "array",
    "number",
    "default",
    "database",
    "db",
    "defaultconnection",
    "connectionstring",
    "connectionstrings",
    "changeme",
    "placeholder",
    "your_db",
    "your_database",
    "your_dataset",
    "dbname",
    "db_name",
    "database_name",
    "dataset",
    "dataset_name",
    "example",
    "dummy",
    "xxx",
    "todo",
    "tbd",
    "test",
    "local",
    "localhost",
];

/// File extensions that look like dotted tokens but are NOT hostnames.
const NON_HOST_EXTENSIONS: &[&str] = &[
    ".json", ".jsonc", ".js", ".mjs", ".cjs", ".ts", ".tsx", ".jsx", ".html", ".htm", ".css",
    ".scss", ".less", ".svg", ".png", ".jpg", ".jpeg", ".gif", ".ico", ".webp", ".woff", ".woff2",
    ".ttf", ".eot", ".pdf", ".txt", ".md", ".yml", ".yaml", ".toml", ".xml", ".csv", ".tsv",
    ".log", ".db", ".sqlite", ".sqlite3", ".sql", ".pem", ".crt", ".cer", ".key", ".p12", ".pfx",
    ".jks", ".env", ".ini", ".cfg", ".conf", ".properties", ".lock", ".zip", ".tar", ".gz", ".tgz",
    ".wasm", ".so", ".dll", ".exe", ".py", ".go", ".rs", ".cs", ".java", ".rb", ".php", ".sh",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConfigFileKind {
    Env,
    WranglerToml,
    WranglerJson,
    AppSettingsJson,
    DockerCompose,
    YamlConfig,
    PropertiesConfig,
}

/// Parses `.env*`, `wrangler.*`, `appsettings*.json`, and `docker-compose.y(a)ml` files
/// to emit `Database`, `DataSet`, `ExternalService`, and `Topic` nodes + `UsesDb`/`ServiceCall`/`Publishes` edges
/// from their owning `Project` (or `Workspace`).
///
/// Returns the number of new semantic nodes emitted.
pub fn enrich_config_files(
    workspace_root: &Path,
    rel_paths: &[String],
    project_index: &ProjectIndex,
    all_nodes: &mut Vec<ExtractedNode>,
    all_edges: &mut Vec<ExtractedEdge>,
) -> usize {
    let mut emitter = ConfigEmitter::new(all_nodes, all_edges);

    for rel_path in rel_paths {
        let norm_path = ids::normalize_path_cow(rel_path);
        if is_excluded_config_path(&norm_path) {
            continue;
        }
        let Some(kind) = classify_config_file(&norm_path) else {
            continue;
        };

        let abs_path = workspace_root.join(norm_path.as_ref());
        let Ok(content) = std::fs::read_to_string(&abs_path) else {
            continue;
        };
        if content.trim().is_empty() {
            continue;
        }

        let owner = resolve_owners(project_index, &norm_path);
        let file_id = ids::file_id(&norm_path);

        match kind {
            ConfigFileKind::Env => {
                let entries = parse_env_entries(&content);
                process_kv_entries(&entries, &norm_path, &file_id, &owner, &mut emitter);
            }
            ConfigFileKind::WranglerToml | ConfigFileKind::WranglerJson => {
                process_wrangler_manifest(
                    &content,
                    &norm_path,
                    &file_id,
                    &owner,
                    project_index,
                    &mut emitter,
                );
            }
            ConfigFileKind::AppSettingsJson => {
                let entries = parse_json_config_entries(&content);
                process_kv_entries(&entries, &norm_path, &file_id, &owner, &mut emitter);
            }
            ConfigFileKind::DockerCompose => {
                let entries = parse_docker_compose_entries(&content);
                process_kv_entries(&entries, &norm_path, &file_id, &owner, &mut emitter);
            }
            ConfigFileKind::YamlConfig => {
                let entries = parse_yaml_config_entries(&content);
                process_kv_entries(&entries, &norm_path, &file_id, &owner, &mut emitter);
            }
            ConfigFileKind::PropertiesConfig => {
                let entries = parse_properties_entries(&content);
                process_kv_entries(&entries, &norm_path, &file_id, &owner, &mut emitter);
            }
        }
    }

    emitter.nodes_emitted
}

struct OwnerIds {
    project_id: Option<String>,
    workload_id: Option<String>,
}

impl OwnerIds {
    fn for_each_source(&self, mut f: impl FnMut(&str)) {
        match (&self.project_id, &self.workload_id) {
            (Some(pid), Some(wid)) => {
                f(pid);
                if wid != pid {
                    f(wid);
                }
            }
            (Some(pid), None) => f(pid),
            (None, Some(wid)) => f(wid),
            (None, None) => f(ids::workspace_id()),
        }
    }
}

fn resolve_owners(project_index: &ProjectIndex, norm_path: &str) -> OwnerIds {
    if let Some(proj) = project_index.find_owner(norm_path) {
        OwnerIds {
            project_id: Some(proj.id.clone()),
            workload_id: Some(proj.workload_id.clone()),
        }
    } else {
        OwnerIds {
            project_id: None,
            workload_id: None,
        }
    }
}

struct ConfigEmitter<'a> {
    nodes: &'a mut Vec<ExtractedNode>,
    edges: &'a mut Vec<ExtractedEdge>,
    seen_nodes: FxHashSet<String>,
    seen_edges: FxHashSet<(String, String, RelationshipKind)>,
    nodes_emitted: usize,
}

impl<'a> ConfigEmitter<'a> {
    fn new(nodes: &'a mut Vec<ExtractedNode>, edges: &'a mut Vec<ExtractedEdge>) -> Self {
        let mut seen_nodes = FxHashSet::with_capacity_and_hasher(nodes.len() + 64, Default::default());
        for n in nodes.iter() {
            seen_nodes.insert(n.id.clone());
        }
        let mut seen_edges = FxHashSet::with_capacity_and_hasher(edges.len() + 128, Default::default());
        for e in edges.iter() {
            seen_edges.insert((e.from_id.clone(), e.to_id.clone(), e.kind));
        }
        Self {
            nodes,
            edges,
            seen_nodes,
            seen_edges,
            nodes_emitted: 0,
        }
    }

    fn emit_node(&mut self, node: ExtractedNode) {
        if self.seen_nodes.insert(node.id.clone()) {
            self.nodes.push(node);
            self.nodes_emitted += 1;
        }
    }

    fn emit_edge(&mut self, edge: ExtractedEdge) {
        let key = (edge.from_id.clone(), edge.to_id.clone(), edge.kind);
        if self.seen_edges.insert(key) {
            self.edges.push(edge);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_database(
        &mut self,
        engine: &str,
        db_type: &str,
        db_name: &str,
        config_key: &str,
        rel_path: &str,
        file_id: &str,
        owner: &OwnerIds,
    ) {
        let clean_name = db_name.trim();
        if !is_valid_resource_name(clean_name) {
            return;
        }
        let display_name = if clean_name
            .to_ascii_lowercase()
            .starts_with(&format!("{}.", engine.to_ascii_lowercase()))
        {
            clean_name.to_owned()
        } else {
            format!("{engine}.{clean_name}")
        };
        let db_id = if db_type == "relational" {
            ids::database_id(engine, clean_name)
        } else {
            format!(
                "ws:db:{}:{}:{}",
                db_type.to_ascii_lowercase(),
                engine.to_ascii_lowercase(),
                clean_name.to_ascii_lowercase()
            )
        };

        let node = ExtractedNode::new(&db_id, NodeKind::Database, &display_name)
            .with_path(rel_path)
            .with_file_path(rel_path)
            .with_prop("engine", json!(engine))
            .with_prop("db_type", json!(db_type))
            .with_prop("schema", json!(clean_name))
            .with_prop("from_config", json!(true))
            .with_prop("config_key", json!(config_key));
        self.emit_node(node);

        self.emit_edge(
            ExtractedEdge::new(&db_id, file_id, RelationshipKind::DeclaredIn)
                .with_prop("file_path", json!(rel_path))
                .with_prop("operation", json!("CONFIG"))
                .with_prop("evidence_kind", json!("config")),
        );

        owner.for_each_source(|src| {
            self.emit_edge(
                ExtractedEdge::new(src, &db_id, RelationshipKind::UsesDb)
                    .with_prop("file_path", json!(rel_path))
                    .with_prop("config_key", json!(config_key))
                    .with_prop("operation", json!("CONFIG"))
                    .with_prop("evidence_kind", json!("config")),
            );
        });
    }

    fn emit_dataset(
        &mut self,
        dataset_name: &str,
        provider: &str,
        config_key: &str,
        rel_path: &str,
        file_id: &str,
        owner: &OwnerIds,
    ) {
        let clean = dataset_name.trim();
        if !is_valid_resource_name(clean) {
            return;
        }
        let ds_id = format!("ws:dataset:{}", slugify(clean));
        let node = ExtractedNode::new(&ds_id, NodeKind::DataSet, clean)
            .with_path(rel_path)
            .with_file_path(rel_path)
            .with_prop("provider", json!(provider))
            .with_prop("from_config", json!(true))
            .with_prop("config_key", json!(config_key));
        self.emit_node(node);

        self.emit_edge(
            ExtractedEdge::new(&ds_id, file_id, RelationshipKind::DeclaredIn)
                .with_prop("file_path", json!(rel_path))
                .with_prop("operation", json!("CONFIG"))
                .with_prop("evidence_kind", json!("config")),
        );

        owner.for_each_source(|src| {
            self.emit_edge(
                ExtractedEdge::new(src, &ds_id, RelationshipKind::UsesDb)
                    .with_prop("file_path", json!(rel_path))
                    .with_prop("config_key", json!(config_key))
                    .with_prop("operation", json!("CONFIG"))
                    .with_prop("evidence_kind", json!("config")),
            );
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_external_service(
        &mut self,
        service_name: &str,
        url: Option<&str>,
        protocol: Option<&str>,
        config_key: &str,
        rel_path: &str,
        file_id: &str,
        owner: &OwnerIds,
        target_service: Option<&str>,
    ) {
        let clean = service_name.trim();
        if clean.is_empty() || is_ignored_host(clean) {
            return;
        }
        let slug = slugify(clean);
        if slug.is_empty() {
            return;
        }
        let ext_id = format!("ws:ext:{slug}");
        let mut node = ExtractedNode::new(&ext_id, NodeKind::ExternalService, clean)
            .with_path(rel_path)
            .with_file_path(rel_path)
            .with_prop("from_config", json!(true))
            .with_prop("is_external", json!(true))
            .with_prop("config_key", json!(config_key));
        if let Some(u) = url {
            node = node.with_prop("url", json!(u));
        }
        if let Some(proto) = protocol {
            node = node.with_prop("protocol", json!(proto));
        }
        if let Some(target) = target_service {
            node = node.with_prop("target_service", json!(target));
        }
        self.emit_node(node);

        self.emit_edge(
            ExtractedEdge::new(&ext_id, file_id, RelationshipKind::DeclaredIn)
                .with_prop("file_path", json!(rel_path))
                .with_prop("operation", json!("CONFIG"))
                .with_prop("evidence_kind", json!("config")),
        );

        owner.for_each_source(|src| {
            let mut edge = ExtractedEdge::new(src, &ext_id, RelationshipKind::ServiceCall)
                .with_prop("file_path", json!(rel_path))
                .with_prop("config_key", json!(config_key))
                .with_prop("operation", json!("CONFIG"))
                .with_prop("evidence_kind", json!("config"));
            if let Some(u) = url {
                edge = edge.with_prop("url", json!(u));
            }
            self.emit_edge(edge);
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_topic(
        &mut self,
        broker: &str,
        topic_name: &str,
        rel_kind: RelationshipKind,
        config_key: &str,
        rel_path: &str,
        file_id: &str,
        owner: &OwnerIds,
    ) {
        let clean = topic_name.trim();
        if !is_valid_resource_name(clean) || is_ignored_broker_key(clean) {
            return;
        }
        let topic_id = ids::topic_id(broker, clean);
        let node = ExtractedNode::new(&topic_id, NodeKind::Topic, clean)
            .with_path(rel_path)
            .with_file_path(rel_path)
            .with_prop("broker", json!(broker))
            .with_prop("from_config", json!(true))
            .with_prop("config_key", json!(config_key));
        self.emit_node(node);

        self.emit_edge(
            ExtractedEdge::new(&topic_id, file_id, RelationshipKind::DeclaredIn)
                .with_prop("file_path", json!(rel_path))
                .with_prop("operation", json!("CONFIG"))
                .with_prop("evidence_kind", json!("config")),
        );

        owner.for_each_source(|src| {
            self.emit_edge(
                ExtractedEdge::new(src, &topic_id, rel_kind)
                    .with_prop("file_path", json!(rel_path))
                    .with_prop("config_key", json!(config_key))
                    .with_prop("operation", json!("CONFIG"))
                    .with_prop("evidence_kind", json!("config")),
            );
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_cloud_resource(
        &mut self,
        provider: &str,
        resource_type: &str,
        name: &str,
        binding: Option<&str>,
        rel_path: &str,
        file_id: &str,
        owner: &OwnerIds,
    ) {
        let clean = name.trim();
        if clean.is_empty() {
            return;
        }
        // C# materializes Wrangler KV/R2/DO bindings as DataSet/Database rather than CloudResource
        // (CloudResource is reserved for Terraform infrastructure resources).
        let _ = (provider, resource_type, binding, rel_path, file_id, owner);
    }
}

fn is_excluded_config_path(norm_path: &str) -> bool {
    let lower = norm_path.to_ascii_lowercase();
    if lower.contains("/templates/") || lower.contains("/.github/") {
        return true;
    }
    if let Some((dir, _)) = norm_path.rsplit_once('/') {
        for seg in dir.split('/') {
            let seg_lower = seg.to_ascii_lowercase();
            if is_default_ignored_dir(&seg_lower) || NON_PROJECT_DIRS.contains(&seg_lower.as_str()) {
                return true;
            }
        }
    }
    false
}

fn classify_config_file(norm_path: &str) -> Option<ConfigFileKind> {
    let fname = norm_path.rsplit('/').next().unwrap_or(norm_path);
    let lower = fname.to_ascii_lowercase();

    if lower == ".env" || lower.starts_with(".env.") || lower.ends_with(".env") {
        return Some(ConfigFileKind::Env);
    }

    if lower == "wrangler.toml"
        || (lower.starts_with("wrangler.") && lower.ends_with(".toml"))
    {
        return Some(ConfigFileKind::WranglerToml);
    }

    if lower == "wrangler.json"
        || lower == "wrangler.jsonc"
        || (lower.starts_with("wrangler.")
            && (lower.ends_with(".json") || lower.ends_with(".jsonc")))
    {
        return Some(ConfigFileKind::WranglerJson);
    }

    if lower.starts_with("appsettings") && lower.ends_with(".json") {
        return Some(ConfigFileKind::AppSettingsJson);
    }

    if (lower.ends_with(".yml") || lower.ends_with(".yaml"))
        && (lower.contains("docker-compose")
            || lower.contains("podman-compose")
            || lower == "compose.yml"
            || lower == "compose.yaml"
            || lower.starts_with("compose.")
            || lower.starts_with("compose-"))
    {
        return Some(ConfigFileKind::DockerCompose);
    }

    if (lower.ends_with(".yml") || lower.ends_with(".yaml"))
        && (lower.starts_with("application")
            || lower.starts_with("config")
            || lower.starts_with("settings")
            || lower.starts_with("values"))
    {
        return Some(ConfigFileKind::YamlConfig);
    }

    if lower.ends_with(".properties") && !lower.starts_with("gradle") {
        return Some(ConfigFileKind::PropertiesConfig);
    }

    None
}

// ---------------------------------------------------------------------------
// Key-Value Parsing (.env, JSON, YAML, Docker Compose, .properties)
// ---------------------------------------------------------------------------


mod extractors;
mod parsers;
mod wrangler;
#[cfg(test)]
mod tests;

use extractors::*;
use parsers::*;
use wrangler::*;
