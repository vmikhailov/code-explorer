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
        is_qt_linguist_or_xml_content(source)
            || is_minified_js_content(source)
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
        uast::parse_ts_to_uast(ctx.file_path, ctx.source)
    }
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
}
