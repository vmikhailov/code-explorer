//! Pure UAST Foundry Solidity project manifest parser (`foundry.toml`) — zero `std::fs`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRoleHint, SourceSlice, TextSpan,
    UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("web3.foundry");

pub const SOLIDITY_PREFERRED_PARSERS: &[ParserId] = &[
    files::solidity::ID,
    ce_parser_common::toml::ID,
    ce_parser_common::json::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct FoundryProjectParser;

impl ProjectParser for FoundryProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "solidity"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["foundry.toml"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        matches!(
            file_name.to_ascii_lowercase().as_str(),
            "foundry.toml" | "remappings.txt"
        )
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["out", "cache", "broadcast", "lib"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        SOLIDITY_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity(32);
        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: source.lines().count().saturating_sub(1) as u32,
            end_col: 0,
        };

        let mut deps = Vec::new();
        if let Ok(val) = source.parse::<toml::Value>()
            && let Some(remappings) = val
                .get("profile")
                .and_then(|p| p.get("default"))
                .and_then(|d| d.get("remappings"))
                .and_then(toml::Value::as_array)
        {
            for r in remappings {
                if let Some(s) = r.as_str()
                    && let Some((alias, _)) = s.split_once('=')
                {
                    let pkg = alias.trim().trim_end_matches('/');
                    if !pkg.is_empty() {
                        let ns = arena.intern_str(pkg);
                        deps.push(arena.alloc(
                            doc_span,
                            NodePayload::PackageDependency {
                                name: ns,
                                version: SourceSlice::EMPTY,
                                scope: DependencyScope::Runtime,
                                is_workspace_inherited: false,
                            },
                        ));
                    }
                }
            }
        }

        let norm = ctx.file_path.replace('\\', "/");
        let name = norm
            .rsplit_once('/')
            .and_then(|(d, _)| d.rsplit('/').next())
            .filter(|s| !s.is_empty() && *s != ".")
            .unwrap_or("foundry-project");
        let name_s = arena.intern_str(name);
        let eco_s = arena.intern_str("solidity");
        let ptype_s = arena.intern_str("foundry");
        let dep_range = arena.push_children(&deps);
        let proj = arena.alloc(
            doc_span,
            NodePayload::ProjectDeclaration {
                name: name_s,
                package_name: name_s,
                ecosystem: eco_s,
                project_type: ptype_s,
                role_hint: ProjectRoleHint::Service,
                is_test: false,
                dependencies: dep_range,
                project_refs: NodeRange::EMPTY,
                properties: NodeRange::EMPTY,
                entries: NodeRange::EMPTY,
            },
        );
        arena.set_parents(dep_range, proj);

        let children = arena.push_children(&[proj]);
        let root = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
}
