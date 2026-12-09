//! Pure UAST Groovy / Gradle / Jenkinsfile file parser (`.groovy`, `.gradle`, `.gvy`, `Jenkinsfile`).
//!
//! Tree-sitter lives privately inside `groovy/kinds.rs` and `groovy/uast.rs`.

pub(crate) mod kinds;
pub(crate) mod uast;

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, is_test_file_path};
use ce_uast::{NodeId, UastArena};

/// Strongly-typed parser ID for Groovy (`.groovy`, `.gradle`, `.gvy`, `Jenkinsfile`).
pub const ID: ParserId = ParserId("groovy");

/// Pure, stateless Groovy `FileParser`: `source (&str) -> ParseResult<(UastArena, NodeId)>`.
#[derive(Debug, Default, Clone, Copy)]
pub struct GroovyParser;

impl FileParser for GroovyParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["groovy", "gradle", "gvy"]
    }

    #[inline]
    fn filenames(&self) -> &'static [&'static str] {
        &["Jenkinsfile"]
    }

    fn matches_path(&self, rel_path: &str) -> bool {
        let fname = rel_path.rsplit(['/', '\\']).next().unwrap_or(rel_path);
        let lower = fname.to_ascii_lowercase();
        lower == "jenkinsfile"
            || lower.starts_with("jenkinsfile.")
            || lower.ends_with(".groovy")
            || lower.ends_with(".gradle")
            || lower.ends_with(".gvy")
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("spec.groovy")
            || lower.ends_with("test.groovy")
            || lower.ends_with("tests.groovy")
            || is_test_file_path(rel_path)
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        5
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        uast::parse_groovy_to_uast(ctx.source)
    }
}
