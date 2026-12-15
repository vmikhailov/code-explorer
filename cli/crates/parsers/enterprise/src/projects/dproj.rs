//! Pure UAST Delphi project manifest parser (`*.dproj`) — zero `std::fs`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser};
use ce_uast::{
    FileEntryKind, NodeId, NodePayload, NodeRange, ProjectRoleHint, TextSpan, UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("enterprise.delphi");

pub const DELPHI_PREFERRED_PARSERS: &[ParserId] = &[
    files::delphi::ID,
    ce_parser_common::xml::ID,
    ce_parser_common::properties::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct DelphiProjectParser;

impl ProjectParser for DelphiProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "delphi"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["*.dproj"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        low.ends_with(".dproj") || low.ends_with(".groupproj")
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["Win32", "Win64", "Debug", "Release", "__history", "__recovery"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        DELPHI_PREFERRED_PARSERS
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

        let mut entries = Vec::new();
        let mut has_dunit_ref = false;
        for line in source.lines() {
            let trimmed = line.trim();
            if trimmed.contains("<DCCReference")
                && let Some(pos) = trimmed.find("Include=\"")
            {
                let rest = &trimmed[pos + 9..];
                if let Some(end) = rest.find('"') {
                    let path = rest[..end].replace('\\', "/");
                    if !path.is_empty() {
                        let fname = path.rsplit('/').next().unwrap_or(&path);
                        if fname.eq_ignore_ascii_case("DUnitX.TestFramework.pas")
                            || fname.eq_ignore_ascii_case("TestFramework.pas")
                            || fname.eq_ignore_ascii_case("GUITestRunner.pas")
                            || fname.eq_ignore_ascii_case("TextTestRunner.pas")
                        {
                            has_dunit_ref = true;
                        }
                        let ps = arena.intern_str(&path);
                        entries.push(arena.alloc(
                            doc_span,
                            NodePayload::FileEntry {
                                path: ps,
                                kind: FileEntryKind::Source,
                            },
                        ));
                    }
                }
            }
        }

        let name = ctx.file_stem();
        let name_s = arena.intern_str(name);
        let eco_s = arena.intern_str("delphi");
        let ptype_s = arena.intern_str("dproj");
        let entry_range = arena.push_children(&entries);
        let proj = arena.alloc(
            doc_span,
            NodePayload::ProjectDeclaration {
                name: name_s,
                package_name: name_s,
                ecosystem: eco_s,
                project_type: ptype_s,
                role_hint: if has_dunit_ref {
                    ProjectRoleHint::TestSuite
                } else {
                    ProjectRoleHint::Application
                },
                is_test: has_dunit_ref,
                dependencies: NodeRange::EMPTY,
                project_refs: NodeRange::EMPTY,
                properties: NodeRange::EMPTY,
                entries: entry_range,
            },
        );
        arena.set_parents(entry_range, proj);

        let children = arena.push_children(&[proj]);
        let root = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
}
