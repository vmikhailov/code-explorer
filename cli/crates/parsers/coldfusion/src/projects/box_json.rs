//! Pure UAST ColdFusion manifest parser (`box.json`, `Application.cfc`).
//!
//! Zero `std::fs`: parses only `ctx.source` into `ProjectDeclaration`
//! + `PackageDependency` + `BuildProperty`.

use ce_parser_sdk::{
    ParseContext, ParseResult, ParserId, ProjectParser, line_span, subslice_offset,
};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRoleHint, SourceSlice, TextSpan,
    UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("coldfusion.box");

pub const COLDFUSION_PREFERRED_PARSERS: &[ParserId] = &[
    files::coldfusion::ID,
    ce_parser_common::json::ID,
    ce_parser_common::sql::ID,
    ce_parser_common::xml::ID,
    ce_parser_common::markdown::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct BoxJsonParser;

impl ProjectParser for BoxJsonParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "coldfusion"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["box.json", "Application.cfc"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        low == "box.json" || low == "server.json" || low == "application.cfc"
    }

    fn manifest_is_also_source(&self, file_name: &str) -> bool {
        file_name.eq_ignore_ascii_case("Application.cfc")
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["modules", "coldbox", "testbox", ".git"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        COLDFUSION_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        if ctx.file_name().eq_ignore_ascii_case("Application.cfc") {
            return parse_application_cfc(ctx);
        }
        parse_box_json(ctx)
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

fn parse_box_json(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity(32);
    let mut deps = Vec::new();
    let mut props = Vec::new();
    let doc_span = doc_span_for(source);

    let parsed: serde_json::Value =
        serde_json::from_str(source).unwrap_or(serde_json::Value::Null);
    let name_str = parsed
        .get("name")
        .or_else(|| parsed.get("slug"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("coldfusion-app");
    let pkg_str = parsed
        .get("slug")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(name_str);

    for prop_key in ["version", "type", "cfengine", "shortDescription"] {
        if let Some(val) = parsed.get(prop_key).and_then(|v| v.as_str())
            && !val.is_empty()
        {
            let k = arena.intern_str(prop_key);
            let v = arena.intern_str(val);
            props.push(arena.alloc(doc_span, NodePayload::BuildProperty { key: k, value: v }));
        }
    }

    let mut has_web = false;
    let mut has_test_dep = false;
    for (field, scope) in [
        ("dependencies", DependencyScope::Runtime),
        ("devDependencies", DependencyScope::Dev),
    ] {
        if let Some(map) = parsed.get(field).and_then(|v| v.as_object()) {
            for (pkg, ver_val) in map {
                let low = pkg.to_ascii_lowercase();
                if matches!(low.as_str(), "coldbox" | "fw1" | "taffy" | "preside" | "cborm") {
                    has_web = true;
                }
                if low == "testbox" {
                    has_test_dep = true;
                }
                let p_slice = arena.intern_str(pkg);
                let v_slice = ver_val
                    .as_str()
                    .map(|s| arena.intern_str(s))
                    .unwrap_or(SourceSlice::EMPTY);
                deps.push(arena.alloc(
                    doc_span,
                    NodePayload::PackageDependency {
                        name: p_slice,
                        version: v_slice,
                        scope,
                        is_workspace_inherited: false,
                    },
                ));
            }
        }
    }

    let box_type = parsed
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let role_hint = if has_web || box_type == "web" || box_type == "mvc" {
        ProjectRoleHint::Service
    } else if box_type == "commandbox-modules" || box_type == "cli" {
        ProjectRoleHint::Cli
    } else if box_type == "modules" || box_type == "library" {
        ProjectRoleHint::Library
    } else {
        ProjectRoleHint::Application
    };
    let is_test = has_test_dep
        && name_str.to_ascii_lowercase().contains("test");

    let name_slice = arena.intern_str(name_str);
    let pkg_slice = arena.intern_str(pkg_str);
    let eco = arena.intern_str("coldfusion");
    let ptype = arena.intern_str("commandbox");
    let dep_range = arena.push_children(&deps);
    let prop_range = arena.push_children(&props);

    let proj = arena.alloc(
        doc_span,
        NodePayload::ProjectDeclaration {
            name: name_slice,
            package_name: pkg_slice,
            ecosystem: eco,
            project_type: ptype,
            role_hint,
            is_test,
            dependencies: dep_range,
            project_refs: NodeRange::EMPTY,
            properties: prop_range,
            entries: NodeRange::EMPTY,
        },
    );
    let children = arena.push_children(&[proj]);
    let doc = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    Ok((arena, doc))
}

fn parse_application_cfc(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity(24);
    let mut props = Vec::new();
    let mut app_name: Option<&str> = None;

    let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
    for (idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let trimmed = raw_line.trim();
        let abs_start = line_start + (raw_line.len() - raw_line.trim_start().len());
        let sp = line_span(abs_start, abs_start + trimmed.len(), idx as u32);
        line_start += raw_line.len();

        let low = trimmed.to_ascii_lowercase();
        if let Some(rest) = low.strip_prefix("this.") {
            let orig_rest = &trimmed[trimmed.len() - rest.len()..];
            if let Some((key_raw, val_raw)) = orig_rest.split_once('=') {
                let key = key_raw.trim();
                let val = val_raw
                    .trim()
                    .trim_end_matches(';')
                    .trim()
                    .trim_matches(['"', '\'']);
                if !key.is_empty() && !val.is_empty() {
                    if key.eq_ignore_ascii_case("name") {
                        app_name = Some(val);
                    }
                    let k = arena.intern_str(key);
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
    }

    let name_slice = arena.intern_str(app_name.unwrap_or("coldfusion-app"));
    let eco = arena.intern_str("coldfusion");
    let ptype = arena.intern_str("coldfusion");
    let doc_span = doc_span_for(source);
    let prop_range = arena.push_children(&props);

    let proj = arena.alloc(
        doc_span,
        NodePayload::ProjectDeclaration {
            name: name_slice,
            package_name: name_slice,
            ecosystem: eco,
            project_type: ptype,
            role_hint: ProjectRoleHint::Service,
            is_test: false,
            dependencies: NodeRange::EMPTY,
            project_refs: NodeRange::EMPTY,
            properties: prop_range,
            entries: NodeRange::EMPTY,
        },
    );
    let children = arena.push_children(&[proj]);
    let doc = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    Ok((arena, doc))
}
