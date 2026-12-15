//! Pure UAST Salesforce DX project manifest parser (`sfdx-project.json`) — zero `std::fs`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser};
use ce_uast::{
    DependencyScope, FileEntryKind, NodeId, NodePayload, NodeRange, ProjectRoleHint, SourceSlice,
    TextSpan, UastArena,
};
use serde_json::Value;

use crate::files;

pub const ID: ParserId = ParserId("enterprise.sfdx");

pub const APEX_PREFERRED_PARSERS: &[ParserId] = &[
    files::apex::ID,
    ce_parser_common::json::ID,
    ce_parser_common::xml::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct SfdxProjectParser;

impl ProjectParser for SfdxProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "salesforce"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["sfdx-project.json"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        matches!(
            file_name.to_ascii_lowercase().as_str(),
            "sfdx-project.json" | "project-scratch-def.json"
        )
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &[".sfdx", ".sf", "node_modules"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        APEX_PREFERRED_PARSERS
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
            .or_else(|| val.get("namespace"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("sfdx-project");

        let mut entries = Vec::new();
        let mut deps = Vec::new();
        if let Some(dirs) = val.get("packageDirectories").and_then(Value::as_array) {
            for d in dirs {
                if let Some(p) = d.get("path").and_then(Value::as_str) {
                    let ps = arena.intern_str(p);
                    entries.push(arena.alloc(
                        doc_span,
                        NodePayload::FileEntry {
                            path: ps,
                            kind: FileEntryKind::Source,
                        },
                    ));
                }
                if let Some(darr) = d.get("dependencies").and_then(Value::as_array) {
                    for dep in darr {
                        if let Some(pkg) = dep.get("package").and_then(Value::as_str) {
                            let ns = arena.intern_str(pkg);
                            let vs = dep
                                .get("versionNumber")
                                .and_then(Value::as_str)
                                .map(|v| arena.intern_str(v))
                                .unwrap_or(SourceSlice::EMPTY);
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
            }
        }

        let name_s = arena.intern_str(name);
        let eco_s = arena.intern_str("salesforce");
        let ptype_s = arena.intern_str("sfdx");
        let dep_range = arena.push_children(&deps);
        let entry_range = arena.push_children(&entries);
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
                entries: entry_range,
            },
        );
        arena.set_parents(dep_range, proj);
        arena.set_parents(entry_range, proj);

        let children = arena.push_children(&[proj]);
        let root = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
}
