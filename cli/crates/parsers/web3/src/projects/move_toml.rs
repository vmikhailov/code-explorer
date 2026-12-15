//! Pure UAST Move package manifest parser (`Move.toml`) — zero `std::fs`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRoleHint, SourceSlice, TextSpan,
    UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("web3.move");

pub const MOVE_PREFERRED_PARSERS: &[ParserId] = &[
    files::move_lang::ID,
    ce_parser_common::toml::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct MoveProjectParser;

impl ProjectParser for MoveProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "move"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["Move.toml"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        matches!(file_name, "Move.toml" | "Move.lock")
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["build"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        MOVE_PREFERRED_PARSERS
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

        let Ok(val) = source.parse::<toml::Value>() else {
            let root = arena.alloc(
                doc_span,
                NodePayload::Document {
                    children: NodeRange::EMPTY,
                },
            );
            arena.root = Some(root);
            return Ok((arena, root));
        };

        let pkg = val.get("package");
        let name = pkg
            .and_then(|p| p.get("name"))
            .and_then(toml::Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("move-package");

        let mut props = Vec::new();
        if let Some(ver) = pkg
            .and_then(|p| p.get("version"))
            .and_then(toml::Value::as_str)
        {
            let k = arena.intern_str("version");
            let v = arena.intern_str(ver);
            props.push(arena.alloc(doc_span, NodePayload::BuildProperty { key: k, value: v }));
        }

        let mut deps = Vec::new();
        for (sec, scope) in [
            ("dependencies", DependencyScope::Runtime),
            ("dev-dependencies", DependencyScope::Dev),
        ] {
            if let Some(dt) = val.get(sec).and_then(toml::Value::as_table) {
                for (dname, dv) in dt {
                    let ver = dv
                        .get("rev")
                        .and_then(toml::Value::as_str)
                        .unwrap_or("");
                    let ns = arena.intern_str(dname);
                    let vs = if ver.is_empty() {
                        SourceSlice::EMPTY
                    } else {
                        arena.intern_str(ver)
                    };
                    deps.push(arena.alloc(
                        doc_span,
                        NodePayload::PackageDependency {
                            name: ns,
                            version: vs,
                            scope,
                            is_workspace_inherited: false,
                        },
                    ));
                }
            }
        }

        let name_s = arena.intern_str(name);
        let eco_s = arena.intern_str("move");
        let ptype_s = arena.intern_str("move");
        let dep_range = arena.push_children(&deps);
        let prop_range = arena.push_children(&props);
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
                properties: prop_range,
                entries: NodeRange::EMPTY,
            },
        );
        arena.set_parents(dep_range, proj);
        arena.set_parents(prop_range, proj);

        let children = arena.push_children(&[proj]);
        let root = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
}
