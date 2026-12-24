//! Pure UAST Kotlin file parser (`.kt`, `.kts`).
//!
//! Tree-sitter lives privately inside `kotlin/kinds.rs` and `kotlin/uast.rs`.

pub(crate) mod kinds;
pub(crate) mod uast;

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, is_generic_test_dir};
use ce_uast::{NodeId, UastArena};

/// Strongly-typed parser ID for Kotlin (`.kt`, `.kts`).
pub const ID: ParserId = ParserId("kotlin");

/// Pure, stateless Kotlin `FileParser`: `source (&str) -> ParseResult<(UastArena, NodeId)>`.
#[derive(Debug, Default, Clone, Copy)]
pub struct KotlinParser;

impl FileParser for KotlinParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["kt", "kts"]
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
        fname.ends_with("tests.kt") || fname.ends_with("test.kt")
    }

    fn should_skip_content(&self, source: &str) -> bool {
        is_binary_blob_content(source)
            || ce_parser_sdk::is_unexpanded_template_source(source)
            || is_kotlin_template_source(source)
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
        let (mut arena, root) = uast::parse_kotlin_to_uast(&clean)?;
        if !arena.syntax_errors.is_empty() && clean.contains("\\$") {
            filter_kotlin_escaped_dollar_errors(&clean, &mut arena.syntax_errors);
        }
        Ok((arena, root))
    }
}

fn filter_kotlin_escaped_dollar_errors(
    source: &str,
    errors: &mut Vec<(u32, u32, String)>,
) {
    let patched = source.replace("\\$", "__");
    if let Ok((reparsed, _)) = uast::parse_kotlin_to_uast(&patched) {
        if reparsed.syntax_errors.is_empty() {
            errors.clear();
        } else {
            errors.retain(|(line, _, _)| {
                reparsed.syntax_errors.iter().any(|(rl, _, _)| rl == line)
            });
        }
    }
}

fn is_binary_blob_content(source: &str) -> bool {
    let bytes = source.as_bytes();
    if bytes.iter().take(4096).filter(|&&b| b == 0).count() >= 2 {
        return true;
    }
    source.chars().take(1024).filter(|&c| c == '\u{FFFD}').count() >= 2
}

/// Detects unexpanded Kotlin code-generation templates (such as `$T:$N:$E = ...` headers or
/// `$IDENT` placeholders in type/declaration/expression positions) strictly outside string
/// literals, raw `"""..."""` strings, backticked identifiers, and comments.
fn is_kotlin_template_source(source: &str) -> bool {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut block_comment_depth = 0usize;
    while i < len {
        if block_comment_depth > 0 {
            if bytes[i..].starts_with(b"/*") {
                block_comment_depth += 1;
                i += 2;
            } else if bytes[i..].starts_with(b"*/") {
                block_comment_depth -= 1;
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
            block_comment_depth = 1;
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
        if matches!(bytes[i], b'"' | b'\'' | b'`') {
            let q = bytes[i];
            i += 1;
            while i < len {
                if bytes[i] == b'\\' && q != b'`' && i + 1 < len {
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
        if bytes[i] == b'$' {
            let prev_is_ident = i > 0
                && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            let next_is_ident_start = bytes
                .get(i + 1)
                .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_');
            if !prev_is_ident && next_is_ident_start {
                return true;
            }
        }
        i += 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_unexpanded_kotlin_code_templates_and_keeps_valid_string_templates() {
        let p = KotlinParser;
        let tpl = concat!(
            "package demo.assertions\n\n",
            "$T:$N:$E = FloatArray:floatArray:Float, DoubleArray:doubleArray:Double\n\n",
            "@JvmName(\"$NContains\")\n",
            "fun Assert<$T>.contains(element: $E) = given { actual ->\n",
            "    expected(\"to contain:${show(element)}\")\n",
            "}\n",
        );
        assert!(p.should_skip_content(tpl));

        let placeholder_only = "package pkg\nfun Assert<$T>.check(x: $A) {}\n";
        assert!(p.should_skip_content(placeholder_only));

        let normal_kt = concat!(
            "package demo\n",
            "/*\n",
            "$comment_var = value\n",
            "*/\n",
            "fun greet(name: String): String {\n",
            "    // $ignored in comment\n",
            "    val raw = \"\"\"\n",
            "$foo: bar\n",
            "hello $name\n",
            "\"\"\"\n",
            "    return \"hi $name ${name.length} \\$literal\"\n",
            "}\n",
        );
        assert!(!p.should_skip_content(normal_kt));

        let escaped_dollar = "package demo\nfun test() {\n  val s = \"{\\\"$regex\\\": \\\"^a$\\\"}\"\n}\n";
        let (arena, _) = KotlinParser
            .parse_to_uast(&ParseContext::new("src/RegexTest.kt", escaped_dollar))
            .expect("parse kotlin escaped dollar");
        assert!(arena.syntax_errors.is_empty(), "got: {:?}", arena.syntax_errors);
    }
}
