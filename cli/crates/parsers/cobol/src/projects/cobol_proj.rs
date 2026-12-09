//! Pure UAST COBOL project & copybook marker manifest parser
//! (`*.cblproj`, `zapp.yaml`, `cobol.json`, `cics.json`).
//!
//! Zero `std::fs`: parses only `ctx.source` into `ProjectDeclaration`
//! + `ProjectReference` + `BuildProperty` + `FileEntry`.

use ce_parser_sdk::{
    ParseContext, ParseResult, ParserId, ProjectParser, line_span, subslice_offset,
};
use ce_uast::{
    FileEntryKind, NodeId, NodePayload, NodeRange, ProjectRefKind, ProjectRoleHint, SourceSlice,
    TextSpan, UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("cobol.project");

pub const COBOL_PREFERRED_PARSERS: &[ParserId] = &[
    files::cobol::ID,
    ce_parser_common::sql::ID,
    ce_parser_common::yaml::ID,
    ce_parser_common::json::ID,
    ce_parser_common::xml::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct CobolProjectParser;

impl ProjectParser for CobolProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "cobol"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["*.cblproj", "zapp.yaml", "cobol.json", "cics.json"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        low == "zapp.yaml" || low == "cobol.json" || low == "cics.json" || low.ends_with(".cblproj")
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["bin", "obj", "build", "target", "loadlib"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        COBOL_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let low = ctx.file_name().to_ascii_lowercase();
        if low.ends_with(".cblproj") {
            return parse_cblproj(ctx);
        }
        if low.ends_with(".json") {
            return parse_cobol_json(ctx);
        }
        parse_zapp_yaml(ctx)
    }
}

fn doc_span_for(source: &str) -> TextSpan {
    TextSpan {
        start_byte: 0,
        end_byte: source.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: source.lines().count().saturating_sub(1) as u32,
        end_col: 0,
    }
}

fn parse_zapp_yaml(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 48).max(24));
    let mut props = Vec::new();
    let mut entries = Vec::new();

    let mut proj_name: Option<&str> = None;
    let mut in_locations = false;
    let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);

    for (idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let trimmed = raw_line.trim();
        let abs_start = line_start + (raw_line.len() - raw_line.trim_start().len());
        let sp = line_span(abs_start, abs_start + trimmed.len(), idx as u32);
        line_start += raw_line.len();

        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }

        if let Some((key, val)) = trimmed.split_once(':') {
            let k = key.trim().trim_start_matches('-').trim();
            let v = val.trim().trim_matches(['"', '\'']);
            match k {
                "name" if proj_name.is_none() && !v.is_empty() => {
                    proj_name = Some(v);
                    in_locations = false;
                }
                "locations" => {
                    in_locations = true;
                }
                "language" | "compilerOptions" | "syslib" if !v.is_empty() => {
                    in_locations = false;
                    let k_slice = arena.intern_str(k);
                    let off = subslice_offset(source, v);
                    props.push(arena.alloc(
                        sp,
                        NodePayload::BuildProperty {
                            key: k_slice,
                            value: SourceSlice::new(off, off + v.len()),
                        },
                    ));
                }
                _ => {
                    if !trimmed.starts_with('-') {
                        in_locations = false;
                    }
                }
            }
        } else if in_locations && let Some(item) = trimmed.strip_prefix('-') {
            let loc = item.trim().trim_matches(['"', '\'']);
            if !loc.is_empty() {
                let off = subslice_offset(source, loc);
                entries.push(arena.alloc(
                    sp,
                    NodePayload::FileEntry {
                        path: SourceSlice::new(off, off + loc.len()),
                        kind: FileEntryKind::Source,
                    },
                ));
            }
        }
    }

    let name_slice = arena.intern_str(proj_name.unwrap_or("cobol-workspace"));
    let eco = arena.intern_str("cobol");
    let ptype = arena.intern_str("zapp");
    let doc_span = doc_span_for(source);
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
            dependencies: NodeRange::EMPTY,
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

fn parse_cblproj(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 48).max(24));
    let mut proj_refs = Vec::new();
    let mut props = Vec::new();
    let mut entries = Vec::new();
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
        if trimmed.contains("<Compile")
            && let Some(inc) = extract_xml_attr(trimmed, "Include")
        {
            let off = subslice_offset(source, inc);
            entries.push(arena.alloc(
                sp,
                NodePayload::FileEntry {
                    path: SourceSlice::new(off, off + inc.len()),
                    kind: FileEntryKind::Source,
                },
            ));
        } else if trimmed.contains("<ProjectReference")
            && let Some(inc) = extract_xml_attr(trimmed, "Include")
        {
            let off = subslice_offset(source, inc);
            proj_refs.push(arena.alloc(
                sp,
                NodePayload::ProjectReference {
                    target_path: SourceSlice::new(off, off + inc.len()),
                    alias: SourceSlice::EMPTY,
                    kind: ProjectRefKind::ProjectRef,
                },
            ));
        } else if let Some((tag, val)) = extract_simple_xml_tag(trimmed) {
            if tag.eq_ignore_ascii_case("AssemblyName") || tag.eq_ignore_ascii_case("RootNamespace")
            {
                proj_name = Some(val);
            }
            if tag.eq_ignore_ascii_case("CopybookPath") || tag.eq_ignore_ascii_case("CopybookPaths")
            {
                for dir in val.split([';', ',']) {
                    let d = dir.trim();
                    if !d.is_empty() {
                        let off = subslice_offset(source, d);
                        entries.push(arena.alloc(
                            sp,
                            NodePayload::FileEntry {
                                path: SourceSlice::new(off, off + d.len()),
                                kind: FileEntryKind::Source,
                            },
                        ));
                    }
                }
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

    let name_slice = arena.intern_str(proj_name.unwrap_or_else(|| ctx.file_stem()));
    let eco = arena.intern_str("cobol");
    let ptype = arena.intern_str("cblproj");
    let doc_span = doc_span_for(source);
    let ref_range = arena.push_children(&proj_refs);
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
            dependencies: NodeRange::EMPTY,
            project_refs: ref_range,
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

fn parse_cobol_json(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity(24);
    let mut props = Vec::new();
    let mut entries = Vec::new();
    let doc_span = doc_span_for(source);

    let parsed: serde_json::Value =
        serde_json::from_str(source).unwrap_or(serde_json::Value::Null);
    let name_str = parsed
        .get("name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| ctx.file_stem());

    for key in ["copybooks", "copybookPaths", "sourceDirs", "programs"] {
        if let Some(arr) = parsed.get(key).and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(p) = item.as_str().filter(|s| !s.is_empty()) {
                    let p_slice = arena.intern_str(p);
                    entries.push(arena.alloc(
                        doc_span,
                        NodePayload::FileEntry {
                            path: p_slice,
                            kind: FileEntryKind::Source,
                        },
                    ));
                }
            }
        }
    }
    if let Some(dialect) = parsed.get("dialect").and_then(|v| v.as_str()) {
        let k = arena.intern_str("dialect");
        let v = arena.intern_str(dialect);
        props.push(arena.alloc(doc_span, NodePayload::BuildProperty { key: k, value: v }));
    }

    let name_slice = arena.intern_str(name_str);
    let eco = arena.intern_str("cobol");
    let ptype = arena.intern_str("cobol");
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
            dependencies: NodeRange::EMPTY,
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

fn extract_xml_attr<'a>(line: &'a str, attr: &str) -> Option<&'a str> {
    let idx = line.find(attr)?;
    let rest = &line[idx + attr.len()..];
    let after_eq = rest.trim_start().strip_prefix('=')?.trim_start();
    let quote = after_eq.chars().next().filter(|&c| c == '"' || c == '\'')?;
    let inner = &after_eq[1..];
    let end = inner.find(quote)?;
    let val = inner[..end].trim();
    (!val.is_empty()).then_some(val)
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
