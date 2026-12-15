//! Deterministic canonical node ID builders shared across `ce-indexing`.
//!
//! All paths are normalized to forward slashes (`/`) with no leading `./`.

use std::fmt::Write as _;

/// Normalizes a workspace-relative path to forward slashes without leading `./` or `/`.
pub fn normalize_rel_path(raw: &str) -> String {
    let mut s = raw.replace('\\', "/");
    while let Some(rest) = s.strip_prefix("./") {
        s = rest.to_owned();
    }
    while let Some(rest) = s.strip_prefix('/') {
        s = rest.to_owned();
    }
    while s.ends_with('/') {
        s.pop();
    }
    s
}

/// Normalizes an HTTP route to a clean leading-slash path (collapsing duplicate slashes).
pub fn normalize_route(prefix: &str, route: &str) -> String {
    let mut combined = String::with_capacity(prefix.len() + route.len() + 2);
    let p = prefix.trim().trim_matches('/');
    let r = route.trim().trim_matches('/');
    combined.push('/');
    if !p.is_empty() {
        combined.push_str(p);
        if !r.is_empty() {
            combined.push('/');
        }
    }
    if !r.is_empty() {
        combined.push_str(r);
    }
    let mut out = String::with_capacity(combined.len());
    let mut prev_slash = false;
    for ch in combined.chars() {
        if ch == '/' {
            if !prev_slash {
                out.push('/');
                prev_slash = true;
            }
        } else {
            out.push(ch);
            prev_slash = false;
        }
    }
    if out.len() > 1 && out.ends_with('/') {
        out.pop();
    }
    out
}

/// Computes a short deterministic lowercase hex SHA-256 digest (full 64 chars).
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

pub const WORKSPACE_ID: &str = "ws:root";
pub const FILES_STRUCT_ID: &str = "ws:struct:files";
pub const PROJECTS_STRUCT_ID: &str = "ws:struct:projects";
pub const SYNTAX_STRUCT_ID: &str = "ws:struct:syntax";
pub const SEMANTIC_STRUCT_ID: &str = "ws:struct:semantic";
pub const LOGICAL_STRUCT_ID: &str = "ws:struct:logical";
pub const GIT_SETTINGS_ID: &str = "ws:git";

pub fn folder_id(rel_dir: &str) -> String {
    format!("folder:{rel_dir}")
}

pub fn file_id(rel_path: &str) -> String {
    format!("file:{rel_path}")
}

pub fn scan_issue_id(rel_path: &str, code: &str, seq: u32) -> String {
    format!("issue:{rel_path}:{code}:{seq}")
}

pub fn project_id(ecosystem: &str, rel_dir: &str, name: &str) -> String {
    if rel_dir.is_empty() {
        format!("proj:{ecosystem}:{name}")
    } else {
        format!("proj:{ecosystem}:{rel_dir}:{name}")
    }
}

pub fn project_syntax_id(project_id: &str) -> String {
    format!("syntax:{project_id}")
}

pub fn project_semantic_id(project_id: &str) -> String {
    format!("semantic:{project_id}")
}

pub fn package_id(ecosystem: &str, name: &str) -> String {
    format!("pkg:{ecosystem}:{}", name.to_ascii_lowercase())
}

/// Computes a deterministic 64-bit lowercase hex digest (16 chars) derived from SHA-256.
/// Used in high-volume AST node IDs (`Type`, `Function`, `Member`, `Parameter`, `Scope`,
/// `CallLiteral`, `CallArgument`, `Transaction`) so full workspace-relative file paths
/// and long enclosing function URNs are not duplicated across millions of rows and `idx_nodes_id`.
pub fn short_hash_hex(input: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(input.as_bytes());
    let mut out = String::with_capacity(16);
    for b in &digest[..8] {
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

pub fn type_id(file_path: &str, qualified_name: &str) -> String {
    format!("ty:{}:{qualified_name}", short_hash_hex(file_path))
}

pub fn function_id(file_path: &str, qualified_name: &str) -> String {
    format!("fn:{}:{qualified_name}", short_hash_hex(file_path))
}

pub fn member_id(file_path: &str, qualified_name: &str, line: u32) -> String {
    format!("mb:{}:{qualified_name}@{line}", short_hash_hex(file_path))
}

pub fn parameter_id(fn_id: &str, position: u16, name: &str) -> String {
    format!("pm:{}:{position}:{name}", short_hash_hex(fn_id))
}

pub fn scope_id(fn_id: &str, kind: &str, start_line: u32, seq: u32) -> String {
    format!("sc:{}:{kind}:{start_line}#{seq}", short_hash_hex(fn_id))
}

pub fn call_literal_id(file_path: &str, line: u32, col: u32, arg_index: u16) -> String {
    format!("lit:{}:{line}:{col}:{arg_index}", short_hash_hex(file_path))
}

pub fn call_argument_id(file_path: &str, line: u32, col: u32, position: u16) -> String {
    format!("arg:{}:{line}:{col}:{position}", short_hash_hex(file_path))
}

pub fn endpoint_id(project_key: &str, verb: &str, route: &str) -> String {
    format!("ep:{project_key}:{verb}:{route}")
}

pub fn entrypoint_id(project_key: &str, kind: &str, name: &str) -> String {
    format!("ws:entry:{project_key}:{kind}:{name}")
}

pub fn external_service_id(project_key: &str, target: &str, line: u32) -> String {
    format!("ext:{project_key}:{target}@{line}")
}

pub fn database_id(name: &str) -> String {
    format!("db:{}", name.to_ascii_lowercase())
}

pub fn db_schema_id(schema_name: &str) -> String {
    format!("dbschema:{}", schema_name.to_ascii_lowercase())
}

pub fn dataset_id(name: &str) -> String {
    format!("ws:ds:{}", name.to_ascii_lowercase())
}

pub fn cloud_id(provider: &str) -> String {
    format!("cloud:{}", provider.to_ascii_lowercase())
}

pub fn table_id(schema: Option<&str>, table_name: &str) -> String {
    match schema {
        Some(s) if !s.is_empty() => format!(
            "tbl:{}.{}",
            s.to_ascii_lowercase(),
            table_name.to_ascii_lowercase()
        ),
        _ => format!("tbl:{}", table_name.to_ascii_lowercase()),
    }
}

pub fn query_id(sql_hash: &str) -> String {
    format!("qry:{sql_hash}")
}

pub fn procedure_id(name: &str) -> String {
    format!("ws:proc:{}", name.to_ascii_lowercase())
}

pub fn topic_id(channel: &str) -> String {
    format!("topic:{}", channel.to_ascii_lowercase())
}

pub fn message_id(type_name: &str) -> String {
    format!("msg:{type_name}")
}

pub fn cache_id(name: &str) -> String {
    format!("cache:{}", name.to_ascii_lowercase())
}

pub fn transaction_id(fn_id: &str, line: u32) -> String {
    format!("tx:{}@{line}", short_hash_hex(fn_id))
}

pub fn policy_id(kind: &str, name: &str) -> String {
    format!("policy:{kind}:{name}")
}

pub fn job_id(project_key: &str, name: &str, line: u32) -> String {
    format!("job:{project_key}:{name}@{line}")
}

pub fn cloud_service_id(provider: &str, name: &str) -> String {
    format!(
        "cloud:{}:{}",
        provider.to_ascii_lowercase(),
        name.to_ascii_lowercase()
    )
}
