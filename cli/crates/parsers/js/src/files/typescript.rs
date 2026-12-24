//! Pure UAST TypeScript / TSX / JavaScript / JSX file parser
//! (`.ts`, `.tsx`, `.mts`, `.cts`, `.js`, `.jsx`, `.mjs`, `.cjs`).
//!
//! Tree-sitter lives privately inside `typescript/kinds.rs` and `typescript/uast.rs`.

pub(crate) mod kinds;
pub(crate) mod uast;

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, is_generic_test_dir};
use ce_uast::{NodeId, UastArena};

/// Strongly-typed parser ID for TypeScript / JavaScript.
pub const ID: ParserId = ParserId("typescript");

/// Pure, stateless TypeScript/JavaScript `FileParser`: `source (&str) -> ParseResult<(UastArena, NodeId)>`.
#[derive(Debug, Default, Clone, Copy)]
pub struct TypeScriptParser;

impl FileParser for TypeScriptParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        if is_generic_test_dir(rel_path) {
            return true;
        }
        let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
        if lower.split('/').any(|seg| {
            matches!(
                seg,
                "__tests__" | "__mocks__" | "__fixtures__" | "spec" | "specs"
            )
        }) {
            return true;
        }
        let fname = lower.rsplit('/').next().unwrap_or(&lower);
        fname.ends_with(".spec.ts")
            || fname.ends_with(".spec.tsx")
            || fname.ends_with(".spec.mts")
            || fname.ends_with(".spec.cts")
            || fname.ends_with(".spec.js")
            || fname.ends_with(".spec.jsx")
            || fname.ends_with(".spec.mjs")
            || fname.ends_with(".spec.cjs")
            || fname.ends_with(".test.ts")
            || fname.ends_with(".test.tsx")
            || fname.ends_with(".test.mts")
            || fname.ends_with(".test.cts")
            || fname.ends_with(".test.js")
            || fname.ends_with(".test.jsx")
            || fname.ends_with(".test.mjs")
            || fname.ends_with(".test.cjs")
            || fname.contains(".stories.")
            || fname.contains(".story.")
            || lower.contains("/cypress/")
            || lower.contains("/playwright/")
    }

    fn should_skip_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with(".d.ts")
            || lower.ends_with(".d.mts")
            || lower.ends_with(".d.cts")
            || lower.ends_with(".min.js")
            || lower.ends_with(".min.mjs")
            || lower.ends_with(".min.cjs")
            || lower.ends_with(".bundle.js")
            || lower.ends_with(".bundle.mjs")
            || lower.ends_with(".bundle.cjs")
            || lower.ends_with(".bundle.min.js")
            || lower.ends_with("-bundle.js")
            || lower.ends_with("-bundle.mjs")
            || lower.ends_with("-bundle.cjs")
            || lower.ends_with(".chunk.js")
            || lower.ends_with(".chunk.mjs")
            || lower.ends_with(".chunk.cjs")
            || lower.ends_with("_debug.ts")
            || lower.ends_with("_debug.js")
            || lower.ends_with(".html.js")
    }

    fn should_skip_content(&self, source: &str) -> bool {
        is_binary_blob_content(source)
            || is_qt_linguist_or_xml_content(source)
            || is_minified_js_content(source)
            || is_c_preprocessor_source(source)
            || ce_parser_sdk::is_unexpanded_template_source(source)
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        1
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let (mut arena, root) = uast::parse_ts_to_uast(ctx.file_path, ctx.source)?;
        if !arena.syntax_errors.is_empty() {
            filter_ts_grammar_quirks(ctx.file_path, ctx.source, &mut arena.syntax_errors);
        }
        Ok((arena, root))
    }
}

/// Detects binary blobs (e.g. keystores/truststores or compiled binaries) disguised under
/// `.ts`/`.js` extensions via leading NUL bytes or UTF-8 replacement characters.
fn is_binary_blob_content(source: &str) -> bool {
    let bytes = source.as_bytes();
    if bytes.iter().take(4096).filter(|&&b| b == 0).count() >= 2 {
        return true;
    }
    source.chars().take(1024).filter(|&c| c == '\u{FFFD}').count() >= 2
}

/// Detects C-preprocessor JS/TS templates (e.g. `.c-pp.js` with `//#if`, `//#query`, `#ifdef`,
/// `@if`, or unquoted `@IDENT@` macro placeholders) only outside string literals, template
/// literals (e.g. GLSL shaders), and `/* ... */` block comments.
fn is_c_preprocessor_source(source: &str) -> bool {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut quote: u8 = 0;
    let mut at_line_start = true;
    let mut has_cpp_comment_directive = false;
    let mut unquoted_macro_count = 0usize;

    while i < len {
        let b = bytes[i];
        if quote != 0 {
            if b == b'\\' && i + 1 < len {
                i += 2;
                continue;
            }
            if quote == b'`' && b == b'$' && bytes.get(i + 1) == Some(&b'{') {
                // Skip `${ ... }` inside template literal so nested quotes don't corrupt state.
                i += 2;
                let mut depth = 1usize;
                let mut inner_q: u8 = 0;
                while i < len && depth > 0 {
                    let ib = bytes[i];
                    if inner_q != 0 {
                        if ib == b'\\' && i + 1 < len {
                            i += 2;
                            continue;
                        }
                        if ib == inner_q {
                            inner_q = 0;
                        }
                    } else if matches!(ib, b'\'' | b'"' | b'`') {
                        inner_q = ib;
                    } else if ib == b'{' {
                        depth += 1;
                    } else if ib == b'}' {
                        depth -= 1;
                    }
                    i += 1;
                }
                continue;
            }
            if b == quote {
                quote = 0;
            }
            i += 1;
            continue;
        }

        if at_line_start {
            if matches!(b, b' ' | b'\t' | b'\r') {
                i += 1;
                continue;
            }
            if b == b'\n' {
                i += 1;
                continue;
            }
            let line_end = bytes[i..]
                .iter()
                .position(|&c| c == b'\n')
                .map_or(len, |rel| i + rel);
            let trimmed = source[i..line_end].trim();
            if trimmed.starts_with("#ifdef ")
                || trimmed.starts_with("#ifndef ")
                || trimmed == "#endif"
                || trimmed.starts_with("#endif ")
                || trimmed.starts_with("@if ")
                || trimmed.starts_with("@if(")
                || trimmed.starts_with("@ifdef ")
                || trimmed == "@endif"
                || trimmed.starts_with("//#query")
            {
                return true;
            }
            if trimmed.starts_with("//#if ")
                || trimmed.starts_with("//#/if")
                || trimmed.starts_with("//#endif")
            {
                has_cpp_comment_directive = true;
            }
            at_line_start = false;
        }

        if b == b'\n' {
            at_line_start = true;
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(len);
            continue;
        }
        if matches!(b, b'\'' | b'"' | b'`') {
            quote = b;
            i += 1;
            continue;
        }
        if b == b'@'
            && i + 2 < len
            && (bytes[i + 1].is_ascii_alphabetic() || bytes[i + 1] == b'_')
        {
            let mut j = i + 2;
            while j < len && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            if j < len && bytes[j] == b'@' && j - (i + 1) <= 48 {
                unquoted_macro_count += 1;
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }

    unquoted_macro_count >= 1 && (has_cpp_comment_directive || unquoted_macro_count >= 2)
}

fn filter_ts_grammar_quirks(
    file_path: &str,
    source: &str,
    errors: &mut Vec<(u32, u32, String)>,
) {
    if errors.is_empty() {
        return;
    }
    let lower_path = file_path.to_ascii_lowercase();
    let is_jsx_or_tsx = lower_path.ends_with(".jsx") || lower_path.ends_with(".tsx");
    let err_lines: Vec<u32> = errors.iter().map(|(l, _, _)| *l).collect();

    let mut patched = source.to_owned();
    let mut whole_patched = false;
    let mut patched_lines: Vec<u32> = Vec::new();

    if let Some(next) = strip_leading_jekyll_frontmatter(&patched) {
        patched = next;
        whole_patched = true;
    }
    if let Some(next) = replace_import_type_queries(&patched) {
        patched = next;
        whole_patched = true;
    }

    let needs_line_scan = patched.contains("?.(")
        || patched.contains(" as:")
        || patched.contains("(as:")
        || patched.contains(",as:")
        || (is_jsx_or_tsx && patched.contains('&'))
        || patched.contains("\\x{")
        || patched.contains("=>")
        || patched.contains("?:")
        || patched.contains("> =");

    if needs_line_scan {
        let mut out = String::with_capacity(patched.len() + 32);
        for (idx, line_str) in patched.split_inclusive('\n').enumerate() {
            let line_no = idx as u32 + 1;
            let mut cur = line_str.to_owned();
            if cur.contains(">?.(") {
                cur = cur.replace(">?.(", ">(");
            }
            if cur.contains("\\x{") {
                cur = normalize_brace_hex_escapes(&cur);
            }
            if err_lines.contains(&line_no) {
                if cur.contains("as:") {
                    cur = patch_contextual_as_decl(&cur);
                }
                if cur.contains("> =") || cur.contains(">=") {
                    cur = patch_lhs_generic_assign(&cur);
                }
                if cur.contains("=>") || cur.contains("?:") {
                    cur = patch_ts_fn_type_params(&cur);
                }
                if is_jsx_or_tsx && cur.contains('&') {
                    cur = escape_bare_jsx_ampersands(&cur);
                }
            }
            if cur != line_str {
                patched_lines.push(line_no);
            }
            out.push_str(&cur);
        }
        if !patched_lines.is_empty() {
            patched = out;
        }
    }

    if !whole_patched && patched_lines.is_empty() {
        return;
    }

    let Ok((reparsed, _)) = uast::parse_ts_to_uast(file_path, &patched) else {
        return;
    };
    if reparsed.syntax_errors.is_empty() {
        errors.clear();
        return;
    }
    if whole_patched && reparsed.syntax_errors.len() < errors.len() {
        *errors = reparsed.syntax_errors;
        return;
    }
    errors.retain(|(line, _, _)| {
        !patched_lines.contains(line) || reparsed.syntax_errors.iter().any(|(rl, _, _)| rl == line)
    });
}

/// Replaces `import("pkg").` / `import('pkg').` type-query prefixes with `__ce_import.`
/// (preserving newlines) so `tree-sitter-typescript` parses `fn<import("pkg").Type<Arg>>()`.
fn replace_import_type_queries(source: &str) -> Option<String> {
    if !source.contains("import(") {
        return None;
    }
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut changed = false;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i..].starts_with(b"import(")
            && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_' || bytes[i - 1] == b'.'))
        {
            let after_open = i + "import(".len();
            let rest = &source[after_open..];
            let trimmed = rest.trim_start();
            let ws_len = rest.len() - trimmed.len();
            if let Some(q) = trimmed.as_bytes().first().copied().filter(|&b| b == b'"' || b == b'\'') {
                let inner = &trimmed[1..];
                if let Some(q_end) = inner.find(q as char)
                    && !inner[..q_end].contains('\n')
                {
                    let after_str = inner[q_end + 1..].trim_start();
                    if let Some(after_rparen) = after_str.strip_prefix(')')
                        && after_rparen.trim_start().starts_with('.')
                    {
                        let consumed = after_open
                            + ws_len
                            + 1
                            + q_end
                            + 1
                            + (trimmed[1 + q_end + 1..].len() - after_str.len())
                            + 1;
                        if consumed <= bytes.len() {
                            out.push_str("__ce_import");
                            for &b in &bytes[i..consumed] {
                                if b == b'\n' {
                                    out.push('\n');
                                }
                            }
                            i = consumed;
                            changed = true;
                            continue;
                        }
                    }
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

fn normalize_brace_hex_escapes(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(pos) = rest.find("\\x{") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 3..];
        if let Some(close) = after.find('}')
            && !after[..close].is_empty()
            && after[..close].bytes().all(|b| b.is_ascii_hexdigit())
        {
            out.push_str("\\u{");
            out.push_str(&after[..close]);
            out.push('}');
            rest = &after[close + 1..];
        } else {
            out.push_str("\\x{");
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn patch_contextual_as_decl(line: &str) -> String {
    let mut cur = line.to_owned();
    for (needle, repl) in [
        ("let as:", "let as_:"),
        ("const as:", "const as_:"),
        ("var as:", "var as_:"),
        ("(as:", "(as_:"),
        (", as:", ", as_:"),
        (",as:", ",as_:"),
    ] {
        if cur.contains(needle) {
            cur = cur.replace(needle, repl);
        }
    }
    cur
}

fn patch_lhs_generic_assign(line: &str) -> String {
    let Some(eq_pos) = line.find(" = ") else {
        return line.to_owned();
    };
    let lhs = line[..eq_pos].trim_end();
    if !lhs.ends_with('>') {
        return line.to_owned();
    }
    let Some(lt_pos) = lhs.rfind('<') else {
        return line.to_owned();
    };
    let ident_before = lhs[..lt_pos].trim_end();
    if ident_before
        .as_bytes()
        .last()
        .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'$')
    {
        format!("{}{}", &line[..lt_pos], &line[eq_pos..])
    } else {
        line.to_owned()
    }
}

fn strip_leading_jekyll_frontmatter(source: &str) -> Option<String> {
    let after_open = source
        .strip_prefix("---\r\n")
        .or_else(|| source.strip_prefix("---\n"))?;
    let mut offset = source.len() - after_open.len();
    for line in after_open.split_inclusive('\n').take(24) {
        offset += line.len();
        if line.trim() == "---" {
            let mut out = String::with_capacity(source.len());
            for &b in &source.as_bytes()[..offset] {
                if b == b'\n' {
                    out.push('\n');
                }
            }
            out.push_str(&source[offset..]);
            return Some(out);
        }
    }
    None
}

fn patch_ts_fn_type_params(line: &str) -> String {
    let mut cur = line.to_owned();
    if cur.contains("}?:") {
        cur = cur.replace("}?:", "}:");
    }
    // Single untyped identifier parameter in a TS function type annotation:
    // `: (foo) =>`, `, (foo) =>`, `[(foo) =>` -> `...: (foo: any) =>`
    for prefix in [": (", ", (", "[("] {
        let mut search_from = 0usize;
        while let Some(rel) = cur[search_from..].find(prefix) {
            let prefix_pos = search_from + rel;
            let param_start = prefix_pos + prefix.len();
            let after = &cur[param_start..];
            if let Some(close) = after.find(") =>") {
                let param = after[..close].trim();
                if !param.is_empty()
                    && param
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
                {
                    let param_len = param.len();
                    let mut next = String::with_capacity(cur.len() + 5);
                    next.push_str(&cur[..param_start]);
                    next.push_str(param);
                    next.push_str(": any");
                    next.push_str(&after[close..]);
                    cur = next;
                    search_from = param_start + param_len + 5;
                    continue;
                }
            }
            search_from = param_start;
        }
    }
    cur
}

fn escape_bare_jsx_ampersands(line: &str) -> String {
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len() + 8);
    let mut i = 0usize;
    let mut brace_depth = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'{' {
            brace_depth += 1;
            out.push('{');
            i += 1;
            continue;
        }
        if b == b'}' {
            brace_depth = brace_depth.saturating_sub(1);
            out.push('}');
            i += 1;
            continue;
        }
        if b == b'&' && brace_depth == 0 {
            let prev_amp = i > 0 && bytes[i - 1] == b'&';
            let next_amp_or_eq = i + 1 < bytes.len() && matches!(bytes[i + 1], b'&' | b'=');
            let is_entity = line[i + 1..]
                .split(';')
                .next()
                .is_some_and(|ent| {
                    !ent.is_empty()
                        && ent.len() <= 10
                        && (ent.starts_with('#') || ent.bytes().all(|c| c.is_ascii_alphanumeric()))
                        && line[i + 1 + ent.len()..].starts_with(';')
                });
            if !prev_amp && !next_amp_or_eq && !is_entity {
                out.push_str("&amp;");
                i += 1;
                continue;
            }
        }
        if let Some(ch) = line[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

/// Detects Qt Linguist `.ts` translation files and raw XML/HTML documents masquerading under
/// `.ts`/`.js` extensions (e.g. `<?xml version="1.0"?>`, `<!DOCTYPE TS>`).
fn is_qt_linguist_or_xml_content(source: &str) -> bool {
    let trimmed = source.trim_start_matches('\u{feff}').trim_start();
    trimmed.starts_with("<?xml")
        || trimmed.starts_with("<!DOCTYPE TS")
        || trimmed.starts_with("<!doctype ts")
}

/// Detects minified or pre-bundled JavaScript payloads from the leading 8 KiB prefix
/// (matching v1 `WorkspaceFileFilter::IsMinifiedBytes` semantics: single line > 5000 bytes,
/// >= 4096 bytes with <= 3 newlines, or webpack/browserify/UMD minified boilerplate).
fn is_minified_js_content(source: &str) -> bool {
    const MAX_LINE_LEN: usize = 5000;
    const PREFIX_LIMIT: usize = 8192;

    let bytes = source.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let limit = bytes.len().min(PREFIX_LIMIT);
    let head = &bytes[..limit];

    let mut line_len = 0usize;
    let mut newlines = 0usize;
    for &b in head {
        if b == b'\n' || b == b'\r' {
            newlines += 1;
            line_len = 0;
        } else {
            line_len += 1;
            if line_len > MAX_LINE_LEN {
                return true;
            }
        }
    }
    if limit >= 4096 && newlines <= 3 {
        return true;
    }

    const SIGNATURES: &[&[u8]] = &[
        b"function(_dereq_,module,exports)",
        b"__webpack_require__",
        b"webpackUniversalModuleDefinition",
        b"typeof exports===\"object\"&&typeof module!==\"undefined\"",
        b"\"object\"===typeof exports&&\"object\"===typeof module",
    ];
    SIGNATURES
        .iter()
        .any(|sig| head.windows(sig.len()).any(|w| w == *sig))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_hyphenated_bundle_js_files_and_keeps_regular_sources() {
        let p = TypeScriptParser;
        assert!(p.should_skip_file("public/swagger-ui-bundle.js"));
        assert!(p.should_skip_file("public/Swagger-UI-Bundle.JS"));
        assert!(p.should_skip_file("dist/app-bundle.mjs"));
        assert!(p.should_skip_file("dist/vendor-bundle.cjs"));
        assert!(p.should_skip_file("dist/app.bundle.js"));
        assert!(p.should_skip_file("dist/app.min.js"));
        assert!(p.should_skip_file("static/main.chunk.js"));
        assert!(!p.should_skip_file("src/bundle.js"));
        assert!(!p.should_skip_file("src/bundler.ts"));
        assert!(!p.should_skip_file("src/swagger-ui.js"));
    }

    #[test]
    fn skips_minified_js_content_and_keeps_normal_js() {
        let p = TypeScriptParser;
        let long_line = format!("var a = \"{}\";", "x".repeat(5200));
        assert!(p.should_skip_content(&long_line));
        assert!(p.should_skip_content(
            "/* banner */\n(function(e,t){if(typeof exports===\"object\"&&typeof module!==\"undefined\"){}})"
        ));
        assert!(p.should_skip_content("var __webpack_require__ = function(id) { return id; };"));
        assert!(!p.should_skip_content(
            "export function greet(name: string) {\n  return `Hello, ${name}`;\n}\n"
        ));
        assert!(p.should_skip_content("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<TS version=\"2.1\"></TS>"));
        assert!(p.should_skip_content("<!DOCTYPE TS><TS></TS>"));
        assert!(p.should_skip_file("wwwroot/lib_npm/elfinder/js/i18n/help/cs.html.js"));
    }

    #[test]
    fn skips_binary_blobs_and_c_pp_js_templates() {
        let p = TypeScriptParser;
        assert!(p.should_skip_content("\u{FFFD}\u{FFFD}\0\0\0\x02ca_cert\0\0"));
        assert!(p.should_skip_content(
            "//#if vfsName = \"opfs\"\nawait T.sanity(engine.oo1.@oo1Ctor@);\n//#/if\n"
        ));
        assert!(p.should_skip_content("#ifdef DEBUG\nconsole.log(1);\n#endif\n"));
        assert!(!p.should_skip_content(
            "import { Component } from '@angular/core';\n@Component({ selector: 'app-root' })\nexport class App {}\n"
        ));
        assert!(!p.should_skip_content(
            "export const fragShader = `\n#ifdef GL_ES\nprecision mediump float;\n#endif\nvoid main() {}\n`;\n"
        ));
        assert!(!p.should_skip_content(
            "/*\n#ifdef EXAMPLE\n#endif\n*/\nexport const ok = 1;\n"
        ));
    }

    #[test]
    fn import_type_query_past_file_midpoint_does_not_panic_or_truncate() {
        let padding = "export const x = 1;\n".repeat(40);
        let ts_src = format!(
            "{padding}export type T = import(\"pkg\").Client<string>;\nexport const tail = 42;\n"
        );
        let ctx = ParseContext::new("src/late_import.ts", &ts_src);
        let (arena, _) = TypeScriptParser.parse_to_uast(&ctx).expect("parse late import");
        assert!(
            arena.syntax_errors.is_empty(),
            "unexpected TS syntax errors: {:?}",
            arena.syntax_errors
        );
    }

    #[test]
    fn filters_ts_grammar_quirks_for_import_type_queries_and_jsx_ampersands() {
        let ts_src = concat!(
            "expectTypeOf(client).toEqualTypeOf<\n",
            "  import(\"pkg\").Client<ClientBase | Db.Transaction>\n",
            ">();\n",
            "let as: string | undefined = undefined;\n",
            "const opts = await env.getConfiguration<object>?.('prettier', uri);\n",
        );
        let ctx = ParseContext::new("src/driver.test.ts", ts_src);
        let (arena, _root) = TypeScriptParser.parse_to_uast(&ctx).expect("parse ts");
        assert!(
            arena.syntax_errors.is_empty(),
            "unexpected TS syntax errors: {:?}",
            arena.syntax_errors
        );

        let jsx_src = r#"export function Page() {
  return <p><a href="https://example.com/?a=1&utm_source=x">A</a> & Plugins</p>;
}
"#;
        let jsx_ctx = ParseContext::new("src/page.jsx", jsx_src);
        let (jsx_arena, _) = TypeScriptParser.parse_to_uast(&jsx_ctx).expect("parse jsx");
        assert!(
            jsx_arena.syntax_errors.is_empty(),
            "unexpected JSX syntax errors: {:?}",
            jsx_arena.syntax_errors
        );

        let tsx_src = concat!(
            "interface H {\n",
            "  setOpen: (bool) => void;\n",
            "  saveAllDocs: ({ overrides }?: { overrides?: Record<string, unknown> }) => Promise<void>;\n",
            "}\n",
            "global.route<RouteName> = (name) => name;\n",
        );
        let tsx_ctx = ParseContext::new("src/comp.tsx", tsx_src);
        let (tsx_arena, _) = TypeScriptParser.parse_to_uast(&tsx_ctx).expect("parse tsx");
        assert!(
            tsx_arena.syntax_errors.is_empty(),
            "unexpected TSX syntax errors: {:?}",
            tsx_arena.syntax_errors
        );
    }
}
