use std::borrow::Cow;
use std::fmt::Write as _;

use ce_ontology::RelationshipKind;
use rustc_hash::FxHashSet;

/// Rewrites string-literal relationship kind filters emitted by `cypher-sql`
/// (`<edge_alias>.kind = 'CALLS'` or `<edge_alias>.kind IN ('CALLS', 'DEPENDS_ON')`)
/// into `graph.db` v7 integer `edges.kind` predicates (`<edge_alias>.kind = 42`).
///
/// Only aliases bound to the `edges` table (`FROM edges <alias>` / `JOIN edges <alias>`)
/// are rewritten, leaving node predicates and string literals completely untouched.
/// Returns `Cow::Borrowed` with zero allocations when no rewrite is needed.
pub fn rewrite_edge_kind_literals(sql: &str) -> Cow<'_, str> {
    if !sql.contains(".kind") || !sql.contains("edges") {
        return Cow::Borrowed(sql);
    }

    let edge_aliases = collect_edge_aliases(sql);
    if edge_aliases.is_empty() {
        return Cow::Borrowed(sql);
    }

    let bytes = sql.as_bytes();
    let len = bytes.len();
    let mut out: Option<String> = None;
    let mut last_copied = 0usize;
    let mut i = 0usize;

    while i < len {
        let b = bytes[i];

        // Skip string literals verbatim.
        if b == b'\'' {
            i += 1;
            while i < len {
                if bytes[i] == b'\'' {
                    if i + 1 < len && bytes[i + 1] == b'\'' {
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

        // Look for `<alias>.kind` where `<alias>` is a known `edges` table alias.
        if b.is_ascii_alphabetic() || b == b'_' || b == b'"' {
            let ident_start = i;
            let alias = if b == b'"' {
                i += 1;
                let inner_start = i;
                while i < len && bytes[i] != b'"' {
                    i += 1;
                }
                let inner = &sql[inner_start..i];
                if i < len {
                    i += 1;
                }
                inner
            } else {
                while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                &sql[ident_start..i]
            };

            if edge_aliases.contains(alias) && sql[i..].starts_with(".kind") {
                let after_kind = i + ".kind".len();
                // Ensure `.kind` is not a prefix of `.kind_something`.
                if after_kind < len
                    && (bytes[after_kind].is_ascii_alphanumeric() || bytes[after_kind] == b'_')
                {
                    continue;
                }

                let mut p = skip_ws(bytes, after_kind);

                // Case 1: `<alias>.kind = 'LABEL'`
                if p < len && bytes[p] == b'=' {
                    let eq_end = skip_ws(bytes, p + 1);
                    if let Some((label, lit_end)) = parse_sql_string_literal(sql, eq_end)
                        && let Some(rel_kind) = RelationshipKind::from_label(label)
                            && rel_kind != RelationshipKind::Unspecified {
                                let buf = out.get_or_insert_with(|| String::with_capacity(sql.len()));
                                buf.push_str(&sql[last_copied..eq_end]);
                                let _ = write!(buf, "{}", rel_kind.id());
                                last_copied = lit_end;
                                i = lit_end;
                                continue;
                            }
                }
                // Case 2: `<alias>.kind IN ('LABEL1', 'LABEL2', ...)`
                else if p + 2 <= len
                    && bytes[p].eq_ignore_ascii_case(&b'I')
                    && bytes[p + 1].eq_ignore_ascii_case(&b'N')
                    && (p + 2 == len || !bytes[p + 2].is_ascii_alphanumeric())
                {
                    p = skip_ws(bytes, p + 2);
                    if p < len && bytes[p] == b'(' {
                        let list_start = p + 1;
                        if let Some((ids, close_paren_end)) = parse_rel_in_list(sql, list_start) {
                            let buf = out.get_or_insert_with(|| String::with_capacity(sql.len()));
                            buf.push_str(&sql[last_copied..list_start]);
                            for (idx, id) in ids.iter().enumerate() {
                                if idx > 0 {
                                    buf.push_str(", ");
                                }
                                let _ = write!(buf, "{id}");
                            }
                            buf.push(')');
                            last_copied = close_paren_end;
                            i = close_paren_end;
                            continue;
                        }
                    }
                }
            }
            continue;
        }

        i += 1;
    }

    match out {
        None => Cow::Borrowed(sql),
        Some(mut buf) => {
            buf.push_str(&sql[last_copied..]);
            Cow::Owned(buf)
        }
    }
}

/// Collects table aliases bound to the `edges` table (e.g. `FROM edges e`, `JOIN edges _r0`, `JOIN edges AS "r"`).
fn collect_edge_aliases(sql: &str) -> FxHashSet<&str> {
    let mut aliases = FxHashSet::default();
    let bytes = sql.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    while i < len {
        if bytes[i] == b'\'' {
            i += 1;
            while i < len {
                if bytes[i] == b'\'' {
                    if i + 1 < len && bytes[i + 1] == b'\'' {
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

        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &sql[start..i];
            if word.eq_ignore_ascii_case("FROM") || word.eq_ignore_ascii_case("JOIN") {
                let p = skip_ws(bytes, i);
                if let Some((table_name, after_table)) = read_ident(sql, p)
                    && table_name.eq_ignore_ascii_case("edges") {
                        let mut p2 = skip_ws(bytes, after_table);
                        if let Some((maybe_as, after_as)) = read_ident(sql, p2) {
                            if maybe_as.eq_ignore_ascii_case("AS") {
                                p2 = skip_ws(bytes, after_as);
                                if let Some((alias, _)) = read_ident(sql, p2) {
                                    aliases.insert(alias);
                                }
                            } else if !is_sql_clause_keyword(maybe_as) {
                                aliases.insert(maybe_as);
                            }
                        }
                    }
            }
            continue;
        }

        i += 1;
    }

    aliases
}

#[inline]
fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

fn read_ident(sql: &str, start: usize) -> Option<(&str, usize)> {
    let bytes = sql.as_bytes();
    if start >= bytes.len() {
        return None;
    }
    if bytes[start] == b'"' {
        let inner_start = start + 1;
        let mut i = inner_start;
        while i < bytes.len() && bytes[i] != b'"' {
            i += 1;
        }
        if i < bytes.len() {
            return Some((&sql[inner_start..i], i + 1));
        }
        return None;
    }
    if bytes[start].is_ascii_alphabetic() || bytes[start] == b'_' {
        let mut i = start + 1;
        while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
            i += 1;
        }
        return Some((&sql[start..i], i));
    }
    None
}

fn parse_sql_string_literal(sql: &str, start: usize) -> Option<(&str, usize)> {
    let bytes = sql.as_bytes();
    if start >= bytes.len() || bytes[start] != b'\'' {
        return None;
    }
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == b'\'' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                return None; // escaped quote not a rel kind
            }
            return Some((&sql[start + 1..i], i + 1));
        }
        i += 1;
    }
    None
}

fn parse_rel_in_list(sql: &str, start: usize) -> Option<(Vec<i32>, usize)> {
    let bytes = sql.as_bytes();
    let mut p = skip_ws(bytes, start);
    let mut ids = Vec::new();

    loop {
        let (label, next) = parse_sql_string_literal(sql, p)?;
        let rel_kind = RelationshipKind::from_label(label)?;
        if rel_kind == RelationshipKind::Unspecified {
            return None;
        }
        ids.push(rel_kind.id());
        p = skip_ws(bytes, next);
        if p < bytes.len() && bytes[p] == b',' {
            p = skip_ws(bytes, p + 1);
            continue;
        }
        if p < bytes.len() && bytes[p] == b')' {
            return Some((ids, p + 1));
        }
        return None;
    }
}

#[inline]
fn is_sql_clause_keyword(word: &str) -> bool {
    word.eq_ignore_ascii_case("ON")
        || word.eq_ignore_ascii_case("WHERE")
        || word.eq_ignore_ascii_case("JOIN")
        || word.eq_ignore_ascii_case("LEFT")
        || word.eq_ignore_ascii_case("INNER")
        || word.eq_ignore_ascii_case("CROSS")
        || word.eq_ignore_ascii_case("GROUP")
        || word.eq_ignore_ascii_case("ORDER")
        || word.eq_ignore_ascii_case("LIMIT")
        || word.eq_ignore_ascii_case("UNION")
}

#[cfg(test)]
#[path = "sql_rewrite_tests.rs"]
mod tests;
