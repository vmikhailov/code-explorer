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

/// Deterministic `Endpoint` node ID: `ws:ep:<project>:<method>:<route>` (omits `<project>:` when empty or `"default"`).
pub fn endpoint_id(project: &str, method: &str, route: &str) -> String {
    let mut s = String::with_capacity(8 + project.len() + method.len() + route.len());
    s.push_str("ws:ep:");
    if !project.is_empty() && project != "default" {
        s.push_str(project);
        s.push(':');
    }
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

/// Deterministic `Table` node ID: `ws:tbl:<table_lower>` (matching C# `EndpointSemanticAnalyzer` / `SemanticTargetGrounder`).
pub fn table_id(table_name: &str) -> String {
    let mut s = String::with_capacity(7 + table_name.len());
    s.push_str("ws:tbl:");
    push_ascii_lower(&mut s, table_name);
    s
}

/// Deterministic `Procedure` node ID: `ws:proc:<proc_lower>` (matching C# `SemanticTargetGrounder`).
pub fn procedure_id(proc_name: &str) -> String {
    let mut s = String::with_capacity(8 + proc_name.len());
    s.push_str("ws:proc:");
    push_ascii_lower(&mut s, proc_name);
    s
}

/// Deterministic `Table` node ID with optional explicit SQL schema:
/// returns `ws:tbl:<table_lower>` when `schema` is `None`/empty, or
/// `ws:db:default:<schema_lower>:ds:<schema_lower>:tbl:<table_lower>` when schema-qualified.
pub fn table_id_with_schema(schema: Option<&str>, table_name: &str) -> String {
    let Some(sch) = schema.filter(|s| !s.is_empty()) else {
        return table_id(table_name);
    };
    let mut s = String::with_capacity(23 + sch.len() * 2 + table_name.len());
    s.push_str("ws:db:default:");
    push_ascii_lower(&mut s, sch);
    s.push_str(":ds:");
    push_ascii_lower(&mut s, sch);
    s.push_str(":tbl:");
    push_ascii_lower(&mut s, table_name);
    s
}

/// Deterministic `.sql` file `DataSet` node ID: `ws:file:<rel_path>:dataset:<schema_lower>`.
pub fn sql_file_dataset_id(rel_path: &str, schema: &str) -> String {
    let norm = normalize_path_cow(rel_path);
    let sch = if schema.is_empty() { "dbo" } else { schema };
    let mut s = String::with_capacity(17 + norm.len() + sch.len());
    s.push_str("ws:file:");
    s.push_str(&norm);
    s.push_str(":dataset:");
    push_ascii_lower(&mut s, sch);
    s
}

/// Deterministic `.sql` file `Table` node ID: `<dataset_id>:table:<table_lower>`.
pub fn sql_file_table_id(dataset_id: &str, table_name: &str) -> String {
    let mut s = String::with_capacity(7 + dataset_id.len() + table_name.len());
    s.push_str(dataset_id);
    s.push_str(":table:");
    push_ascii_lower(&mut s, table_name);
    s
}

/// Deterministic `.sql` file `Procedure` node ID: `<dataset_id>:procedure:<proc_lower>`.
pub fn sql_file_procedure_id(dataset_id: &str, proc_name: &str) -> String {
    let mut s = String::with_capacity(11 + dataset_id.len() + proc_name.len());
    s.push_str(dataset_id);
    s.push_str(":procedure:");
    push_ascii_lower(&mut s, proc_name);
    s
}

/// Deterministic `.sql` file `Query` node ID: `<parent_id>:query:<index>`.
pub fn sql_file_query_id(parent_id: &str, index: usize) -> String {
    let mut s = String::with_capacity(12 + parent_id.len());
    s.push_str(parent_id);
    s.push_str(":query:");
    push_usize(&mut s, index);
    s
}

/// Deterministic `Query` node ID: `ws:sym:<rel_path>:Query:<id_name>`,
/// truncating `name` > 80 chars or containing CR/LF to `<first_48_chars>_<sha256_6bytes_hex>`
/// (matching C# `EndpointSemanticAnalyzer.cs:73`).
pub fn query_id(rel_path: &str, name: &str) -> String {
    if name.chars().count() > 80 || name.contains('\n') || name.contains('\r') {
        let prefix_raw: String = name
            .chars()
            .take(48)
            .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
            .collect();
        let prefix = prefix_raw.trim();
        let hash6 = sha256_first_6_bytes_hex(name.as_bytes());
        let id_name = format!("{prefix}_{hash6}");
        symbol_id(rel_path, NodeKind::Query, &id_name)
    } else {
        symbol_id(rel_path, NodeKind::Query, name)
    }
}

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

fn sha256_first_6_bytes_hex(data: &[u8]) -> String {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let bit_len = (data.len() as u64) * 8;
    let mut msg = Vec::with_capacity((data.len() + 9).div_ceil(64) * 64);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for i in 0..16 {
            let b = &chunk[i * 4..i * 4 + 4];
            w[i] = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let b0 = h[0].to_be_bytes();
    let b1 = h[1].to_be_bytes();
    format!(
        "{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b0[0], b0[1], b0[2], b0[3], b1[0], b1[1]
    )
}

/// Canonicalizes a database engine name to C# display casing (`"clickhouse"` -> `"ClickHouse"`, etc.).
#[inline]
pub fn canonical_db_engine_name(engine: &str) -> Option<&'static str> {
    ce_ontology::DatabaseEngineKind::from_label(engine).map(ce_ontology::DatabaseEngineKind::as_str)
}

/// Infers canonical `db_type` (`"relational"`, `"analytics"`, `"cache"`, `"document"`, `"search"`)
/// from a database engine name via the pure `DatabaseEngineKind` ontology enum.
#[inline]
pub fn infer_db_type(engine: &str) -> &'static str {
    ce_ontology::DatabaseEngineKind::from_label(engine)
        .map_or(
            ce_ontology::DatabaseCategoryKind::Relational,
            ce_ontology::DatabaseEngineKind::category,
        )
        .as_str()
}

/// Deterministic `Database` node ID: `ws:db:<db_type>:<engine_lower>:<name_lower>`
/// (or `ws:db:<db_type>:<engine_lower>` when `name` is empty or `"default"`).
/// Strips any redundant `<engine>.` prefix from `name` so `PostgreSQL.sources` and `sources`
/// produce the exact same canonical ID.
pub fn database_id(engine: &str, name: &str) -> String {
    database_id_typed(infer_db_type(engine), engine, name)
}

/// Deterministic `Database` node ID with explicit `db_type`.
pub fn database_id_typed(db_type: &str, engine: &str, name: &str) -> String {
    let clean_name = if name.len() > engine.len()
        && name.as_bytes()[engine.len()] == b'.'
        && name.as_bytes()[..engine.len()].eq_ignore_ascii_case(engine.as_bytes())
    {
        &name[engine.len() + 1..]
    } else if name.eq_ignore_ascii_case(engine) {
        ""
    } else {
        name
    };
    let omit_schema = clean_name.is_empty() || clean_name.eq_ignore_ascii_case("default");
    let mut s = String::with_capacity(8 + db_type.len() + engine.len() + clean_name.len());
    s.push_str("ws:db:");
    push_ascii_lower(&mut s, db_type);
    s.push(':');
    push_ascii_lower(&mut s, engine);
    if !omit_schema {
        s.push(':');
        push_ascii_lower(&mut s, clean_name);
    }
    s
}

/// Deterministic `DataSet` node ID: `ws:ds:<provider_lower>:<name_lower>`.
pub fn dataset_id(provider: &str, name: &str) -> String {
    let mut s = String::with_capacity(8 + provider.len() + name.len());
    s.push_str("ws:ds:");
    push_ascii_lower(&mut s, provider);
    s.push(':');
    push_ascii_lower(&mut s, name);
    s
}

/// Deterministic `Topic` node ID: `ws:top:<broker_lower>:<name>` (matching C# `OntologyConstants.IdPrefixes.Topic`).
pub fn topic_id(broker: &str, name: &str) -> String {
    let mut s = String::with_capacity(8 + broker.len() + name.len());
    s.push_str("ws:top:");
    push_ascii_lower(&mut s, broker);
    s.push(':');
    s.push_str(name);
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

/// Deterministic module/workload node ID matching C# `OntologyConstants.IdPrefixes`
/// (`ws:s:<lower>`, `ws:app:<lower>`, `ws:w:<lower>`, `ws:cli:<lower>`, `ws:lib:<lower>`, `ws:suite:<lower>`).
pub fn module_id(role: NodeKind, name: &str) -> String {
    let prefix = match role {
        NodeKind::Service => "ws:s:",
        NodeKind::App => "ws:app:",
        NodeKind::Worker => "ws:w:",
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
