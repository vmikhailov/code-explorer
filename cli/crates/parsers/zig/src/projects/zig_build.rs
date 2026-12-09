//! Pure UAST Zig project manifest parser (`build.zig`, `build.zig.zon`).
//!
//! Zero `std::fs`: parses only `ctx.source` into `ProjectDeclaration` +
//! `PackageDependency` + `ProjectReference` + `BuildProperty`.

use ce_parser_sdk::{
    ParseContext, ParseResult, ParserId, ProjectParser, line_span, subslice_offset,
};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRefKind, ProjectRoleHint, SourceSlice,
    TextSpan, UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("zig.build");

pub const ZIG_PREFERRED_PARSERS: &[ParserId] = &[
    files::zig::ID,
    ce_parser_common::json::ID,
    ce_parser_common::yaml::ID,
    ce_parser_common::toml::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct ZigBuildParser;

impl ProjectParser for ZigBuildParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "zig"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["build.zig", "build.zig.zon"]
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["zig-cache", ".zig-cache", "zig-out", ".git"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        ZIG_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        if ctx.file_name().eq_ignore_ascii_case("build.zig.zon") {
            parse_build_zig_zon(ctx)
        } else {
            parse_build_zig(ctx)
        }
    }
}

fn doc_span(source: &str) -> TextSpan {
    TextSpan {
        start_byte: 0,
        end_byte: source.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: source.lines().count().saturating_sub(1) as u32,
        end_col: 0,
    }
}

fn dir_name_from_path(rel_path: &str) -> &str {
    let norm = rel_path.trim_end_matches(['/', '\\']);
    match norm.rsplit_once(['/', '\\']) {
        Some((dir, _)) => dir.rsplit(['/', '\\']).next().unwrap_or("zig-project"),
        None => "zig-project",
    }
}

fn parse_build_zig_zon(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 32).max(24));
    let mut deps = Vec::new();
    let mut proj_refs = Vec::new();
    let mut props = Vec::new();

    let mut pkg_name: Option<&str> = None;
    let mut in_deps = false;
    let mut deps_depth: i32 = 0;
    let mut current_dep: Option<(&str, TextSpan)> = None;
    let mut current_dep_url: Option<&str> = None;
    let mut current_dep_path: Option<&str> = None;

    let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
    for (line_idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let stripped = raw_line.split("//").next().unwrap_or("");
        let line = stripped.trim();
        let abs_start = line_start + (raw_line.len() - raw_line.trim_start().len());
        let sp = line_span(abs_start, abs_start + line.len(), line_idx as u32);

        if !line.is_empty() {
            if !in_deps {
                if let Some(val) = extract_zon_field(line, ".name") {
                    pkg_name = Some(val);
                } else if let Some(val) = extract_zon_field(line, ".version") {
                    let k = arena.intern_str("version");
                    let off = subslice_offset(source, val);
                    props.push(arena.alloc(
                        sp,
                        NodePayload::BuildProperty {
                            key: k,
                            value: SourceSlice::new(off, off + val.len()),
                        },
                    ));
                } else if let Some(val) = extract_zon_field(line, ".minimum_zig_version") {
                    let k = arena.intern_str("minimum_zig_version");
                    let off = subslice_offset(source, val);
                    props.push(arena.alloc(
                        sp,
                        NodePayload::BuildProperty {
                            key: k,
                            value: SourceSlice::new(off, off + val.len()),
                        },
                    ));
                } else if line.starts_with(".dependencies") && line.contains('{') {
                    in_deps = true;
                    deps_depth = brace_delta(line);
                }
            } else {
                let delta = brace_delta(line);
                if deps_depth == 1
                    && line.starts_with('.')
                    && line.contains("= .{")
                    && let Some((lhs, _)) = line.split_once('=')
                {
                    let dname = lhs.trim().trim_start_matches('.');
                    if !dname.is_empty() {
                        current_dep = Some((dname, sp));
                        current_dep_url = None;
                        current_dep_path = None;
                    }
                } else if current_dep.is_some() {
                    if let Some(url) = extract_zon_field(line, ".url") {
                        current_dep_url = Some(url);
                    } else if let Some(path) = extract_zon_field(line, ".path") {
                        current_dep_path = Some(path);
                    }
                }
                deps_depth += delta;
                if deps_depth <= 1
                    && let Some((dname, dsp)) = current_dep.take()
                {
                    if let Some(path) = current_dep_path.take() {
                        let p_off = subslice_offset(source, path);
                        let a_off = subslice_offset(source, dname);
                        proj_refs.push(arena.alloc(
                            dsp,
                            NodePayload::ProjectReference {
                                target_path: SourceSlice::new(p_off, p_off + path.len()),
                                alias: SourceSlice::new(a_off, a_off + dname.len()),
                                kind: ProjectRefKind::ProjectRef,
                            },
                        ));
                    } else {
                        let n_off = subslice_offset(source, dname);
                        let v_slice = current_dep_url
                            .take()
                            .map(|u| {
                                let u_off = subslice_offset(source, u);
                                SourceSlice::new(u_off, u_off + u.len())
                            })
                            .unwrap_or(SourceSlice::EMPTY);
                        deps.push(arena.alloc(
                            dsp,
                            NodePayload::PackageDependency {
                                name: SourceSlice::new(n_off, n_off + dname.len()),
                                version: v_slice,
                                scope: DependencyScope::Runtime,
                                is_workspace_inherited: false,
                            },
                        ));
                    }
                }
                if deps_depth <= 0 {
                    in_deps = false;
                }
            }
        }

        line_start += raw_line.len();
    }

    let name_str = pkg_name.unwrap_or_else(|| dir_name_from_path(ctx.file_path));
    let name_slice = arena.intern_str(name_str);
    let pkg_slice = arena.intern_str(name_str);
    let eco = arena.intern_str("zig");
    let ptype = arena.intern_str("zig");
    let dep_range = arena.push_children(&deps);
    let ref_range = arena.push_children(&proj_refs);
    let prop_range = arena.push_children(&props);
    let dspan = doc_span(source);

    let proj_id = arena.alloc(
        dspan,
        NodePayload::ProjectDeclaration {
            name: name_slice,
            package_name: pkg_slice,
            ecosystem: eco,
            project_type: ptype,
            role_hint: ProjectRoleHint::Library,
            is_test: false,
            dependencies: dep_range,
            project_refs: ref_range,
            properties: prop_range,
            entries: NodeRange::EMPTY,
        },
    );
    arena.set_parents(dep_range, proj_id);
    arena.set_parents(ref_range, proj_id);
    arena.set_parents(prop_range, proj_id);

    let children = arena.push_children(&[proj_id]);
    let doc = arena.alloc(dspan, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    Ok((arena, doc))
}

fn parse_build_zig(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 48).max(16));
    let mut deps = Vec::new();
    let mut props = Vec::new();

    let mut project_name: Option<&str> = None;
    let mut has_exe = false;
    let mut has_lib = false;

    let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
    for (line_idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let stripped = raw_line.split("//").next().unwrap_or("");
        let line = stripped.trim();
        let abs_start = line_start + (raw_line.len() - raw_line.trim_start().len());
        let sp = line_span(abs_start, abs_start + line.len(), line_idx as u32);

        if line.contains("addExecutable(") {
            has_exe = true;
        }
        if line.contains("addStaticLibrary(")
            || line.contains("addSharedLibrary(")
            || line.contains("addModule(")
        {
            has_lib = true;
        }
        if project_name.is_none()
            && let Some(val) = extract_zon_field(line, ".name")
        {
            project_name = Some(val);
        }
        if let Some(pos) = line.find("dependency(")
            && let Some(dep_name) = extract_first_quoted(&line[pos + "dependency(".len()..])
        {
            let off = subslice_offset(source, dep_name);
            deps.push(arena.alloc(
                sp,
                NodePayload::PackageDependency {
                    name: SourceSlice::new(off, off + dep_name.len()),
                    version: SourceSlice::EMPTY,
                    scope: DependencyScope::Runtime,
                    is_workspace_inherited: false,
                },
            ));
        }

        line_start += raw_line.len();
    }

    if has_exe {
        let k = arena.intern_str("artifact_kind");
        let v = arena.intern_str("executable");
        props.push(arena.alloc(
            doc_span(source),
            NodePayload::BuildProperty { key: k, value: v },
        ));
    } else if has_lib {
        let k = arena.intern_str("artifact_kind");
        let v = arena.intern_str("library");
        props.push(arena.alloc(
            doc_span(source),
            NodePayload::BuildProperty { key: k, value: v },
        ));
    }

    let name_str = project_name.unwrap_or_else(|| dir_name_from_path(ctx.file_path));
    let name_slice = arena.intern_str(name_str);
    let pkg_slice = arena.intern_str(name_str);
    let eco = arena.intern_str("zig");
    let ptype = arena.intern_str("zig");
    let role_hint = if has_exe {
        ProjectRoleHint::Cli
    } else {
        ProjectRoleHint::Library
    };

    let dep_range = arena.push_children(&deps);
    let prop_range = arena.push_children(&props);
    let dspan = doc_span(source);

    let proj_id = arena.alloc(
        dspan,
        NodePayload::ProjectDeclaration {
            name: name_slice,
            package_name: pkg_slice,
            ecosystem: eco,
            project_type: ptype,
            role_hint,
            is_test: false,
            dependencies: dep_range,
            project_refs: NodeRange::EMPTY,
            properties: prop_range,
            entries: NodeRange::EMPTY,
        },
    );
    arena.set_parents(dep_range, proj_id);
    arena.set_parents(prop_range, proj_id);

    let children = arena.push_children(&[proj_id]);
    let doc = arena.alloc(dspan, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    Ok((arena, doc))
}

fn extract_zon_field<'a>(line: &'a str, field: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(field)?;
    let after_eq = rest.trim_start().strip_prefix('=')?.trim_start();
    if let Some(q) = extract_first_quoted(after_eq) {
        return Some(q);
    }
    // Zig 0.14 enum literal name: `.name = .my_app,`
    if let Some(after_dot) = after_eq.strip_prefix('.') {
        let ident = after_dot
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .next()
            .unwrap_or("");
        if !ident.is_empty() {
            return Some(ident);
        }
    }
    None
}

fn extract_first_quoted(s: &str) -> Option<&str> {
    let start = s.find('"')?;
    let rest = &s[start + 1..];
    let end = rest.find('"')?;
    let inner = &rest[..end];
    (!inner.is_empty()).then_some(inner)
}

fn brace_delta(line: &str) -> i32 {
    let mut d = 0i32;
    for b in line.bytes() {
        match b {
            b'{' => d += 1,
            b'}' => d -= 1,
            _ => {}
        }
    }
    d
}
