//! Zig platform semantics bundle (`ce-semantics/src/zig.rs` — zero `tree-sitter`).

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_sdk::ParserId;
use ce_uast::{NodeId, UastArena};

use crate::{
    ExtractedEdge, ExtractedNode, LanguageSemanticProfile, LanguageSemantics, PlatformSemantics,
    SemanticFileContext, SemanticsRegistry, UastExtractOutput, ids,
};

pub static ZIG_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    test_annotations: &["test"],
    relative_import_suffixes: &[".zig"],
    ..LanguageSemanticProfile::EMPTY
};

/// Registers Zig language semantics (`zig`) into [`SemanticsRegistry`].
#[derive(Debug, Default, Clone, Copy)]
pub struct ZigSemantics;

impl PlatformSemantics for ZigSemantics {
    fn name(&self) -> &'static str {
        "zig"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        registry.register(ZigLangSemantics);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct ZigLangSemantics;

impl LanguageSemantics for ZigLangSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("zig")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &ZIG_SEMANTIC_PROFILE
    }

    fn requires_live_uast(&self) -> bool {
        true
    }

    fn apply_uast_semantics<'a>(
        &self,
        _arena: &UastArena,
        _root: NodeId,
        ctx: &SemanticFileContext<'a>,
        out: &mut UastExtractOutput<'a>,
    ) {
        if out.is_test {
            return;
        }
        let file_id = ctx.file_id();
        let project_key = ctx.project_name.or(ctx.project_id).unwrap_or("default");

        let main_fns: Vec<(String, u32, u32)> = out
            .parsed
            .nodes
            .iter()
            .filter(|n| {
                n.kind == NodeKind::Function
                    && n.name == "main"
                    && n.prop("is_method").and_then(|v| v.as_bool()) != Some(true)
                    && n.prop("is_test").and_then(|v| v.as_bool()) != Some(true)
            })
            .map(|n| {
                let sl = n
                    .prop("start_line")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(1) as u32;
                let el = n
                    .prop("end_line")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(sl as u64) as u32;
                (n.id.clone(), sl, el)
            })
            .collect();

        for (fn_id, sl, el) in main_fns {
            let ep_id = ids::entrypoint_id(project_key, "zig", "main");
            out.parsed.add_node(
                ExtractedNode::new(&ep_id, NodeKind::EntryPoint, "main")
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("zig")
                    .with_line_range(sl, el),
            );
            out.parsed.add_edge(ExtractedEdge::new(
                &file_id,
                &ep_id,
                RelationshipKind::HasEntrypoint,
            ));
            out.parsed.add_edge(ExtractedEdge::new(
                &ep_id,
                &fn_id,
                RelationshipKind::ImplementedBy,
            ));
        }
    }
}
