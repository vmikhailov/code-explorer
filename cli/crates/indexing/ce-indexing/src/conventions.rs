//! Workspace naming conventions and alias profile (`.codeexplorer/conventions.json` / `.ce/conventions.json`),
//! ported from C# `WorkspaceConventionProfile` + `ServiceIdentityResolver`.

use std::path::Path;

use rustc_hash::FxHashMap;
use serde::Deserialize;

const DEFAULT_GENERIC_PREFIXES: &[&str] = &[
    "internal-service-",
    "integration-service-",
    "external-service-",
    "internal--",
    "integration--",
    "external--",
    "internal-",
    "integration-",
    "external-",
    "service-",
    "srv-",
];

#[derive(Debug, Default, Deserialize)]
struct RawConventionsJson {
    #[serde(default)]
    service_prefixes: Vec<String>,
    #[serde(default)]
    service_aliases: FxHashMap<String, String>,
    #[serde(default)]
    database_aliases: FxHashMap<String, String>,
}

/// Loaded workspace naming conventions used by Layer 2, Layer 4, and Layer 5.
#[derive(Debug, Clone, Default)]
pub struct WorkspaceConventions {
    service_prefixes: Vec<String>,
    service_aliases: FxHashMap<String, String>,
    database_aliases: FxHashMap<String, String>,
}

impl WorkspaceConventions {
    /// Loads `.codeexplorer/conventions.json` or `.ce/conventions.json` if present in `workspace_root`.
    pub fn load(workspace_root: &Path) -> Self {
        let candidates = [
            workspace_root.join(".codeexplorer").join("conventions.json"),
            workspace_root.join(".ce").join("conventions.json"),
            workspace_root.join("conventions.json"),
        ];
        for path in &candidates {
            if let Ok(raw) = std::fs::read_to_string(path)
                && let Ok(parsed) = serde_json::from_str::<RawConventionsJson>(&raw)
            {
                let service_aliases = parsed
                    .service_aliases
                    .into_iter()
                    .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_ascii_lowercase()))
                    .collect();
                let database_aliases = parsed
                    .database_aliases
                    .into_iter()
                    .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
                    .collect();
                return Self {
                    service_prefixes: parsed.service_prefixes,
                    service_aliases,
                    database_aliases,
                };
            }
        }
        Self::default()
    }

    /// Strips configured and generic microservice prefixes while preserving fallback safety.
    pub fn strip_service_prefix<'a>(&self, name: &'a str) -> &'a str {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return "";
        }
        let mut clean = trimmed;
        loop {
            let mut changed = false;
            for p in &self.service_prefixes {
                if !p.is_empty()
                    && clean.len() > p.len()
                    && clean[..p.len()].eq_ignore_ascii_case(p)
                {
                    clean = &clean[p.len()..];
                    changed = true;
                    break;
                }
            }
            if changed {
                continue;
            }
            for &p in DEFAULT_GENERIC_PREFIXES {
                if clean.len() > p.len() && clean[..p.len()].eq_ignore_ascii_case(p) {
                    clean = &clean[p.len()..];
                    changed = true;
                    break;
                }
            }
            if !changed {
                break;
            }
        }
        let clean = clean.trim_matches(['-', '_']);
        if clean.is_empty() { trimmed } else { clean }
    }

    /// Normalizes a service/workload/project name to lowercase, strips prefixes, and applies `service_aliases`.
    pub fn normalize_service_name(&self, name: &str) -> String {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        let lower = trimmed.to_ascii_lowercase();
        let stripped = self.strip_service_prefix(&lower).to_ascii_lowercase();
        let candidate = if stripped.is_empty() { lower } else { stripped };
        if let Some(aliased) = self.service_aliases.get(&candidate) {
            return aliased.clone();
        }
        candidate
    }

    pub fn resolve_database_alias<'a>(&'a self, db_name: &'a str) -> &'a str {
        let key = db_name.trim().to_ascii_lowercase();
        self.database_aliases
            .get(&key)
            .map(String::as_str)
            .unwrap_or(db_name)
    }
}

/// Returns `true` if `token` is a generic single-word host/service prefix that must not match a workspace project.
pub fn is_generic_service_host_prefix(token: &str) -> bool {
    matches!(
        token.trim().to_ascii_lowercase().as_str(),
        "app"
            | "api"
            | "www"
            | "web"
            | "http"
            | "https"
            | "grpc"
            | "grpcservice"
            | "service"
            | "services"
            | "localhost"
            | "pubsub"
            | "storage"
            | "unknown"
            | "default"
    )
}

/// Returns `true` if `root_domain` is a well-known public SaaS/cloud root domain rather than a private org domain.
pub fn is_public_saas_root_domain(root_domain: &str) -> bool {
    let lower = root_domain.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "github.com"
            | "githubusercontent.com"
            | "gitlab.com"
            | "docker.com"
            | "docker.io"
            | "google.com"
            | "googleapis.com"
            | "gstatic.com"
            | "cloudflare.com"
            | "amazonaws.com"
            | "azure.com"
            | "microsoft.com"
            | "telegram.org"
            | "npmjs.org"
            | "npmjs.com"
    )
}
