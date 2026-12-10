use crate::error::{Result, StorageError};

/// Forbidden top-level Cypher mutation keywords (case-insensitive ASCII).
const FORBIDDEN_CYPHER_KEYWORDS: &[&[u8]] = &[
    b"CREATE",
    b"MERGE",
    b"DELETE",
    b"DETACH",
    b"SET",
    b"REMOVE",
    b"DROP",
    b"LOAD",
    b"FOREACH",
    b"ALTER",
    b"TRUNCATE",
];

/// Forbidden SQL mutation / DDL keywords when executing read-only SQL.
const FORBIDDEN_SQL_KEYWORDS: &[&[u8]] = &[
    b"INSERT",
    b"UPDATE",
    b"DELETE",
    b"REPLACE",
    b"DROP",
    b"ALTER",
    b"CREATE",
    b"ATTACH",
    b"DETACH",
    b"VACUUM",
    b"REINDEX",
    b"PRAGMA",
];

/// Validates that a Cypher query is strictly read-only (no write/mutation clauses).
///
/// Uses a zero-allocation ASCII scanner that skips single/double-quoted strings,
/// backtick-quoted identifiers, and `//` or `/* ... */` comments.
pub fn validate_read_only_cypher(query: &str) -> Result<()> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Err(StorageError::InvalidQuery("empty Cypher query".to_string()));
    }
    scan_forbidden_keywords(trimmed.as_bytes(), FORBIDDEN_CYPHER_KEYWORDS, true)
}

/// Validates that a raw SQL query is strictly read-only (`SELECT` / `WITH` / `EXPLAIN`).
pub fn validate_read_only_sql(sql: &str) -> Result<()> {
    let trimmed = sql.trim();
    if trimmed.is_empty() {
        return Err(StorageError::InvalidQuery("empty SQL query".to_string()));
    }
    scan_forbidden_keywords(trimmed.as_bytes(), FORBIDDEN_SQL_KEYWORDS, false)
}

fn scan_forbidden_keywords(
    bytes: &[u8],
    forbidden: &[&[u8]],
    is_cypher: bool,
) -> Result<()> {
    let len = bytes.len();
    let mut i = 0;

    while i < len {
        let b = bytes[i];

        // Skip single-quoted or double-quoted string literals and backtick identifiers.
        if b == b'\'' || b == b'"' || b == b'`' {
            let quote = b;
            i += 1;
            while i < len {
                if is_cypher && bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                    continue;
                }
                if bytes[i] == quote {
                    if i + 1 < len && bytes[i + 1] == quote {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }

        // Skip line comments (`//` in Cypher, `--` in SQL).
        if (is_cypher && b == b'/' && i + 1 < len && bytes[i + 1] == b'/')
            || (!is_cypher && b == b'-' && i + 1 < len && bytes[i + 1] == b'-')
        {
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        // Skip block comments (`/* ... */`).
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(len);
            continue;
        }

        // Scan ASCII word tokens onto a stack buffer (0 heap allocations).
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            let mut buf = [0u8; 16];
            let mut wlen = 0usize;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                if wlen < buf.len() {
                    buf[wlen] = bytes[i].to_ascii_uppercase();
                }
                wlen += 1;
                i += 1;
            }

            // Skip property access like `n.set` or `:CREATE` (preceded by `.` or `:`).
            let prev_non_ws = find_prev_non_ws(bytes, start);
            if matches!(prev_non_ws, Some(b'.' | b':' | b'$' | b'@')) {
                continue;
            }

            if wlen <= buf.len() {
                let word = &buf[..wlen];
                // Allow `OFFSET` (already distinct) and `SET` only when not preceded by `.`
                // In Cypher, `SET` is always a mutation clause outside property names/strings.
                for &kw in forbidden {
                    if word == kw {
                        let kw_str = std::str::from_utf8(kw).unwrap_or("MUTATION");
                        return Err(StorageError::ReadOnlyViolation(format!(
                            "forbidden write keyword '{kw_str}' in read-only query"
                        )));
                    }
                }
            }
            continue;
        }

        i += 1;
    }

    Ok(())
}

#[inline]
fn find_prev_non_ws(bytes: &[u8], mut idx: usize) -> Option<u8> {
    while idx > 0 {
        idx -= 1;
        let b = bytes[idx];
        if !b.is_ascii_whitespace() {
            return Some(b);
        }
    }
    None
}

#[cfg(test)]
#[path = "security_tests.rs"]
mod tests;
