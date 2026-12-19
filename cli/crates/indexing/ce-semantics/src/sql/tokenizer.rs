//! Zero-copy multi-dialect SQL tokenizer (ported from C# `SqlTokenizer.cs`).
//!
//! Supports ANSI SQL, PostgreSQL (`"ident"`, `$$dollar$$`), T-SQL (`[ident]`),
//! MySQL/ClickHouse/BigQuery (`` `ident` ``), SQLite, and Oracle PL/SQL.
//! Preserves `QuotedIdentifier` distinction so quoted table names that collide
//! with SQL keywords (e.g. `"order"`, `[group]`, `` `check` ``) are never dropped.

/// Token kind produced by `tokenize_sql`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SqlTokenKind {
    // DML / Query
    Select,
    From,
    Where,
    Join,
    Inner,
    Left,
    Right,
    Full,
    Cross,
    Outer,
    Natural,
    StraightJoin,
    On,
    Using,
    As,
    Insert,
    Into,
    Values,
    Update,
    Set,
    Delete,
    Merge,
    Returning,
    // DDL
    Create,
    Alter,
    Drop,
    Truncate,
    Replace,
    Table,
    View,
    Procedure,
    Proc,
    Function,
    Index,
    Trigger,
    Temporary,
    Temp,
    External,
    Materialized,
    If,
    Not,
    Exists,
    Only,
    Final,
    Sample,
    Lateral,
    Dual,
    // CTE / Calls / Set ops / Control
    With,
    Recursive,
    Exec,
    Execute,
    Call,
    Union,
    Intersect,
    Except,
    Explain,
    Grant,
    Revoke,
    Deny,
    Or,
    Ignore,
    For,
    Fetch,
    // Identifiers & literals
    Identifier,
    QuotedIdentifier,
    StringLiteral,
    Number,
    Parameter,
    // Punctuation
    LParen,
    RParen,
    Comma,
    Semicolon,
    Dot,
    Symbol,
}

/// A single zero-copy SQL token referencing a slice of the original SQL string.
#[derive(Debug, Clone, Copy)]
pub struct SqlToken<'a> {
    pub kind: SqlTokenKind,
    /// Raw token text (for `QuotedIdentifier`, the outer quotes/brackets are stripped).
    pub text: &'a str,
}

const SQL_KW_DML: &[(&[u8], SqlTokenKind)] = &[
    (b"SELECT", SqlTokenKind::Select),
    (b"FROM", SqlTokenKind::From),
    (b"WHERE", SqlTokenKind::Where),
    (b"INSERT", SqlTokenKind::Insert),
    (b"INTO", SqlTokenKind::Into),
    (b"VALUES", SqlTokenKind::Values),
    (b"UPDATE", SqlTokenKind::Update),
    (b"SET", SqlTokenKind::Set),
    (b"DELETE", SqlTokenKind::Delete),
];

const SQL_KW_JOIN: &[(&[u8], SqlTokenKind)] = &[
    (b"JOIN", SqlTokenKind::Join),
    (b"INNER", SqlTokenKind::Inner),
    (b"LEFT", SqlTokenKind::Left),
    (b"RIGHT", SqlTokenKind::Right),
    (b"FULL", SqlTokenKind::Full),
    (b"CROSS", SqlTokenKind::Cross),
    (b"OUTER", SqlTokenKind::Outer),
    (b"NATURAL", SqlTokenKind::Natural),
    (b"STRAIGHT_JOIN", SqlTokenKind::StraightJoin),
];

const SQL_KW_DDL: &[(&[u8], SqlTokenKind)] = &[
    (b"MERGE", SqlTokenKind::Merge),
    (b"RETURNING", SqlTokenKind::Returning),
    (b"CREATE", SqlTokenKind::Create),
    (b"ALTER", SqlTokenKind::Alter),
    (b"DROP", SqlTokenKind::Drop),
    (b"TRUNCATE", SqlTokenKind::Truncate),
    (b"REPLACE", SqlTokenKind::Replace),
    (b"ON", SqlTokenKind::On),
    (b"USING", SqlTokenKind::Using),
];

const SQL_KW_OBJ: &[(&[u8], SqlTokenKind)] = &[
    (b"AS", SqlTokenKind::As),
    (b"TABLE", SqlTokenKind::Table),
    (b"VIEW", SqlTokenKind::View),
    (b"PROCEDURE", SqlTokenKind::Procedure),
    (b"PROC", SqlTokenKind::Proc),
    (b"FUNCTION", SqlTokenKind::Function),
    (b"INDEX", SqlTokenKind::Index),
    (b"TRIGGER", SqlTokenKind::Trigger),
];

const SQL_KW_MOD: &[(&[u8], SqlTokenKind)] = &[
    (b"TEMPORARY", SqlTokenKind::Temporary),
    (b"TEMP", SqlTokenKind::Temp),
    (b"EXTERNAL", SqlTokenKind::External),
    (b"MATERIALIZED", SqlTokenKind::Materialized),
    (b"IF", SqlTokenKind::If),
    (b"NOT", SqlTokenKind::Not),
    (b"EXISTS", SqlTokenKind::Exists),
    (b"ONLY", SqlTokenKind::Only),
    (b"FINAL", SqlTokenKind::Final),
];

const SQL_KW_CTE_PROC: &[(&[u8], SqlTokenKind)] = &[
    (b"SAMPLE", SqlTokenKind::Sample),
    (b"LATERAL", SqlTokenKind::Lateral),
    (b"DUAL", SqlTokenKind::Dual),
    (b"WITH", SqlTokenKind::With),
    (b"RECURSIVE", SqlTokenKind::Recursive),
    (b"EXEC", SqlTokenKind::Exec),
    (b"EXECUTE", SqlTokenKind::Execute),
    (b"CALL", SqlTokenKind::Call),
    (b"FETCH", SqlTokenKind::Fetch),
];

const SQL_KW_SET_DCL: &[(&[u8], SqlTokenKind)] = &[
    (b"UNION", SqlTokenKind::Union),
    (b"INTERSECT", SqlTokenKind::Intersect),
    (b"EXCEPT", SqlTokenKind::Except),
    (b"EXPLAIN", SqlTokenKind::Explain),
    (b"GRANT", SqlTokenKind::Grant),
    (b"REVOKE", SqlTokenKind::Revoke),
    (b"DENY", SqlTokenKind::Deny),
    (b"OR", SqlTokenKind::Or),
    (b"IGNORE", SqlTokenKind::Ignore),
];

#[inline]
fn classify_keyword(word: &str) -> SqlTokenKind {
    // Fast case-insensitive lookup via stack-allocated uppercase buffer for <= 16-byte keywords.
    if word.len() > 16 || !word.is_ascii() {
        return SqlTokenKind::Identifier;
    }
    let mut buf = [0u8; 16];
    for (i, &b) in word.as_bytes().iter().enumerate() {
        buf[i] = b.to_ascii_uppercase();
    }
    let upper = &buf[..word.len()];
    if upper == b"FOR" {
        return SqlTokenKind::For;
    }
    for group in [
        SQL_KW_DML,
        SQL_KW_JOIN,
        SQL_KW_DDL,
        SQL_KW_OBJ,
        SQL_KW_MOD,
        SQL_KW_CTE_PROC,
        SQL_KW_SET_DCL,
    ] {
        for &(kw, kind) in group {
            if upper == kw {
                return kind;
            }
        }
    }
    SqlTokenKind::Identifier
}

/// Tokenizes `sql` into a flat `Vec<SqlToken>` without copying identifier text.
pub fn tokenize_sql(sql: &str) -> Vec<SqlToken<'_>> {
    let bytes = sql.as_bytes();
    let len = bytes.len();
    let mut tokens = Vec::with_capacity((len / 6).max(16));
    let mut i = 0usize;

    while i < len {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }

        // Line comment `-- ...`
        if b == b'-' && i + 1 < len && bytes[i + 1] == b'-' {
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        // Block comment `/* ... */`
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(len);
            continue;
        }

        // Jinja / dbt block comment `{# ... #}` (including `{#- ... -#}`)
        if b == b'{' && i + 1 < len && bytes[i + 1] == b'#' {
            i += 2;
            while i + 1 < len && !(bytes[i] == b'#' && bytes[i + 1] == b'}') {
                i += 1;
            }
            i = (i + 2).min(len);
            continue;
        }

        // BigQuery triple-quoted string literal `"""..."""` or `'''...'''`
        if (b == b'"' || b == b'\'') && i + 2 < len && bytes[i + 1] == b && bytes[i + 2] == b {
            let start = i;
            i += 3;
            while i < len {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                    continue;
                }
                if i + 2 < len && bytes[i] == b && bytes[i + 1] == b && bytes[i + 2] == b {
                    i += 3;
                    break;
                }
                i += 1;
            }
            tokens.push(SqlToken {
                kind: SqlTokenKind::StringLiteral,
                text: &sql[start..i],
            });
            continue;
        }

        // Single-quoted string literal `'...'` (with `''` escape and JS `${...}` interpolation)
        if b == b'\'' {
            let start = i;
            i += 1;
            while i < len {
                if bytes[i] == b'$' && i + 1 < len && bytes[i + 1] == b'{' {
                    i += 2;
                    let mut depth = 1usize;
                    while i < len && depth > 0 {
                        let ch = bytes[i];
                        if ch == b'\'' || ch == b'"' {
                            let q = ch;
                            i += 1;
                            while i < len && bytes[i] != q {
                                if bytes[i] == b'\\' && i + 1 < len {
                                    i += 2;
                                } else {
                                    i += 1;
                                }
                            }
                            if i < len {
                                i += 1;
                            }
                            continue;
                        }
                        if ch == b'{' {
                            depth += 1;
                        } else if ch == b'}' {
                            depth -= 1;
                        }
                        i += 1;
                    }
                    continue;
                }
                if bytes[i] == b'\'' {
                    if i + 1 < len && bytes[i + 1] == b'\'' {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                    continue;
                }
                i += 1;
            }
            tokens.push(SqlToken {
                kind: SqlTokenKind::StringLiteral,
                text: &sql[start..i],
            });
            continue;
        }

        // PostgreSQL dollar-quoted string `$$...$$` or `$tag$...$tag$`
        if b == b'$' {
            let mut tag_end = i + 1;
            if tag_end < len && (bytes[tag_end].is_ascii_alphabetic() || bytes[tag_end] == b'_') {
                tag_end += 1;
                while tag_end < len
                    && (bytes[tag_end].is_ascii_alphanumeric() || bytes[tag_end] == b'_')
                {
                    tag_end += 1;
                }
            }
            if tag_end < len && bytes[tag_end] == b'$' {
                let delim = &bytes[i..=tag_end];
                let start = i;
                i = tag_end + 1;
                while i + delim.len() <= len && &bytes[i..i + delim.len()] != delim {
                    i += 1;
                }
                i = (i + delim.len()).min(len);
                tokens.push(SqlToken {
                    kind: SqlTokenKind::StringLiteral,
                    text: &sql[start..i],
                });
                continue;
            }
        }

        // Double-quoted identifier `"ident"` or BigQuery double-quoted string `"SELECT ..."`
        if b == b'"' {
            let full_start = i;
            let start = i + 1;
            i += 1;
            while i < len {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    if i + 1 < len && bytes[i + 1] == b'"' {
                        i += 2;
                        continue;
                    }
                    break;
                }
                i += 1;
            }
            let end = i;
            if i < len && bytes[i] == b'"' {
                i += 1;
            }
            let inner = &sql[start..end];
            if inner.contains(';')
                || inner.contains('\n')
                || inner.contains('\r')
                || inner.contains('(')
                || inner.split_ascii_whitespace().count() >= 3
            {
                tokens.push(SqlToken {
                    kind: SqlTokenKind::StringLiteral,
                    text: &sql[full_start..i],
                });
            } else {
                tokens.push(SqlToken {
                    kind: SqlTokenKind::QuotedIdentifier,
                    text: inner,
                });
            }
            continue;
        }

        // Escaped double-quoted identifier `\"ident\"` inside host-language string literals
        if b == b'\\' && i + 1 < len && bytes[i + 1] == b'"' {
            let start = i + 2;
            i += 2;
            while i < len {
                if bytes[i] == b'\\' && i + 1 < len && bytes[i + 1] == b'"' {
                    break;
                }
                if bytes[i] == b'"' {
                    break;
                }
                i += 1;
            }
            let end = i;
            if i + 1 < len && bytes[i] == b'\\' && bytes[i + 1] == b'"' {
                i += 2;
            } else if i < len && bytes[i] == b'"' {
                i += 1;
            }
            let inner = &sql[start..end];
            if !inner.is_empty()
                && !inner.contains('\n')
                && !inner.contains(';')
                && inner.split_ascii_whitespace().count() < 3
            {
                tokens.push(SqlToken {
                    kind: SqlTokenKind::QuotedIdentifier,
                    text: inner,
                });
            } else {
                tokens.push(SqlToken {
                    kind: SqlTokenKind::StringLiteral,
                    text: inner,
                });
            }
            continue;
        }

        // JS template-literal escaped backtick `` \`ident\` `` -> unescape and read QuotedIdentifier
        if b == b'\\' && i + 1 < len && bytes[i + 1] == b'`' {
            let start = i + 2;
            i += 2;
            while i < len {
                if bytes[i] == b'\\' && i + 1 < len && bytes[i + 1] == b'`' {
                    break;
                }
                if bytes[i] == b'`' {
                    break;
                }
                i += 1;
            }
            let end = i;
            if i + 1 < len && bytes[i] == b'\\' && bytes[i + 1] == b'`' {
                i += 2;
            } else if i < len && bytes[i] == b'`' {
                i += 1;
            }
            tokens.push(SqlToken {
                kind: SqlTokenKind::QuotedIdentifier,
                text: &sql[start..end],
            });
            continue;
        }

        // Backtick-quoted identifier `` `ident` `` (MySQL / BigQuery / ClickHouse)
        if b == b'`' {
            let start = i + 1;
            i += 1;
            while i < len && bytes[i] != b'`' {
                if bytes[i] == b'\\' && i + 1 < len && bytes[i + 1] == b'`' {
                    break;
                }
                i += 1;
            }
            let end = i;
            if i + 1 < len && bytes[i] == b'\\' && bytes[i + 1] == b'`' {
                i += 2;
            } else if i < len && bytes[i] == b'`' {
                i += 1;
            }
            tokens.push(SqlToken {
                kind: SqlTokenKind::QuotedIdentifier,
                text: &sql[start..end],
            });
            continue;
        }

        // Bracket-quoted identifier `[ident]` (T-SQL / SQLite)
        if b == b'[' {
            let start = i + 1;
            i += 1;
            while i < len && bytes[i] != b']' {
                i += 1;
            }
            let end = i;
            if i < len && bytes[i] == b']' {
                i += 1;
            }
            tokens.push(SqlToken {
                kind: SqlTokenKind::QuotedIdentifier,
                text: &sql[start..end],
            });
            continue;
        }

        // JS/TS template interpolation `${...}` -> skip balanced `{...}` as a single Parameter token
        if b == b'$' && i + 1 < len && bytes[i + 1] == b'{' {
            let start = i;
            i += 2;
            let mut depth = 1usize;
            while i < len && depth > 0 {
                let ch = bytes[i];
                if ch == b'\'' || ch == b'"' {
                    let q = ch;
                    i += 1;
                    while i < len && bytes[i] != q {
                        if bytes[i] == b'\\' && i + 1 < len {
                            i += 2;
                        } else {
                            i += 1;
                        }
                    }
                    if i < len {
                        i += 1;
                    }
                    continue;
                }
                if ch == b'{' {
                    depth += 1;
                } else if ch == b'}' {
                    depth -= 1;
                }
                i += 1;
            }
            tokens.push(SqlToken {
                kind: SqlTokenKind::Parameter,
                text: &sql[start..i],
            });
            continue;
        }

        // Bound parameter `@param`, `:param`, `$1`, `?`
        if b == b'@' || b == b'?' || (b == b':' && i + 1 < len && bytes[i + 1] != b':') || b == b'$' {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            tokens.push(SqlToken {
                kind: SqlTokenKind::Parameter,
                text: &sql[start..i],
            });
            continue;
        }

        // Number literal
        if b.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.') {
                i += 1;
            }
            tokens.push(SqlToken {
                kind: SqlTokenKind::Number,
                text: &sql[start..i],
            });
            continue;
        }

        // Identifier or keyword (also supports T-SQL `#temp` tables)
        if b.is_ascii_alphabetic() || b == b'_' || b == b'#' {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'$') {
                i += 1;
            }
            let word = &sql[start..i];
            let kind = if b == b'#' {
                SqlTokenKind::Identifier
            } else {
                classify_keyword(word)
            };
            tokens.push(SqlToken { kind, text: word });
            continue;
        }

        // Non-ASCII UTF-8 character: advance by full UTF-8 char length safely.
        if b >= 0x80 {
            let step = sql[i..].chars().next().map_or(1, char::len_utf8);
            i += step;
            continue;
        }

        // Punctuation & symbols
        let kind = match b {
            b'(' => SqlTokenKind::LParen,
            b')' => SqlTokenKind::RParen,
            b',' => SqlTokenKind::Comma,
            b';' => SqlTokenKind::Semicolon,
            b'.' => SqlTokenKind::Dot,
            _ => SqlTokenKind::Symbol,
        };
        tokens.push(SqlToken {
            kind,
            text: &sql[i..i + 1],
        });
        i += 1;
    }

    tokens
}
