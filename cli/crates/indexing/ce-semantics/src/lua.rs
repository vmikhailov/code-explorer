//! Lua platform semantics bundle (`ce-semantics/src/lua.rs` — zero `tree-sitter`).

use ce_parser_sdk::ParserId;
use ce_uast::{NodeId, NodePayload, UastArena};

use crate::{
    LanguageSemanticProfile, LanguageSemantics, PlatformSemantics, SemanticFileContext,
    SemanticsRegistry, UastExtractOutput, emit_external_service_call,
};

pub static LUA_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    relative_import_suffixes: &[".lua"],
    ..LanguageSemanticProfile::EMPTY
};

/// Registers Lua language semantics (`lua`) into [`SemanticsRegistry`].
#[derive(Debug, Default, Clone, Copy)]
pub struct LuaSemantics;

impl PlatformSemantics for LuaSemantics {
    fn name(&self) -> &'static str {
        "lua"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        registry.register(LuaLangSemantics);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct LuaLangSemantics;

impl LanguageSemantics for LuaLangSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("lua")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &LUA_SEMANTIC_PROFILE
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
        apply_lua_uast_semantics(arena, root, ctx, out);
    }
}

fn apply_lua_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();

    arena.walk_preorder_pruning(root, |id| {
        if let Some(node) = arena.get(id)
            && let NodePayload::LiteralExpression { value, .. } = &node.payload
        {
            let raw = arena.slice_trimmed(*value, src).trim_matches(['"', '\'']);
            if (raw.starts_with("http://") || raw.starts_with("https://"))
                && let Some(parsed) = crate::uri::parse_uri(raw)
                && parsed.is_remote_rpc_endpoint()
            {
                let host = match parsed.port {
                    Some(p) => format!("{}:{p}", parsed.host),
                    None => parsed.host.to_owned(),
                };
                let (line, _) = node.span.start_pos_1based();
                emit_external_service_call(
                    &mut out.parsed,
                    ctx.file_path,
                    &file_id,
                    &host,
                    "HTTP",
                    raw,
                    line,
                );
            }
        }
        true
    });
}
