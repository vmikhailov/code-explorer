//! Go platform semantics bundle (`ce-semantics/src/go/` — zero `tree-sitter`).

pub mod hooks;
pub mod libraries;
pub mod profiles;

use ce_parser_sdk::ParserId;
use ce_uast::{NodeId, UastArena};

use crate::{
    ExtensionRegistry, LanguageSemanticProfile, LanguageSemantics, PlatformSemantics,
    SemanticFileContext, SemanticsRegistry, UastExtractOutput,
};

pub use libraries::go_extension_registry;

/// Registers Go language semantics (`go`) into [`SemanticsRegistry`].
#[derive(Debug, Default, Clone, Copy)]
pub struct GoSemantics;

impl PlatformSemantics for GoSemantics {
    fn name(&self) -> &'static str {
        "go"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        registry.register(GoLangSemantics);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct GoLangSemantics;

impl LanguageSemantics for GoLangSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("go")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &profiles::GO_SEMANTIC_PROFILE
    }

    fn extension_registry(&self) -> Option<&'static ExtensionRegistry> {
        Some(libraries::go_extension_registry())
    }

    fn requires_live_uast(&self) -> bool {
        true
    }

    fn apply_uast_semantics<'a>(
        &self,
        arena: &UastArena,
        root: NodeId,
        ctx: &SemanticFileContext<'a>,
        out: &mut UastExtractOutput<'a>,
    ) {
        hooks::apply_go_uast_semantics(arena, root, ctx, out);
    }
}

/// Extracts `(name, type)` pairs from a parenthesized Go named-return list
/// such as `(c *Context, r *Engine)` or `(a, b *Item)`, ignoring unnamed
/// and compound type expressions.
pub fn extract_go_named_returns(raw_ret: &str) -> Vec<(String, String)> {
    fn is_go_ident(s: &str) -> bool {
        !s.is_empty()
            && s != "_"
            && !matches!(s, "func" | "chan" | "struct" | "interface" | "map")
            && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && s.bytes()
                .next()
                .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
    }

    let trimmed = raw_ret.trim();
    let Some(inner) = trimmed.strip_prefix('(').and_then(|s| s.strip_suffix(')')) else {
        return Vec::new();
    };
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (i, ch) in inner.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = (depth - 1).max(0),
            ',' if depth == 0 => {
                parts.push(inner[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(inner[start..].trim());

    let mut out = Vec::new();
    let mut carried_ty: Option<&str> = None;
    for part in parts.into_iter().rev() {
        if part.is_empty() {
            continue;
        }
        if let Some((first, rest)) = part.split_once(char::is_whitespace) {
            let vname = first.trim();
            let vty = rest.trim();
            if is_go_ident(vname) && !vty.is_empty() {
                carried_ty = Some(vty);
                out.push((vname.to_owned(), vty.to_owned()));
            } else {
                carried_ty = None;
            }
        } else if let Some(ty) = carried_ty
            && is_go_ident(part)
        {
            out.push((part.to_owned(), ty.to_owned()));
        } else {
            carried_ty = None;
        }
    }
    out.reverse();
    out
}
