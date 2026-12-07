use std::borrow::Cow;

use ce_ontology::NodeKind;

/// Canonical workspace root node ID (`"ws"`).
#[inline]
pub const fn workspace_id() -> &'static str {
    "ws"
}

/// Normalizes a path to forward slashes (`/`) and strips any leading `./`.
///
/// Zero-allocation fast path when the input is already normalized.
#[inline]
pub fn normalize_path_cow(path: &str) -> Cow<'_, str> {
    let trimmed = path.strip_prefix("./").unwrap_or(path);
    if !trimmed.contains('\\') && !trimmed.starts_with("./") {
        Cow::Borrowed(trimmed)
    } else {
        let replaced = trimmed.replace('\\', "/");
        let stripped = replaced.trim_start_matches("./");
        Cow::Owned(stripped.to_owned())
    }
}

/// Normalizes a path to forward slashes (`/`) and strips any leading `./`.
#[inline]
pub fn normalize_path(path: &str) -> String {
    normalize_path_cow(path).into_owned()
}

/// Deterministic `File` node ID: `ws:f:<rel_path>`.
pub fn file_id(rel_path: &str) -> String {
    let norm = normalize_path_cow(rel_path);
    let mut s = String::with_capacity(5 + norm.len());
    s.push_str("ws:f:");
    s.push_str(&norm);
    s
}

/// Deterministic `Folder` node ID: `ws:dir:<rel_path>`.
pub fn folder_id(rel_path: &str) -> String {
    let norm = normalize_path_cow(rel_path);
    let mut s = String::with_capacity(7 + norm.len());
    s.push_str("ws:dir:");
    s.push_str(&norm);
    s
}

/// Deterministic `Project` node ID: `ws:p:<rel_dir>:`.
pub fn project_id(rel_dir: &str) -> String {
    let norm = normalize_path_cow(rel_dir);
    let trimmed = norm.trim_end_matches('/');
    let mut s = String::with_capacity(6 + trimmed.len());
    s.push_str("ws:p:");
    s.push_str(trimmed);
    s.push(':');
    s
}

/// Deterministic `Package` node ID: `ws:pkg:<ecosystem_lower>:<name_lower>`.
pub fn package_id(ecosystem: &str, name: &str) -> String {
    let mut s = String::with_capacity(8 + ecosystem.len() + name.len());
    s.push_str("ws:pkg:");
    push_ascii_lower(&mut s, ecosystem);
    s.push(':');
    push_ascii_lower(&mut s, name);
    s
}

/// Deterministic symbol node ID: `ws:sym:<rel_path>:<Kind>:<name>`.
pub fn symbol_id(rel_path: &str, kind: NodeKind, name: &str) -> String {
    let norm = normalize_path_cow(rel_path);
    let label = kind.label();
    let mut s = String::with_capacity(9 + norm.len() + label.len() + name.len());
    s.push_str("ws:sym:");
    s.push_str(&norm);
    s.push(':');
    s.push_str(label);
    s.push(':');
    s.push_str(name);
    s
}

/// Deterministic `Type` node ID: `ws:sym:<rel_path>:Type:<name>`.
#[inline]
pub fn type_id(rel_path: &str, name: &str) -> String {
    symbol_id(rel_path, NodeKind::Type, name)
}

/// Deterministic `Function` node ID: `ws:sym:<rel_path>:Function:<name>`.
#[inline]
pub fn function_id(rel_path: &str, name: &str) -> String {
    symbol_id(rel_path, NodeKind::Function, name)
}

/// Deterministic `Function` node ID disambiguated by 1-based line number:
/// `ws:sym:<rel_path>:Function:<name>:<line>`.
pub fn function_id_with_line(rel_path: &str, name: &str, line: u32) -> String {
    let norm = normalize_path_cow(rel_path);
    let mut s = String::with_capacity(24 + norm.len() + name.len());
    s.push_str("ws:sym:");
    s.push_str(&norm);
    s.push_str(":Function:");
    s.push_str(name);
    s.push(':');
    push_u32(&mut s, line);
    s
}

/// Deterministic `Member` node ID: `ws:sym:<rel_path>:Member:<name>`.
#[inline]
pub fn member_id(rel_path: &str, name: &str) -> String {
    symbol_id(rel_path, NodeKind::Member, name)
}

/// Deterministic `Parameter` node ID: `ws:param:<fn_id>:<index>:<name>`.
pub fn param_id(fn_id: &str, index: usize, name: &str) -> String {
    let mut s = String::with_capacity(16 + fn_id.len() + name.len());
    s.push_str("ws:param:");
    s.push_str(fn_id);
    s.push(':');
    push_usize(&mut s, index);
    s.push(':');
    s.push_str(name);
    s
}

/// Deterministic `Scope` node ID: `ws:scope:<rel_path>:<scope_kind>:<line>:<col>`.
pub fn scope_id(rel_path: &str, scope_kind: &str, line: u32, col: u32) -> String {
    let norm = normalize_path_cow(rel_path);
    let mut s = String::with_capacity(24 + norm.len() + scope_kind.len());
    s.push_str("ws:scope:");
    s.push_str(&norm);
    s.push(':');
    s.push_str(scope_kind);
    s.push(':');
    push_u32(&mut s, line);
    s.push(':');
    push_u32(&mut s, col);
    s
}

/// Deterministic `Endpoint` node ID: `ws:ep:<project>:<method>:<route>`.
pub fn endpoint_id(project: &str, method: &str, route: &str) -> String {
    let mut s = String::with_capacity(8 + project.len() + method.len() + route.len());
    s.push_str("ws:ep:");
    s.push_str(project);
    s.push(':');
    s.push_str(method);
    s.push(':');
    s.push_str(route);
    s
}

/// Deterministic `EntryPoint` node ID: `ws:entry:<project>:<kind>:<name>`.
pub fn entrypoint_id(project: &str, kind: &str, name: &str) -> String {
    let mut s = String::with_capacity(11 + project.len() + kind.len() + name.len());
    s.push_str("ws:entry:");
    s.push_str(project);
    s.push(':');
    s.push_str(kind);
    s.push(':');
    s.push_str(name);
    s
}

/// Deterministic `Table` node ID: `ws:db:default:dbo:ds:dbo:tbl:<table_lower>`.
pub fn table_id(table_name: &str) -> String {
    let mut s = String::with_capacity(29 + table_name.len());
    s.push_str("ws:db:default:dbo:ds:dbo:tbl:");
    push_ascii_lower(&mut s, table_name);
    s
}

/// Deterministic `Query` node ID: `ws:sym:<rel_path>:Query:<name>`.
#[inline]
pub fn query_id(rel_path: &str, name: &str) -> String {
    symbol_id(rel_path, NodeKind::Query, name)
}

/// Deterministic `Database` node ID: `ws:db:relational:<engine_lower>:<name_lower>`.
/// Strips any redundant `<engine>.` prefix from `name` so `PostgreSQL.sources` and `sources`
/// produce the exact same canonical ID.
pub fn database_id(engine: &str, name: &str) -> String {
    let clean_name = if name.len() > engine.len()
        && name.as_bytes()[engine.len()] == b'.'
        && name[..engine.len()].eq_ignore_ascii_case(engine)
    {
        &name[engine.len() + 1..]
    } else {
        name
    };
    let mut s = String::with_capacity(18 + engine.len() + clean_name.len());
    s.push_str("ws:db:relational:");
    push_ascii_lower(&mut s, engine);
    s.push(':');
    push_ascii_lower(&mut s, clean_name);
    s
}

/// Deterministic `Topic` node ID: `ws:topic:<broker_lower>:<name_lower>`.
pub fn topic_id(broker: &str, name: &str) -> String {
    let mut s = String::with_capacity(10 + broker.len() + name.len());
    s.push_str("ws:topic:");
    push_ascii_lower(&mut s, broker);
    s.push(':');
    push_ascii_lower(&mut s, name);
    s
}

/// Deterministic `Message` node ID: `ws:msg:<kind>:<name>`.
pub fn message_id(kind: &str, name: &str) -> String {
    let mut s = String::with_capacity(8 + kind.len() + name.len());
    s.push_str("ws:msg:");
    s.push_str(kind);
    s.push(':');
    s.push_str(name);
    s
}

/// Deterministic `ExternalService` node ID: `ws:es:<scheme_lower>:<host_slug>`.
pub fn external_service_id(scheme: &str, host: &str) -> String {
    let mut s = String::with_capacity(8 + scheme.len() + host.len());
    s.push_str("ws:es:");
    push_ascii_lower(&mut s, scheme);
    s.push(':');
    if host.contains('.') || (host.starts_with('[') && host.ends_with(']')) {
        push_ascii_lower(&mut s, host);
    } else {
        for ch in host.chars() {
            if ch.is_ascii_alphanumeric() {
                s.push(ch.to_ascii_lowercase());
            } else {
                s.push('_');
            }
        }
    }
    s
}

/// Deterministic module/workload node ID (e.g. `ws:lib:<lower>`, `ws:cli:<lower>`, `ws:suite:<lower>`).
pub fn module_id(role: NodeKind, name: &str) -> String {
    let prefix = match role {
        NodeKind::Service => "ws:svc:",
        NodeKind::App => "ws:app:",
        NodeKind::Worker => "ws:worker:",
        NodeKind::CliTool => "ws:cli:",
        NodeKind::Library | NodeKind::SharedLibrary => "ws:lib:",
        NodeKind::TestSuite | NodeKind::Test => "ws:suite:",
        _ => "ws:mod:",
    };
    let mut s = String::with_capacity(prefix.len() + name.len());
    s.push_str(prefix);
    push_ascii_lower(&mut s, name);
    s
}

#[inline]
fn push_ascii_lower(buf: &mut String, text: &str) {
    for ch in text.chars() {
        if ch.is_ascii() {
            buf.push(ch.to_ascii_lowercase());
        } else {
            for lc in ch.to_lowercase() {
                buf.push(lc);
            }
        }
    }
}

#[inline]
fn push_u32(buf: &mut String, mut n: u32) {
    if n == 0 {
        buf.push('0');
        return;
    }
    let mut digits = [0u8; 10];
    let mut i = 0;
    while n > 0 {
        digits[i] = b'0' + (n % 10) as u8;
        n /= 10;
        i += 1;
    }
    while i > 0 {
        i -= 1;
        buf.push(digits[i] as char);
    }
}

#[inline]
fn push_usize(buf: &mut String, mut n: usize) {
    if n == 0 {
        buf.push('0');
        return;
    }
    let mut digits = [0u8; 20];
    let mut i = 0;
    while n > 0 {
        digits[i] = b'0' + (n % 10) as u8;
        n /= 10;
        i += 1;
    }
    while i > 0 {
        i -= 1;
        buf.push(digits[i] as char);
    }
}
