//! Pure UAST abapGit manifest parser (`.abapgit.xml`).
//!
//! Zero `std::fs`: parses only `ctx.source` into `ProjectDeclaration`
//! + `PackageDependency` + `BuildProperty` + `FileEntry`.

use ce_parser_sdk::{
    ParseContext, ParseResult, ParserId, ProjectParser, line_span, subslice_offset,
};
use ce_uast::{
    DependencyScope, FileEntryKind, NodeId, NodePayload, NodeRange, ProjectRoleHint, SourceSlice,
    TextSpan, UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("abap.abapgit");

pub const ABAP_PREFERRED_PARSERS: &[ParserId] = &[
    files::abap::ID,
    ce_parser_common::xml::ID,
    ce_parser_common::json::ID,
    ce_parser_common::sql::ID,
    ce_parser_common::markdown::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct AbapGitParser;

impl ProjectParser for AbapGitParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "abap"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &[".abapgit.xml"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        low == ".abapgit.xml" || low == "abaplint.json"
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &[".git", "docs"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        ABAP_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity((source.len() / 48).max(24));
        let mut deps = Vec::new();
        let mut props = Vec::new();
        let mut entries = Vec::new();

        let mut in_ignore = false;
        let mut in_requirements = false;
        let mut pending_req_pkg: Option<&str> = None;
        let mut pending_req_span = TextSpan::EMPTY;
        let mut proj_name: Option<&str> = None;

        let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
        for (idx, raw_line) in body.split_inclusive('\n').enumerate() {
            let trimmed = raw_line.trim();
            let abs_start = line_start + (raw_line.len() - raw_line.trim_start().len());
            let sp = line_span(abs_start, abs_start + trimmed.len(), idx as u32);
            line_start += raw_line.len();

            if trimmed.is_empty() || trimmed.starts_with("<!--") {
                continue;
            }
            let upper = trimmed.to_ascii_uppercase();
            if upper.contains("<IGNORE>") {
                in_ignore = true;
                continue;
            }
            if upper.contains("</IGNORE>") {
                in_ignore = false;
                continue;
            }
            if upper.contains("<REQUIREMENTS>") {
                in_requirements = true;
                continue;
            }
            if upper.contains("</REQUIREMENTS>") {
                if let Some(pkg) = pending_req_pkg.take() {
                    let off = subslice_offset(source, pkg);
                    deps.push(arena.alloc(
                        pending_req_span,
                        NodePayload::PackageDependency {
                            name: SourceSlice::new(off, off + pkg.len()),
                            version: SourceSlice::EMPTY,
                            scope: DependencyScope::Runtime,
                            is_workspace_inherited: false,
                        },
                    ));
                }
                in_requirements = false;
                continue;
            }

            if let Some((tag, val)) = extract_simple_xml_tag(trimmed) {
                let tag_up = tag.to_ascii_uppercase();
                if in_ignore && tag_up == "ITEM" {
                    let off = subslice_offset(source, val);
                    entries.push(arena.alloc(
                        sp,
                        NodePayload::FileEntry {
                            path: SourceSlice::new(off, off + val.len()),
                            kind: FileEntryKind::Excluded,
                        },
                    ));
                } else if in_requirements {
                    if tag_up == "COMPONENT" || tag_up == "PACKAGE" {
                        if let Some(prev_pkg) = pending_req_pkg.replace(val) {
                            let off = subslice_offset(source, prev_pkg);
                            deps.push(arena.alloc(
                                pending_req_span,
                                NodePayload::PackageDependency {
                                    name: SourceSlice::new(off, off + prev_pkg.len()),
                                    version: SourceSlice::EMPTY,
                                    scope: DependencyScope::Runtime,
                                    is_workspace_inherited: false,
                                },
                            ));
                        }
                        pending_req_span = sp;
                    } else if (tag_up == "MIN_RELEASE" || tag_up == "VERSION")
                        && let Some(pkg) = pending_req_pkg.take()
                    {
                        let p_off = subslice_offset(source, pkg);
                        let v_off = subslice_offset(source, val);
                        deps.push(arena.alloc(
                            pending_req_span,
                            NodePayload::PackageDependency {
                                name: SourceSlice::new(p_off, p_off + pkg.len()),
                                version: SourceSlice::new(v_off, v_off + val.len()),
                                scope: DependencyScope::Runtime,
                                is_workspace_inherited: false,
                            },
                        ));
                    }
                } else {
                    if tag_up == "NAME" || tag_up == "PACKAGE" {
                        proj_name = Some(val);
                    }
                    if tag_up == "STARTING_FOLDER" {
                        let off = subslice_offset(source, val);
                        entries.push(arena.alloc(
                            sp,
                            NodePayload::FileEntry {
                                path: SourceSlice::new(off, off + val.len()),
                                kind: FileEntryKind::Source,
                            },
                        ));
                    }
                    let k = arena.intern_str(tag);
                    let off = subslice_offset(source, val);
                    props.push(arena.alloc(
                        sp,
                        NodePayload::BuildProperty {
                            key: k,
                            value: SourceSlice::new(off, off + val.len()),
                        },
                    ));
                }
            }
        }

        let name_str = proj_name.unwrap_or("abap-package");
        let name_slice = arena.intern_str(name_str);
        let eco = arena.intern_str("abap");
        let ptype = arena.intern_str("abapgit");
        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: source.lines().count().saturating_sub(1) as u32,
            end_col: 0,
        };
        let dep_range = arena.push_children(&deps);
        let prop_range = arena.push_children(&props);
        let entry_range = arena.push_children(&entries);
        let proj = arena.alloc(
            doc_span,
            NodePayload::ProjectDeclaration {
                name: name_slice,
                package_name: name_slice,
                ecosystem: eco,
                project_type: ptype,
                role_hint: ProjectRoleHint::Application,
                is_test: false,
                dependencies: dep_range,
                project_refs: NodeRange::EMPTY,
                properties: prop_range,
                entries: entry_range,
            },
        );
        let children = arena.push_children(&[proj]);
        let doc = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, doc);
        arena.root = Some(doc);
        Ok((arena, doc))
    }
}

fn extract_simple_xml_tag(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix('<')?;
    if rest.starts_with('/') || rest.starts_with('!') || rest.starts_with('?') {
        return None;
    }
    let gt = rest.find('>')?;
    let header = &rest[..gt];
    if header.ends_with('/') {
        return None;
    }
    let tag = header.split_whitespace().next()?;
    if tag.is_empty()
        || !tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return None;
    }
    let body_and_tail = &rest[gt + 1..];
    let close = format!("</{tag}>");
    let end = body_and_tail.find(&close)?;
    let val = body_and_tail[..end].trim();
    if val.is_empty() || val.contains('<') {
        return None;
    }
    Some((tag, val))
}
