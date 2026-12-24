//! Pure UAST Handlebars / Mustache / EJS / Nunjucks HTML template parser
//! (`.hbs`, `.handlebars`, `.ejs`, `.mustache`, `.njk`).

use ce_parser_common::html_template::{TemplateDialect, parse_html_template};
use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId};
use ce_uast::{NodeId, UastArena};

pub const ID: ParserId = ParserId("js_template");

#[derive(Debug, Default, Clone, Copy)]
pub struct JsTemplateParser;

impl FileParser for JsTemplateParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["hbs", "handlebars", "ejs", "mustache", "njk", "eta"]
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        1
    }

    fn should_skip_content(&self, source: &str) -> bool {
        let bytes = source.as_bytes();
        bytes.iter().take(4096).filter(|&&b| b == 0).count() >= 2
            || source.chars().take(1024).filter(|&c| c == '\u{FFFD}').count() >= 2
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(parse_html_template(ctx, TemplateDialect::HandlebarsEjs))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::JsPlatform;
    use ce_parser_sdk::ParserRegistry;

    #[test]
    fn hbs_triple_brace_and_ejs_script_blocks_parse_without_syntax_errors() {
        let mut reg = ParserRegistry::new();
        reg.register_platform(&JsPlatform);

        let hbs = r#"<script>
document.addEventListener('DOMContentLoaded', function() {
  const fragmentMap =
    {{{fragment_map}}}
  ;
  if (fragmentMap) { console.log(fragmentMap); }
});
</script>"#;
        let ctx = ParseContext::new("docs/index.hbs", hbs).with_registry(&reg);
        let (arena, _) = JsTemplateParser.parse_to_uast(&ctx).expect("parse hbs");
        assert!(
            arena.syntax_errors.is_empty(),
            "unexpected hbs syntax errors: {:?}",
            arena.syntax_errors
        );
    }
}
