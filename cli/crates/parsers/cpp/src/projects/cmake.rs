//! Pure UAST CMake project manifest parser (`CMakeLists.txt`).
//!
//! Zero `std::fs`: parses only `ctx.source` into `ProjectDeclaration` + `PackageDependency`
//! (`find_package`) + `ProjectReference` (`add_subdirectory`) + `BuildProperty` + `FileEntry`.

use ce_parser_sdk::{
    ParseContext, ParseResult, ParserId, ProjectParser, line_span, subslice_offset,
};
use ce_uast::{
    DependencyScope, FileEntryKind, NodeId, NodePayload, ProjectRefKind, ProjectRoleHint,
    SourceSlice, TextSpan, UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("cpp.cmake");

pub const CPP_PREFERRED_PARSERS: &[ParserId] = &[
    files::c::ID,
    files::cpp::ID,
    files::cmake::ID,
    ce_parser_common::make::ID,
    ce_parser_common::json::ID,
    ce_parser_common::yaml::ID,
];

const TARGET_SKIP_KEYWORDS: &[&str] = &[
    "STATIC",
    "SHARED",
    "MODULE",
    "OBJECT",
    "INTERFACE",
    "IMPORTED",
    "ALIAS",
    "GLOBAL",
    "WIN32",
    "MACOSX_BUNDLE",
    "EXCLUDE_FROM_ALL",
];

#[derive(Debug, Default, Clone, Copy)]
pub struct CmakeProjectParser;

impl ProjectParser for CmakeProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "cmake"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["CMakeLists.txt"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        low == "cmakepresets.json"
            || low == "cmakeuserpresets.json"
            || low == "compile_commands.json"
            || low == "vcpkg.json"
            || low == "conanfile.txt"
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &[
            "build",
            "cmake-build-debug",
            "cmake-build-release",
            ".cache",
            "out",
            "third_party",
        ]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        CPP_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
        let mut deps = Vec::new();
        let mut proj_refs = Vec::new();
        let mut props = Vec::new();
        let mut entries = Vec::new();

        let mut project_name: Option<&str> = None;
        let mut has_exec = false;
        let mut has_test = false;

        let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
        let mut line_idx = 0u32;
        for raw_line in body.split_inclusive('\n') {
            parse_cmake_line(
                source,
                raw_line,
                line_start,
                line_idx,
                &mut arena,
                &mut deps,
                &mut proj_refs,
                &mut props,
                &mut entries,
                &mut project_name,
                &mut has_exec,
                &mut has_test,
            );
            line_start += raw_line.len();
            line_idx += 1;
        }
        if line_start < source.len() {
            parse_cmake_line(
                source,
                &source[line_start..],
                line_start,
                line_idx,
                &mut arena,
                &mut deps,
                &mut proj_refs,
                &mut props,
                &mut entries,
                &mut project_name,
                &mut has_exec,
                &mut has_test,
            );
        }

        let fallback_name = parent_dir_name(ctx.file_path).unwrap_or("cmake-root");
        let name_str = project_name.unwrap_or(fallback_name);
        let name_slice = arena.intern_str(name_str);
        let pkg_slice = arena.intern_str(name_str);
        let eco_slice = arena.intern_str("cmake");
        let ptype_slice = arena.intern_str("cmake");

        let low_name = name_str.to_ascii_lowercase();
        let is_test = (has_test && !has_exec)
            || low_name.ends_with("_test")
            || low_name.ends_with("_tests")
            || low_name.ends_with("tests");
        let role_hint = if is_test {
            ProjectRoleHint::TestSuite
        } else if has_exec {
            ProjectRoleHint::Cli
        } else {
            ProjectRoleHint::Library
        };

        let dep_range = arena.push_children(&deps);
        let ref_range = arena.push_children(&proj_refs);
        let prop_range = arena.push_children(&props);
        let entry_range = arena.push_children(&entries);

        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: source.lines().count().saturating_sub(1) as u32,
            end_col: 0,
        };

        let proj_id = arena.alloc(
            doc_span,
            NodePayload::ProjectDeclaration {
                name: name_slice,
                package_name: pkg_slice,
                ecosystem: eco_slice,
                project_type: ptype_slice,
                role_hint,
                is_test,
                dependencies: dep_range,
                project_refs: ref_range,
                properties: prop_range,
                entries: entry_range,
            },
        );
        arena.set_parents(dep_range, proj_id);
        arena.set_parents(ref_range, proj_id);
        arena.set_parents(prop_range, proj_id);
        arena.set_parents(entry_range, proj_id);

        let children = arena.push_children(&[proj_id]);
        let doc = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, doc);
        arena.root = Some(doc);
        Ok((arena, doc))
    }
}

#[allow(clippy::too_many_arguments)]
fn parse_cmake_line<'a>(
    source: &'a str,
    raw_line: &'a str,
    line_start: usize,
    line_0based: u32,
    arena: &mut UastArena,
    deps: &mut Vec<NodeId>,
    proj_refs: &mut Vec<NodeId>,
    props: &mut Vec<NodeId>,
    entries: &mut Vec<NodeId>,
    project_name: &mut Option<&'a str>,
    has_exec: &mut bool,
    has_test: &mut bool,
) {
    let trimmed = raw_line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return;
    }
    let abs_start = line_start + (raw_line.len() - raw_line.trim_start().len());
    let sp = line_span(abs_start, abs_start + trimmed.len(), line_0based);

    let Some(open_paren) = trimmed.find('(') else {
        return;
    };
    let cmd = trimmed[..open_paren].trim();
    let rest = &trimmed[open_paren + 1..];
    let inner = rest.split(')').next().unwrap_or(rest);
    let tokens: Vec<&'a str> = inner
        .split_whitespace()
        .map(|t| t.trim_matches(['"', '\'']))
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.is_empty() {
        return;
    }

    match cmd.to_ascii_lowercase().as_str() {
        "project" => {
            let tok = tokens[0];
            if project_name.is_none() && !tok.starts_with('$') {
                *project_name = Some(tok);
            }
            if let Some(vpos) = tokens.iter().position(|t| t.eq_ignore_ascii_case("VERSION"))
                && let Some(&ver) = tokens.get(vpos + 1)
            {
                let k = arena.intern_str("VERSION");
                let off = subslice_offset(source, ver);
                props.push(arena.alloc(
                    sp,
                    NodePayload::BuildProperty {
                        key: k,
                        value: SourceSlice::new(off, off + ver.len()),
                    },
                ));
            }
        }
        "find_package" => {
            let pkg = tokens[0];
            if !pkg.starts_with('$') {
                let low = pkg.to_ascii_lowercase();
                if low == "gtest" || low == "catch2" || low == "doctest" {
                    *has_test = true;
                }
                let p_off = subslice_offset(source, pkg);
                let version = tokens
                    .get(1)
                    .copied()
                    .filter(|v| v.chars().next().is_some_and(|c| c.is_ascii_digit()));
                let v_slice = match version {
                    Some(v) => {
                        let off = subslice_offset(source, v);
                        SourceSlice::new(off, off + v.len())
                    }
                    None => SourceSlice::EMPTY,
                };
                deps.push(arena.alloc(
                    sp,
                    NodePayload::PackageDependency {
                        name: SourceSlice::new(p_off, p_off + pkg.len()),
                        version: v_slice,
                        scope: if low == "gtest" || low == "catch2" || low == "doctest" {
                            DependencyScope::Test
                        } else {
                            DependencyScope::Runtime
                        },
                        is_workspace_inherited: false,
                    },
                ));
            }
        }
        "add_subdirectory" => {
            let sub = tokens[0];
            if !sub.starts_with('$') {
                let off = subslice_offset(source, sub);
                proj_refs.push(arena.alloc(
                    sp,
                    NodePayload::ProjectReference {
                        target_path: SourceSlice::new(off, off + sub.len()),
                        alias: SourceSlice::EMPTY,
                        kind: ProjectRefKind::ProjectRef,
                    },
                ));
            }
        }
        "add_executable" => {
            *has_exec = true;
            collect_source_entries(source, &tokens[1..], sp, arena, entries);
        }
        "add_library" => {
            collect_source_entries(source, &tokens[1..], sp, arena, entries);
        }
        "enable_testing" | "add_test" => {
            *has_test = true;
        }
        "cmake_minimum_required" => {
            if let Some(vpos) = tokens.iter().position(|t| t.eq_ignore_ascii_case("VERSION"))
                && let Some(&ver) = tokens.get(vpos + 1)
            {
                let k = arena.intern_str("cmake_minimum_required");
                let off = subslice_offset(source, ver);
                props.push(arena.alloc(
                    sp,
                    NodePayload::BuildProperty {
                        key: k,
                        value: SourceSlice::new(off, off + ver.len()),
                    },
                ));
            }
        }
        "set" if tokens.len() >= 2 => {
            let key = tokens[0];
            if key.starts_with("CMAKE_") {
                let k_off = subslice_offset(source, key);
                let val = tokens[1];
                let v_off = subslice_offset(source, val);
                props.push(arena.alloc(
                    sp,
                    NodePayload::BuildProperty {
                        key: SourceSlice::new(k_off, k_off + key.len()),
                        value: SourceSlice::new(v_off, v_off + val.len()),
                    },
                ));
            }
        }
        _ => {}
    }
}

fn collect_source_entries(
    source: &str,
    tokens: &[&str],
    sp: TextSpan,
    arena: &mut UastArena,
    entries: &mut Vec<NodeId>,
) {
    for &tok in tokens {
        if TARGET_SKIP_KEYWORDS
            .iter()
            .any(|k| k.eq_ignore_ascii_case(tok))
            || tok.starts_with('$')
            || tok.starts_with('-')
        {
            continue;
        }
        if matches!(
            tok.rsplit('.').next().map(str::to_ascii_lowercase).as_deref(),
            Some("c" | "cc" | "cpp" | "cxx" | "h" | "hh" | "hpp" | "hxx" | "inl" | "cu")
        ) {
            let off = subslice_offset(source, tok);
            entries.push(arena.alloc(
                sp,
                NodePayload::FileEntry {
                    path: SourceSlice::new(off, off + tok.len()),
                    kind: FileEntryKind::Source,
                },
            ));
        }
    }
}

fn parent_dir_name(rel_path: &str) -> Option<&str> {
    let norm = rel_path.trim_matches(['/', '\\']);
    let (dir, _) = norm.rsplit_once(['/', '\\'])?;
    let base = dir.rsplit(['/', '\\']).next().unwrap_or(dir);
    (!base.is_empty()).then_some(base)
}
