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
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        1
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        uast::parse_ts_to_uast(ctx.file_path, ctx.source)
    }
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
}
