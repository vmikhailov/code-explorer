//! Pure UAST vcpkg C/C++ package manifest parser (`vcpkg.json`) — zero `std::fs`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser, line_span};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRoleHint, SourceSlice, TextSpan,
    UastArena,
};
use serde_json::Value;

use super::cmake::CPP_PREFERRED_PARSERS;

pub const ID: ParserId = ParserId("cpp.vcpkg");

#[derive(Debug, Default, Clone, Copy)]
pub struct VcpkgProjectParser;

impl ProjectParser for VcpkgProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "vcpkg"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["vcpkg.json"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        matches!(
            file_name.to_ascii_lowercase().as_str(),
            "vcpkg.json" | "vcpkg-configuration.json"
        )
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["vcpkg_installed", "build", "out"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        CPP_PREFERRED_PARSERS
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

        let Ok(val) = serde_json::from_str::<Value>(source) else {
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
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                let norm = ctx.file_path.replace('\\', "/");
                norm.rsplit_once('/')
                    .and_then(|(d, _)| d.rsplit('/').next())
                    .filter(|s| !s.is_empty() && *s != ".")
                    .unwrap_or("vcpkg-project")
                    .to_owned()
            });

        let mut props = Vec::new();
        if let Some(ver) = val
            .get("version")
            .or_else(|| val.get("version-semver"))
            .or_else(|| val.get("version-string"))
            .and_then(Value::as_str)
        {
            let k = arena.intern_str("version");
            let v = arena.intern_str(ver);
            props.push(arena.alloc(
                line_span(0, 0, 0),
                NodePayload::BuildProperty { key: k, value: v },
            ));
        }

        let mut deps = Vec::new();
        if let Some(arr) = val.get("dependencies").and_then(Value::as_array) {
            for item in arr {
                let (dname, dver) = match item {
                    Value::String(s) => (s.as_str(), ""),
                    Value::Object(m) => (
                        m.get("name").and_then(Value::as_str).unwrap_or(""),
                        m.get("version>=").and_then(Value::as_str).unwrap_or(""),
                    ),
                    _ => continue,
                };
                if !dname.is_empty() {
                    let ns = arena.intern_str(dname);
                    let vs = if dver.is_empty() {
                        SourceSlice::EMPTY
                    } else {
                        arena.intern_str(dver)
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
        }

        let name_s = arena.intern_str(&name);
        let eco_s = arena.intern_str("vcpkg");
        let ptype_s = arena.intern_str("vcpkg");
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
