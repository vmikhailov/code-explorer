//! Pure UAST Java file parser (`.java`).
//!
//! Tree-sitter lives privately inside `java/kinds.rs` and `java/uast.rs`.

pub(crate) mod kinds;
pub(crate) mod uast;

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, is_generic_test_dir};
use ce_uast::{NodeId, UastArena};

/// Strongly-typed parser ID for Java (`.java`).
pub const ID: ParserId = ParserId("java");

/// Pure, stateless Java `FileParser`: `source (&str) -> ParseResult<(UastArena, NodeId)>`.
#[derive(Debug, Default, Clone, Copy)]
pub struct JavaParser;

impl FileParser for JavaParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["java"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        if is_generic_test_dir(rel_path) {
            return true;
        }
        let fname = rel_path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(rel_path)
            .to_ascii_lowercase();
        fname.ends_with("tests.java") || fname.ends_with("test.java")
    }

    fn should_skip_content(&self, source: &str) -> bool {
        is_binary_blob_content(source)
            || ce_parser_sdk::is_unexpanded_template_source(source)
            || is_java_template_source(source)
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        5
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let clean: std::borrow::Cow<'_, str> = if ctx.source.as_bytes().contains(&0) {
            std::borrow::Cow::Owned(ctx.source.replace('\0', " "))
        } else {
            std::borrow::Cow::Borrowed(ctx.source)
        };
        let (mut arena, root) = uast::parse_java_to_uast(&clean)?;
        if !arena.syntax_errors.is_empty()
            && (clean.contains("\\u005c")
                || clean.contains("\\u005C")
                || clean.contains(" _"))
        {
            filter_java_grammar_quirks(&clean, &mut arena.syntax_errors);
        }
        Ok((arena, root))
    }
}

fn is_binary_blob_content(source: &str) -> bool {
    let bytes = source.as_bytes();
    if bytes.iter().take(4096).filter(|&&b| b == 0).count() >= 2 {
        return true;
    }
    source.chars().take(1024).filter(|&c| c == '\u{FFFD}').count() >= 2
}

/// Detects unexpanded template directives (`<% ... %>`, `${ident}`, `#{ident}`, `@IDENT@`)
/// outside Java string/char literals and comments.
fn is_java_template_source(source: &str) -> bool {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut in_block_comment = false;
    while i < len {
        if in_block_comment {
            if bytes[i..].starts_with(b"*/") {
                in_block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if bytes[i..].starts_with(b"//") {
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if bytes[i..].starts_with(b"/*") {
            in_block_comment = true;
            i += 2;
            continue;
        }
        if bytes[i..].starts_with(b"\"\"\"") {
            i += 3;
            while i < len && !bytes[i..].starts_with(b"\"\"\"") {
                i += 1;
            }
            i = (i + 3).min(len);
            continue;
        }
        if matches!(bytes[i], b'"' | b'\'') {
            let q = bytes[i];
            i += 1;
            while i < len {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                    continue;
                }
                if bytes[i] == q {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if bytes[i..].starts_with(b"<%") && source[i + 2..].contains("%>") {
            return true;
        }
        if (bytes[i] == b'$' || bytes[i] == b'#')
            && bytes.get(i + 1) == Some(&b'{')
            && let Some(close) = source[i + 2..].find('}')
        {
            let inner = &source[i + 2..i + 2 + close];
            if !inner.is_empty()
                && !inner.contains('\n')
                && inner
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
            {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Filters false syntax errors caused by JLS §3.3 `\u005c` (backslash) Unicode escapes inside
/// char/string literals (e.g. `'\u005c''` -> `'\''`) and Java 22+ unnamed pattern variables
/// (`case Type _ ->`) that `tree-sitter-java` does not support yet.
fn filter_java_grammar_quirks(
    source: &str,
    errors: &mut Vec<(u32, u32, String)>,
) {
    let mut patched = source.to_owned();
    let mut changed = false;
    if patched.contains("\\u005c") || patched.contains("\\u005C") {
        patched = patched.replace("\\u005c", "\\").replace("\\u005C", "\\");
        changed = true;
    }
    if patched.contains(" _") {
        let next = normalize_java22_unnamed_case_patterns(&patched);
        if next != patched {
            patched = next;
            changed = true;
        }
    }
    if !changed {
        return;
    }
    if let Ok((reparsed, _)) = uast::parse_java_to_uast(&patched) {
        if reparsed.syntax_errors.is_empty() {
            errors.clear();
        } else {
            errors.retain(|(line, _, _)| {
                reparsed.syntax_errors.iter().any(|(rl, _, _)| rl == line)
            });
        }
    }
}

fn normalize_java22_unnamed_case_patterns(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(pos) = rest.find("case ") {
        out.push_str(&rest[..pos]);
        let after_case = &rest[pos..];
        if let Some(arrow_rel) = after_case.find("->") {
            let head = &after_case[..arrow_rel];
            if head.contains(" _") && !head.contains('{') && !head.contains(';') {
                if let Some(comma_rel) = head.find(',') {
                    let first = head[..comma_rel]
                        .replace(" _", " __ce_u");
                    out.push_str(first.trim_end());
                    out.push(' ');
                    for &b in &head.as_bytes()[comma_rel..] {
                        if b == b'\n' {
                            out.push('\n');
                        }
                    }
                    rest = &after_case[arrow_rel..];
                    continue;
                } else {
                    out.push_str(&head.replace(" _", " __ce_u"));
                    rest = &after_case[arrow_rel..];
                    continue;
                }
            }
        }
        out.push_str("case ");
        rest = &rest[pos + 5..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_unexpanded_erb_and_placeholder_java_templates() {
        let p = JavaParser;
        let gsp_java = concat!(
            "package perf;\n",
            "public class Main {\n",
            "  public static void main(String... args) {\n",
            "    <% if (patch > 13) { %>\n",
            "    runNew();\n",
            "    <% } else { %>\n",
            "    runOld();\n",
            "    <% } %>\n",
            "  }\n",
            "}\n",
        );
        assert!(p.should_skip_content(gsp_java));
        assert!(p.should_skip_content("package ${packageName};\npublic class ${className} {}\n"));
        assert!(!p.should_skip_content(
            "package app;\npublic class Ok { String s = \"<% not template %>\"; }\n"
        ));
    }

    #[test]
    fn handles_stray_nul_byte_and_jls_unicode_backslash_escape_cleanly() {
        let with_nul = "package tag;\npublic class Tag {\n  void f() { out.write(\"x\\n\0\"); }\n}\n";
        let ctx_nul = ParseContext::new("src/Tag.java", with_nul);
        let (arena_nul, _) = JavaParser.parse_to_uast(&ctx_nul).expect("parse java with nul");
        assert!(arena_nul.syntax_errors.is_empty(), "got: {:?}", arena_nul.syntax_errors);

        let with_u005c = "package parser;\npublic class QueryParser {\n  void f(char c) { if (c == '\\u005c'') {} }\n}\n";
        let ctx_u = ParseContext::new("src/QueryParser.java", with_u005c);
        let (arena_u, _) = JavaParser.parse_to_uast(&ctx_u).expect("parse java with u005c");
        assert!(arena_u.syntax_errors.is_empty(), "got: {:?}", arena_u.syntax_errors);

        let with_unnamed = "package p;\npublic class S {\n  void f(Object o) {\n    switch (o) {\n      case String _, Integer _ -> {}\n      default -> {}\n    }\n  }\n}\n";
        let (arena_un, _) = JavaParser
            .parse_to_uast(&ParseContext::new("src/S.java", with_unnamed))
            .expect("parse java unnamed pattern");
        assert!(arena_un.syntax_errors.is_empty(), "got: {:?}", arena_un.syntax_errors);
    }
}
