//! Full HCL2 / Terraform / OpenTofu / Terragrunt parser
//! (ports `CodeExplorer.Parsers.Terraform`).

mod catalog;
mod hcl_ast;
mod hcl_lexer;
mod hcl_parser;
mod mapper;

use ce_parsers_shared::{LanguageParser, ParseContext, ParseResult, ParsedFile};

/// Full HCL2 / Terraform / OpenTofu / Terragrunt parser (`.tf`, `.hcl`, `.tofu`, `.tfvars`).
pub struct TerraformParser;

impl LanguageParser for TerraformParser {
    fn name(&self) -> &'static str {
        "terraform"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["tf", "hcl", "tofu", "tfvars"]
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let hcl = hcl_parser::parse_hcl(ctx.source);
        Ok(mapper::map_hcl_file(ctx, &hcl))
    }
}

#[cfg(test)]
mod tests;
