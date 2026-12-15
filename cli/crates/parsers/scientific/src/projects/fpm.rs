//! Pure UAST Fortran Package Manager (`fpm.toml`) manifest parser — zero `std::fs`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRoleHint, SourceSlice, TextSpan,
    UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("scientific.fpm");

pub const FORTRAN_PREFERRED_PARSERS: &[ParserId] = &[
    files::fortran::ID,
    ce_parser_common::toml::ID,
    ce_parser_common::make::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct FpmProjectParser;

impl ProjectParser for FpmProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "fortran"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["fpm.toml"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        file_name.eq_ignore_ascii_case("fpm.toml")
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["build"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        FORTRAN_PREFERRED_PARSERS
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

        let name = val
            .get("name")
            .and_then(toml::Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("fortran-project");

        let mut deps = Vec::new();
        for (sec, scope) in [
            ("dependencies", DependencyScope::Runtime),
            ("dev-dependencies", DependencyScope::Dev),
        ] {
            if let Some(dt) = val.get(sec).and_then(toml::Value::as_table) {
                for (pkg, dv) in dt {
                    let ver = dv
                        .as_str()
                        .or_else(|| dv.get("tag").and_then(toml::Value::as_str))
                        .unwrap_or("");
                    let ns = arena.intern_str(pkg);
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
        let eco_s = arena.intern_str("fortran");
        let ptype_s = arena.intern_str("fpm");
        let dep_range = arena.push_children(&deps);
        let role_hint = if val.get("executable").is_some() {
            ProjectRoleHint::Application
        } else {
            ProjectRoleHint::Library
        };
        let proj = arena.alloc(
            doc_span,
            NodePayload::ProjectDeclaration {
                name: name_s,
                package_name: name_s,
                ecosystem: eco_s,
                project_type: ptype_s,
                role_hint,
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
