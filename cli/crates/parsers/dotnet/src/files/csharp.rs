//! Pure UAST C# file parser (`.cs`).
//!
//! Tree-sitter lives privately inside `csharp/kinds.rs` and `csharp/uast.rs`.

pub(crate) mod kinds;
pub(crate) mod uast;

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, is_generic_test_dir};
use ce_uast::{NodeId, UastArena};

/// Strongly-typed parser ID for C# (`.cs`).
pub const ID: ParserId = ParserId("csharp");

/// Pure, stateless C# `FileParser`: `source (&str) -> ParseResult<(UastArena, NodeId)>`.
#[derive(Debug, Default, Clone, Copy)]
pub struct CSharpParser;

impl FileParser for CSharpParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["cs"]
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
        fname.ends_with("tests.cs") || fname.ends_with("test.cs")
    }

    fn should_skip_content(&self, source: &str) -> bool {
        is_binary_blob_content(source)
            || ce_parser_sdk::is_unexpanded_template_source(source)
            || is_csharp_template_source(source)
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        4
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
        let (mut arena, root) = uast::parse_csharp_to_uast(&clean)?;
        if !arena.syntax_errors.is_empty() {
            filter_csharp_grammar_quirks(&clean, &mut arena.syntax_errors);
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

/// Detects unexpanded T4 (`<# ... #>`) and Visual Studio project template (`$safeprojectname$`)
/// placeholders outside C# strings and comments.
fn is_csharp_template_source(source: &str) -> bool {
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
        if bytes[i..].starts_with(b"@\"") {
            i += 2;
            while i < len {
                if bytes[i] == b'"' {
                    if bytes.get(i + 1) == Some(&b'"') {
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
        if bytes[i..].starts_with(b"<#") && source[i + 2..].contains("#>") {
            return true;
        }
        if bytes[i] == b'$' && bytes.get(i + 1).is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
        {
            let mut j = i + 2;
            while j < len
                && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_' || bytes[j] == b'.')
            {
                j += 1;
            }
            if j < len && bytes[j] == b'$' && j - (i + 1) <= 48 {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn filter_csharp_grammar_quirks(source: &str, errors: &mut Vec<(u32, u32, String)>) {
    if errors.is_empty() {
        return;
    }
    let mut patched = source.to_owned();
    let mut changed = false;

    if let Some(next) = resolve_dotnet_new_template_conditionals(&patched) {
        patched = next;
        changed = true;
    }
    if let Some(next) = sanitize_contextual_pattern_vars(&patched) {
        patched = next;
        changed = true;
    }
    if let Some(next) = sanitize_csharp12_empty_collection_exprs(&patched) {
        patched = next;
        changed = true;
    }

    if !changed {
        return;
    }
    let Ok((reparsed, _)) = uast::parse_csharp_to_uast(&patched) else {
        return;
    };
    if reparsed.syntax_errors.is_empty() {
        errors.clear();
    } else if reparsed.syntax_errors.len() < errors.len() {
        *errors = reparsed.syntax_errors;
    }
}

/// Blank-fills `//#else`..`//#endif` and `//#elif`..`//#endif` branches of `dotnet new`
/// conditional template comments (preserving newlines) so template variants do not look like
/// duplicate declarations to tree-sitter.
fn resolve_dotnet_new_template_conditionals(source: &str) -> Option<String> {
    if !source.contains("//#if") || !source.contains("//#endif") {
        return None;
    }
    let mut out = String::with_capacity(source.len());
    let mut skip_depth: Option<usize> = None;
    let mut depth = 0usize;
    let mut changed = false;
    for line in source.split_inclusive('\n') {
        let t = line.trim();
        if t.starts_with("//#if ") || t.starts_with("//#if(") {
            depth += 1;
            out.push_str(line);
        } else if t.starts_with("//#else") || t.starts_with("//#elif") {
            if skip_depth.is_none() && depth > 0 {
                skip_depth = Some(depth);
            }
            out.push_str(line);
        } else if t.starts_with("//#endif") {
            if skip_depth == Some(depth) {
                skip_depth = None;
            }
            depth = depth.saturating_sub(1);
            out.push_str(line);
        } else if skip_depth.is_some() {
            changed = true;
            if line.ends_with('\n') {
                out.push('\n');
            }
        } else {
            out.push_str(line);
        }
    }
    changed.then_some(out)
}

/// Renames contextual `and` / `or` pattern-matched variables (e.g. `if (x is Foo and)` or
/// `Foo { ... } or => ...`) to `and_` / `or_` for error verification when `tree-sitter-c-sharp`
/// greedily parses them as pattern combinators.
fn sanitize_contextual_pattern_vars(source: &str) -> Option<String> {
    if !source.contains(" and") && !source.contains(" or") && !source.contains(" with") {
        return None;
    }
    let mut out = String::with_capacity(source.len() + 16);
    let mut changed = false;
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut in_block_comment = false;
    let mut in_line_comment = false;
    let mut quote: u8 = 0;

    while i < len {
        let b = bytes[i];
        if in_line_comment {
            if b == b'\n' {
                in_line_comment = false;
            }
            out.push(b as char);
            i += 1;
            continue;
        }
        if in_block_comment {
            if b == b'*' && bytes.get(i + 1) == Some(&b'/') {
                in_block_comment = false;
                out.push_str("*/");
                i += 2;
                continue;
            }
            if let Some(ch) = source[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
            continue;
        }
        if quote != 0 {
            if b == b'\\' && i + 1 < len {
                if let Some(ch) = source[i..].chars().next() {
                    out.push(ch);
                    i += ch.len_utf8();
                }
                if let Some(ch2) = source[i..].chars().next() {
                    out.push(ch2);
                    i += ch2.len_utf8();
                }
                continue;
            }
            if b == quote {
                quote = 0;
            }
            if let Some(ch) = source[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            in_line_comment = true;
            out.push_str("//");
            i += 2;
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            in_block_comment = true;
            out.push_str("/*");
            i += 2;
            continue;
        }
        if matches!(b, b'"' | b'\'') {
            quote = b;
            out.push(b as char);
            i += 1;
            continue;
        }

        let kw = if bytes[i..].starts_with(b"and") {
            Some("and")
        } else if bytes[i..].starts_with(b"or") {
            Some("or")
        } else if bytes[i..].starts_with(b"with") {
            Some("with")
        } else {
            None
        };
        if let Some(kw_str) = kw {
            let kw_len = kw_str.len();
            let prev_ok = i > 0
                && !bytes[i - 1].is_ascii_alphanumeric()
                && bytes[i - 1] != b'_'
                && bytes[i - 1] != b'.';
            let next_ok = i + kw_len == len
                || (!bytes[i + kw_len].is_ascii_alphanumeric() && bytes[i + kw_len] != b'_');
            if prev_ok && next_ok {
                let prev_non_ws = source[..i].trim_end().as_bytes().last().copied();
                let after = source[i + kw_len..].trim_start();
                let is_pattern_var_decl = matches!(
                    prev_non_ws,
                    Some(b'}' | b')' | b'>' | b']')
                ) || prev_non_ws.is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_');
                let followed_by_var_end = after.starts_with(')')
                    || after.starts_with("&&")
                    || after.starts_with("||")
                    || after.starts_with("=>")
                    || after.starts_with("when ")
                    || after.starts_with("when(")
                    || after.starts_with(',');
                if is_pattern_var_decl && followed_by_var_end {
                    out.push_str(kw_str);
                    out.push('_');
                    i += kw_len;
                    changed = true;
                    continue;
                }
            }
        }

        if let Some(ch) = source[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    changed.then_some(out)
}

/// Replaces C# 12 empty collection expressions (`[]` in `?? []`, `return []`, `=> []`, `= []`)
/// with `global::System.Array.Empty<object>()` when verifying whether CST errors are only due to
/// C# 12 collection expressions.
fn sanitize_csharp12_empty_collection_exprs(source: &str) -> Option<String> {
    if !source.contains("[]") {
        return None;
    }
    let mut out = String::with_capacity(source.len() + 32);
    let mut changed = false;
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    while i < len {
        if i + 1 < len && bytes[i] == b'[' && bytes[i + 1] == b']' {
            let prev = source[..i].trim_end();
            let is_expr_pos = prev.ends_with("??")
                || prev.ends_with("=>")
                || prev.ends_with("return")
                || prev.ends_with('=')
                || prev.ends_with(':')
                || prev.ends_with('(')
                || prev.ends_with(',');
            // Ensure it is not an array type (`T[] x`) by checking it's after an operator/keyword.
            let not_type_suffix = prev.ends_with("??")
                || prev.ends_with("=>")
                || prev.ends_with("return")
                || (prev.ends_with('=') && !prev.ends_with("=="))
                || prev.ends_with(':');
            if is_expr_pos && not_type_suffix {
                out.push_str("global::System.Array.Empty<object>()");
                i += 2;
                changed = true;
                continue;
            }
        }
        if let Some(ch) = source[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    changed.then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_t4_and_vs_template_placeholders() {
        let p = CSharpParser;
        assert!(p.should_skip_content("<#@ template language=\"C#\" #>\nnamespace Foo {}"));
        assert!(p.should_skip_content("namespace $rootnamespace$.Models {\n  public class $safeitemname$ {}\n}"));
        assert!(!p.should_skip_content("public class Ok { string s = $\"hello {name}\"; }"));
    }

    #[test]
    fn filters_dotnet_new_templates_contextual_and_or_patterns_and_collection_exprs() {
        let tpl = concat!(
            "namespace App;\n",
            "//#if (hasReturnType)\n",
            "public record Cmd : IRequest<TResult>\n",
            "//#else\n",
            "public record Cmd : IRequest\n",
            "//#endif\n",
            "{}\n",
        );
        let (a_tpl, _) = CSharpParser
            .parse_to_uast(&ParseContext::new("Cmd.cs", tpl))
            .expect("parse tpl");
        assert!(a_tpl.syntax_errors.is_empty(), "got: {:?}", a_tpl.syntax_errors);

        let flow = concat!(
            "namespace Demo.TypeSystem;\n",
            "public class FlowAnalyzer {\n",
            "    void Check(object expression, bool isTrue) {\n",
            "        if (expression is BinaryOperationSyntax { Operator: BinaryOperator.LogicalAnd } and && isTrue) {\n",
            "            _ = and.LeftExpression;\n",
            "        }\n",
            "        if (expression is BinaryOperationSyntax { Operator: BinaryOperator.LogicalOr } or && !isTrue) {\n",
            "            _ = or.RightExpression;\n",
            "        }\n",
            "        if (expression is {} with) {\n",
            "            _ = with;\n",
            "        }\n",
            "    }\n",
            "    bool? Eval(object expr, FlowState state) => expr switch {\n",
            "        BinaryOperationSyntax { Operator: BinaryOperator.LogicalAnd } and\n",
            "            => And(and.LeftExpression, and.RightExpression),\n",
            "        BinaryOperationSyntax { Operator: BinaryOperator.LogicalOr } or\n",
            "            => Or(or.LeftExpression, or.RightExpression),\n",
            "        _ => null,\n",
            "    };\n",
            "    FlowState Empty(FlowState s) => s with { Items = s.Items ?? [] };\n",
            "}\n",
        );
        let (a_flow, _) = CSharpParser
            .parse_to_uast(&ParseContext::new("FlowAnalyzer.cs", flow))
            .expect("parse flow");
        assert!(a_flow.syntax_errors.is_empty(), "got: {:?}", a_flow.syntax_errors);
    }
}
