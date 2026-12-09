//! Zero-copy HCL2 lexer supporting `#`, `//`, and `/* ... */` comments,
//! `<<EOF` / `<<-EOF` heredocs, quoted strings with nested `${...}` / `%{...}`
//! interpolation depth tracking, numbers, identifiers, and operators.

use std::borrow::Cow;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    Identifier,
    StringLiteral,
    HeredocLiteral,
    Number,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    LParen,
    RParen,
    Equals,
    FatArrow,
    Ellipsis,
    Comma,
    Dot,
    Colon,
    Question,
    Operator,
    Unknown,
}

#[derive(Debug, Clone, Copy)]
pub struct Token<'a> {
    pub kind: TokenKind,
    pub lexeme: &'a str,
    pub line: u32,
}

/// Tokenizes HCL2 source into a flat vector of zero-copy tokens.
pub fn tokenize(src: &str) -> Vec<Token<'_>> {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut tokens = Vec::with_capacity(len / 8 + 16);
    let mut i = 0usize;
    let mut line = 1u32;

    while i < len {
        let b = bytes[i];

        // 1. Whitespace
        if b.is_ascii_whitespace() {
            if b == b'\n' {
                line += 1;
            }
            i += 1;
            continue;
        }

        // 2. `#` line comment
        if b == b'#' {
            i += 1;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        // 3. `//` line comment or `/* ... */` block comment
        if b == b'/' && i + 1 < len {
            if bytes[i + 1] == b'/' {
                i += 2;
                while i < len && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            if bytes[i + 1] == b'*' {
                i += 2;
                while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    if bytes[i] == b'\n' {
                        line += 1;
                    }
                    i += 1;
                }
                if i + 1 < len {
                    i += 2;
                } else {
                    i = len;
                }
                continue;
            }
        }

        // 4. Heredoc `<<MARKER` or `<<-MARKER`
        if b == b'<' && i + 2 < len && bytes[i + 1] == b'<'
            && let Some((end, added_lines)) = scan_heredoc(src, i) {
                tokens.push(Token {
                    kind: TokenKind::HeredocLiteral,
                    lexeme: &src[i..end],
                    line,
                });
                line += added_lines;
                i = end;
                continue;
            }

        // 5. Quoted string with nested `${...}` / `%{...}` interpolation tracking
        if b == b'"' {
            let (end, added_lines) = scan_quoted_string(bytes, i);
            tokens.push(Token {
                kind: TokenKind::StringLiteral,
                lexeme: &src[i..end],
                line,
            });
            line += added_lines;
            i = end;
            continue;
        }

        // 6. Multi-char punctuation & operators
        if b == b'=' && i + 1 < len && bytes[i + 1] == b'>' {
            tokens.push(Token {
                kind: TokenKind::FatArrow,
                lexeme: &src[i..i + 2],
                line,
            });
            i += 2;
            continue;
        }
        if b == b'.' && i + 2 < len && bytes[i + 1] == b'.' && bytes[i + 2] == b'.' {
            tokens.push(Token {
                kind: TokenKind::Ellipsis,
                lexeme: &src[i..i + 3],
                line,
            });
            i += 3;
            continue;
        }
        if i + 1 < len {
            let pair = (b, bytes[i + 1]);
            if matches!(
                pair,
                (b'=', b'=')
                    | (b'!', b'=')
                    | (b'<', b'=')
                    | (b'>', b'=')
                    | (b'&', b'&')
                    | (b'|', b'|')
            ) {
                tokens.push(Token {
                    kind: TokenKind::Operator,
                    lexeme: &src[i..i + 2],
                    line,
                });
                i += 2;
                continue;
            }
        }

        // 7. Single-char punctuation & operators
        let single_kind = match b {
            b'{' => Some(TokenKind::LBrace),
            b'}' => Some(TokenKind::RBrace),
            b'[' => Some(TokenKind::LBracket),
            b']' => Some(TokenKind::RBracket),
            b'(' => Some(TokenKind::LParen),
            b')' => Some(TokenKind::RParen),
            b'=' => Some(TokenKind::Equals),
            b',' => Some(TokenKind::Comma),
            b'.' => Some(TokenKind::Dot),
            b':' => Some(TokenKind::Colon),
            b'?' => Some(TokenKind::Question),
            b'+' | b'-' | b'*' | b'/' | b'%' | b'!' | b'<' | b'>' => Some(TokenKind::Operator),
            _ => None,
        };
        if let Some(kind) = single_kind {
            tokens.push(Token {
                kind,
                lexeme: &src[i..i + 1],
                line,
            });
            i += 1;
            continue;
        }

        // 8. Number literal
        if b.is_ascii_digit() {
            let start = i;
            while i < len && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i + 1 < len && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
                i += 1;
                while i < len && bytes[i].is_ascii_digit() {
                    i += 1;
                }
            }
            if i < len && (bytes[i] == b'e' || bytes[i] == b'E') {
                let save = i;
                i += 1;
                if i < len && (bytes[i] == b'+' || bytes[i] == b'-') {
                    i += 1;
                }
                if i < len && bytes[i].is_ascii_digit() {
                    while i < len && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                } else {
                    i = save;
                }
            }
            tokens.push(Token {
                kind: TokenKind::Number,
                lexeme: &src[start..i],
                line,
            });
            continue;
        }

        // 9. Identifier: `[A-Za-z_][A-Za-z0-9_-]*` (plus non-ASCII UTF-8 letters)
        if b.is_ascii_alphabetic() || b == b'_' || b >= 0x80 {
            let start = i;
            if b < 0x80 {
                i += 1;
            } else if let Some(ch) = src[i..].chars().next() {
                if !ch.is_alphabetic() {
                    let end = i + ch.len_utf8();
                    tokens.push(Token {
                        kind: TokenKind::Unknown,
                        lexeme: &src[i..end],
                        line,
                    });
                    i = end;
                    continue;
                }
                i += ch.len_utf8();
            }
            while i < len {
                let c = bytes[i];
                if c.is_ascii_alphanumeric() || c == b'_' || c == b'-' {
                    i += 1;
                } else if c >= 0x80 {
                    if let Some(ch) = src[i..].chars().next() {
                        if ch.is_alphanumeric() {
                            i += ch.len_utf8();
                        } else {
                            break;
                        }
                    } else {
                        break;
                    }
                } else {
                    break;
                }
            }
            tokens.push(Token {
                kind: TokenKind::Identifier,
                lexeme: &src[start..i],
                line,
            });
            continue;
        }

        // 10. Unknown character fallback
        let ch_len = src[i..].chars().next().map_or(1, char::len_utf8);
        tokens.push(Token {
            kind: TokenKind::Unknown,
            lexeme: &src[i..i + ch_len],
            line,
        });
        i += ch_len;
    }

    tokens
}

fn scan_quoted_string(bytes: &[u8], start: usize) -> (usize, u32) {
    let len = bytes.len();
    let mut i = start + 1;
    let mut interp_depth = 0u32;
    let mut added_lines = 0u32;

    while i < len {
        let ch = bytes[i];
        i += 1;

        if ch == b'\n' {
            added_lines += 1;
        }

        if ch == b'\\' {
            if i < len {
                if bytes[i] == b'\n' {
                    added_lines += 1;
                }
                i += 1;
            }
            continue;
        }

        if (ch == b'$' || ch == b'%') && i < len {
            let next = bytes[i];
            if next == ch {
                i += 1;
                continue;
            }
            if next == b'{' {
                interp_depth += 1;
                i += 1;
                continue;
            }
        }

        if interp_depth > 0 {
            if ch == b'{' {
                interp_depth += 1;
            } else if ch == b'}' {
                interp_depth -= 1;
            } else if ch == b'"' {
                // Consume inner quoted string inside `${ ... }`
                while i < len {
                    let inner = bytes[i];
                    i += 1;
                    if inner == b'\n' {
                        added_lines += 1;
                    }
                    if inner == b'\\' && i < len {
                        if bytes[i] == b'\n' {
                            added_lines += 1;
                        }
                        i += 1;
                    } else if inner == b'"' {
                        break;
                    }
                }
            }
            continue;
        }

        if ch == b'"' {
            return (i, added_lines);
        }
    }

    (i, added_lines)
}

fn scan_heredoc(src: &str, start: usize) -> Option<(usize, u32)> {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut cursor = start + 2;
    if cursor < len && bytes[cursor] == b'-' {
        cursor += 1;
    }

    let marker_start = cursor;
    while cursor < len
        && (bytes[cursor].is_ascii_alphanumeric() || bytes[cursor] == b'_' || bytes[cursor] == b'-')
    {
        cursor += 1;
    }
    if cursor == marker_start {
        return None;
    }

    let marker = &src[marker_start..cursor];
    let mut added_lines = 0u32;

    while cursor < len && bytes[cursor] != b'\n' {
        cursor += 1;
    }
    if cursor < len && bytes[cursor] == b'\n' {
        cursor += 1;
        added_lines += 1;
    }

    while cursor < len {
        let line_start = cursor;
        while cursor < len && bytes[cursor] != b'\n' {
            cursor += 1;
        }
        let line_end = cursor;
        if cursor < len && bytes[cursor] == b'\n' {
            cursor += 1;
            added_lines += 1;
        }

        if src[line_start..line_end].trim() == marker {
            break;
        }
    }

    Some((cursor, added_lines))
}

/// Unquotes an HCL double-quoted string literal, avoiding allocation when no escapes exist.
pub fn unquote_string(raw: &str) -> Cow<'_, str> {
    if raw.len() < 2 || !raw.starts_with('"') {
        return Cow::Borrowed(raw);
    }
    let inner = if raw.ends_with('"') {
        &raw[1..raw.len() - 1]
    } else {
        &raw[1..]
    };

    if !inner.contains('\\') {
        return Cow::Borrowed(inner);
    }

    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        let Some(esc) = chars.next() else {
            out.push('\\');
            break;
        };
        match esc {
            '"' => out.push('"'),
            '\\' => out.push('\\'),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            'u' => {
                let mut hex = String::with_capacity(4);
                for _ in 0..4 {
                    if let Some(h) = chars.next() {
                        hex.push(h);
                    }
                }
                if let Ok(code) = u32::from_str_radix(&hex, 16)
                    && let Some(decoded) = char::from_u32(code) {
                        out.push(decoded);
                        continue;
                    }
                out.push_str("\\u");
                out.push_str(&hex);
            }
            other => out.push(other),
        }
    }

    Cow::Owned(out)
}

/// Extracts the body text from a `<<EOF ... EOF` or `<<-EOF ... EOF` heredoc token.
pub fn extract_heredoc_body(raw: &str) -> &str {
    if !raw.starts_with("<<") {
        return raw;
    }
    let Some(first_nl) = raw.find('\n') else {
        return "";
    };
    let header = raw[..first_nl].trim();
    let marker = header
        .strip_prefix("<<-")
        .or_else(|| header.strip_prefix("<<"))
        .unwrap_or("")
        .trim();

    let body_with_footer = &raw[first_nl + 1..];
    let trimmed_end = body_with_footer.trim_end_matches(['\r', '\n']);
    if let Some(last_nl) = trimmed_end.rfind('\n') {
        let last_line = trimmed_end[last_nl + 1..].trim();
        if last_line == marker {
            return trimmed_end[..last_nl].trim_end_matches('\r');
        }
    } else if trimmed_end.trim() == marker {
        return "";
    }

    trimmed_end
}
