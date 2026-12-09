//! Pure UAST LuaRocks manifest parser (`*.rockspec`).
//!
//! Zero `std::fs`: parses only `ctx.source` into `ProjectDeclaration` + `PackageDependency`
//! + `BuildProperty` + `FileEntry`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser, line_span, subslice_offset};
use ce_uast::{
    DependencyScope, FileEntryKind, NodeId, NodePayload, NodeRange, ProjectRoleHint, SourceSlice,
    TextSpan, UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("lua.rockspec");

pub const LUA_PREFERRED_PARSERS: &[ParserId] = &[
    files::lua::ID,
    ce_parser_common::json::ID,
    ce_parser_common::toml::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct RockspecParser;

impl ProjectParser for RockspecParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "luarocks"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["*.rockspec"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        low == ".luacheckrc" || low == ".luarc.json" || low == "stylua.toml"
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["lua_modules", ".luarocks"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        LUA_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
        let mut deps = Vec::new();
        let mut props = Vec::new();
        let mut entries = Vec::new();

        let mut pkg_name: Option<&str> = None;
        let mut in_deps = false;
        let mut in_test_deps = false;
        let mut in_modules = false;
        let mut has_bin = false;

        let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
        let mut line_idx = 0u32;
        for raw_line in body.split_inclusive('\n') {
            parse_rockspec_line(
                source,
                raw_line,
                line_start,
                line_idx,
                &mut arena,
                &mut deps,
                &mut props,
                &mut entries,
                &mut pkg_name,
                &mut in_deps,
                &mut in_test_deps,
                &mut in_modules,
                &mut has_bin,
            );
            line_start += raw_line.len();
            line_idx += 1;
        }
        if line_start < source.len() {
            parse_rockspec_line(
                source,
                &source[line_start..],
                line_start,
                line_idx,
                &mut arena,
                &mut deps,
                &mut props,
                &mut entries,
                &mut pkg_name,
                &mut in_deps,
                &mut in_test_deps,
                &mut in_modules,
                &mut has_bin,
            );
        }

        let stem = ctx.file_stem();
        let fallback_name = stem.split('-').next().unwrap_or(stem);
        let proj_name = pkg_name.unwrap_or(fallback_name);
        let role_hint = if has_bin {
            ProjectRoleHint::Cli
        } else {
            ProjectRoleHint::Library
        };

        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: source.lines().count().saturating_sub(1) as u32,
            end_col: 0,
        };
        let eco = arena.intern_str("luarocks");
        let ptype = arena.intern_str("luarocks");
        let name_slice = arena.intern_str(proj_name);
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
                role_hint,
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

#[allow(clippy::too_many_arguments)]
fn parse_rockspec_line<'a>(
    source: &'a str,
    raw_line: &'a str,
    line_start: usize,
    line_0based: u32,
    arena: &mut UastArena,
    deps: &mut Vec<NodeId>,
    props: &mut Vec<NodeId>,
    entries: &mut Vec<NodeId>,
    pkg_name: &mut Option<&'a str>,
    in_deps: &mut bool,
    in_test_deps: &mut bool,
    in_modules: &mut bool,
    has_bin: &mut bool,
) {
    let trimmed = raw_line.trim();
    if trimmed.is_empty() || trimmed.starts_with("--") {
        return;
    }
    let abs_start = line_start + (raw_line.len() - raw_line.trim_start().len());
    let sp = line_span(abs_start, abs_start + trimmed.len(), line_0based);

    if trimmed.starts_with("package")
        && let Some((_, rhs)) = trimmed.split_once('=')
        && let Some(val) = extract_quoted(rhs)
    {
        *pkg_name = Some(val);
        return;
    }

    if trimmed.starts_with("version")
        && let Some((_, rhs)) = trimmed.split_once('=')
        && let Some(val) = extract_quoted(rhs)
    {
        let k = arena.intern_str("version");
        let off = subslice_offset(source, val);
        props.push(arena.alloc(
            sp,
            NodePayload::BuildProperty {
                key: k,
                value: SourceSlice::new(off, off + val.len()),
            },
        ));
        return;
    }

    if trimmed.starts_with("dependencies") && trimmed.contains('{') {
        *in_deps = true;
        if trimmed.contains('}') {
            parse_dep_strings(source, trimmed, sp, DependencyScope::Runtime, arena, deps, props);
            *in_deps = false;
        }
        return;
    }

    if trimmed.starts_with("test_dependencies") && trimmed.contains('{') {
        *in_test_deps = true;
        if trimmed.contains('}') {
            parse_dep_strings(source, trimmed, sp, DependencyScope::Test, arena, deps, props);
            *in_test_deps = false;
        }
        return;
    }

    if trimmed.starts_with("modules") && trimmed.contains('{') {
        *in_modules = true;
        return;
    }

    if trimmed.starts_with("bin") && trimmed.contains('{') {
        *has_bin = true;
        return;
    }

    if *in_deps {
        parse_dep_strings(source, trimmed, sp, DependencyScope::Runtime, arena, deps, props);
        if trimmed.contains('}') {
            *in_deps = false;
        }
        return;
    }

    if *in_test_deps {
        parse_dep_strings(source, trimmed, sp, DependencyScope::Test, arena, deps, props);
        if trimmed.contains('}') {
            *in_test_deps = false;
        }
        return;
    }

    if *in_modules {
        if let Some((_, rhs)) = trimmed.split_once('=')
            && let Some(path_val) = extract_quoted(rhs)
        {
            let off = subslice_offset(source, path_val);
            entries.push(arena.alloc(
                sp,
                NodePayload::FileEntry {
                    path: SourceSlice::new(off, off + path_val.len()),
                    kind: FileEntryKind::Source,
                },
            ));
        }
        if trimmed.contains('}') {
            *in_modules = false;
        }
    }
}

fn parse_dep_strings(
    source: &str,
    line: &str,
    sp: TextSpan,
    scope: DependencyScope,
    arena: &mut UastArena,
    deps: &mut Vec<NodeId>,
    props: &mut Vec<NodeId>,
) {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let q = bytes[i];
            let start = i + 1;
            let mut j = start;
            while j < bytes.len() && bytes[j] != q {
                j += 1;
            }
            if j < bytes.len() {
                let spec = line[start..j].trim();
                if !spec.is_empty() {
                    let mut split = spec.splitn(2, |c: char| {
                        c.is_whitespace() || matches!(c, '>' | '<' | '=' | '~')
                    });
                    let name = split.next().unwrap_or("").trim();
                    let ver = spec[name.len()..].trim();
                    if name.eq_ignore_ascii_case("lua") {
                        let k = arena.intern_str("lua");
                        let v_slice = if ver.is_empty() {
                            SourceSlice::EMPTY
                        } else {
                            let off = subslice_offset(source, ver);
                            SourceSlice::new(off, off + ver.len())
                        };
                        props.push(arena.alloc(
                            sp,
                            NodePayload::BuildProperty {
                                key: k,
                                value: v_slice,
                            },
                        ));
                    } else if !name.is_empty() {
                        let n_off = subslice_offset(source, name);
                        let v_slice = if ver.is_empty() {
                            SourceSlice::EMPTY
                        } else {
                            let v_off = subslice_offset(source, ver);
                            SourceSlice::new(v_off, v_off + ver.len())
                        };
                        deps.push(arena.alloc(
                            sp,
                            NodePayload::PackageDependency {
                                name: SourceSlice::new(n_off, n_off + name.len()),
                                version: v_slice,
                                scope,
                                is_workspace_inherited: false,
                            },
                        ));
                    }
                }
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
}

fn extract_quoted(s: &str) -> Option<&str> {
    for q in ['"', '\''] {
        if let Some(start) = s.find(q) {
            let rest = &s[start + 1..];
            if let Some(end) = rest.find(q) {
                let inner = rest[..end].trim();
                if !inner.is_empty() {
                    return Some(inner);
                }
            }
        }
    }
    None
}
