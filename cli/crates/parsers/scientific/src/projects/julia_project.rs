//! Pure UAST Julia `Project.toml` manifest parser — zero `std::fs`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRoleHint, SourceSlice, TextSpan,
    UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("scientific.julia");

pub const JULIA_PREFERRED_PARSERS: &[ParserId] = &[
    files::julia::ID,
    ce_parser_common::toml::ID,
    ce_parser_common::json::ID,
    ce_parser_common::yaml::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct JuliaProjectParser;

impl ProjectParser for JuliaProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "julia"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["Project.toml"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        matches!(file_name, "Project.toml" | "Manifest.toml")
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &[".julia"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        JULIA_PREFERRED_PARSERS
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

        // Guard against non-Julia `project.toml` (e.g. Cloud Native Buildpacks)
        let looks_julia = val.get("uuid").is_some()
            || val.get("deps").is_some()
            || val.get("compat").is_some();
        if !looks_julia {
            let root = arena.alloc(
                doc_span,
                NodePayload::Document {
                    children: NodeRange::EMPTY,
                },
            );
            arena.root = Some(root);
            return Ok((arena, root));
        }

        let name = val
            .get("name")
            .and_then(toml::Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("julia-project");
        let compat = val.get("compat").and_then(toml::Value::as_table);

        let mut deps = Vec::new();
        if let Some(dt) = val.get("deps").and_then(toml::Value::as_table) {
            for pkg in dt.keys() {
                let ver = compat
                    .and_then(|c| c.get(pkg))
                    .and_then(toml::Value::as_str)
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
                        scope: DependencyScope::Runtime,
                        is_workspace_inherited: false,
                    },
                ));
            }
        }

        let mut props = Vec::new();
        if let Some(ver) = val.get("version").and_then(toml::Value::as_str) {
            let k = arena.intern_str("version");
            let v = arena.intern_str(ver);
            props.push(arena.alloc(doc_span, NodePayload::BuildProperty { key: k, value: v }));
        }

        let name_s = arena.intern_str(name);
        let eco_s = arena.intern_str("julia");
        let ptype_s = arena.intern_str("julia");
        let dep_range = arena.push_children(&deps);
        let prop_range = arena.push_children(&props);
        let proj = arena.alloc(
            doc_span,
            NodePayload::ProjectDeclaration {
                name: name_s,
                package_name: name_s,
                ecosystem: eco_s,
                project_type: ptype_s,
                role_hint: ProjectRoleHint::Library,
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
