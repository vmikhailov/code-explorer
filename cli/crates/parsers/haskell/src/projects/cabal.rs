//! Pure UAST Haskell manifest parser (`*.cabal`, `stack.yaml`, `cabal.project`).
//!
//! Zero `std::fs`: parses only `ctx.source` into `ProjectDeclaration` / `WorkspaceDeclaration`
//! + `PackageDependency` + `ProjectReference` + `BuildProperty` + `FileEntry`.

use ce_parser_sdk::{
    ParseContext, ParseResult, ParserId, ProjectParser, line_span, subslice_offset,
};
use ce_uast::{
    DependencyScope, FileEntryKind, NodeId, NodePayload, NodeRange, ProjectRefKind,
    ProjectRoleHint, SourceSlice, TextSpan, UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("haskell.cabal");

pub const HASKELL_PREFERRED_PARSERS: &[ParserId] = &[
    files::haskell::ID,
    ce_parser_common::yaml::ID,
    ce_parser_common::json::ID,
    ce_parser_common::sql::ID,
    ce_parser_common::markdown::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct CabalParser;

impl ProjectParser for CabalParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "haskell"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["*.cabal", "stack.yaml", "cabal.project"]
    }

    fn is_aggregator_manifest(&self, file_name: &str) -> bool {
        file_name.eq_ignore_ascii_case("cabal.project")
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        low == "stack.yaml" || low == "cabal.project" || low == "package.yaml" || low == "hie.yaml"
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["dist-newstyle", ".stack-work", "dist"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        HASKELL_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let fname = ctx.file_name();
        if fname.eq_ignore_ascii_case("cabal.project") {
            return parse_cabal_project(ctx);
        }
        if fname.eq_ignore_ascii_case("stack.yaml") {
            return parse_stack_yaml(ctx);
        }
        parse_cabal_file(ctx)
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

fn parse_cabal_project(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 48).max(16));
    let mut members = Vec::new();
    let mut props = Vec::new();

    let mut in_packages = false;
    let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
    for (idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let trimmed = raw_line.trim();
        let abs_start = line_start + (raw_line.len() - raw_line.trim_start().len());
        let sp = line_span(abs_start, abs_start + trimmed.len(), idx as u32);
        line_start += raw_line.len();

        if trimmed.is_empty() || trimmed.starts_with("--") {
            continue;
        }
        let indent = raw_line.len() - raw_line.trim_start().len();
        if indent == 0 {
            in_packages = false;
            if let Some((key, val)) = trimmed.split_once(':') {
                let k_low = key.trim().to_ascii_lowercase();
                let v = val.trim();
                if k_low == "packages" {
                    in_packages = true;
                    if !v.is_empty() {
                        push_cabal_member(&mut arena, source, sp, v, &mut members);
                    }
                } else if !v.is_empty() {
                    let k_slice = arena.intern_str(key.trim());
                    let off = subslice_offset(source, v);
                    props.push(arena.alloc(
                        sp,
                        NodePayload::BuildProperty {
                            key: k_slice,
                            value: SourceSlice::new(off, off + v.len()),
                        },
                    ));
                }
            }
        } else if in_packages {
            push_cabal_member(&mut arena, source, sp, trimmed, &mut members);
        }
    }

    let doc_span = doc_span_for(source);
    let ws_name = arena.intern_str("cabal-workspace");
    let eco = arena.intern_str("haskell");
    let member_range = arena.push_children(&members);
    let prop_range = arena.push_children(&props);
    let ws = arena.alloc(
        doc_span,
        NodePayload::WorkspaceDeclaration {
            name: ws_name,
            ecosystem: eco,
            members: member_range,
            dependencies: NodeRange::EMPTY,
            properties: prop_range,
        },
    );
    let children = arena.push_children(&[ws]);
    let doc = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    Ok((arena, doc))
}

fn push_cabal_member(
    arena: &mut UastArena,
    source: &str,
    sp: TextSpan,
    raw: &str,
    out: &mut Vec<NodeId>,
) {
    for tok in raw.split([',', ' ', '\t']) {
        let clean = tok.trim().trim_matches(['"', '\'']);
        if !clean.is_empty() && !clean.starts_with("--") {
            let off = subslice_offset(source, clean);
            out.push(arena.alloc(
                sp,
                NodePayload::ProjectReference {
                    target_path: SourceSlice::new(off, off + clean.len()),
                    alias: SourceSlice::EMPTY,
                    kind: ProjectRefKind::WorkspaceGlob,
                },
            ));
        }
    }
}

fn parse_stack_yaml(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 48).max(16));
    let mut members = Vec::new();
    let mut deps = Vec::new();
    let mut props = Vec::new();

    let mut section: Option<&str> = None;
    let mut has_subdir_packages = false;
    let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
    for (idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let trimmed = raw_line.trim();
        let abs_start = line_start + (raw_line.len() - raw_line.trim_start().len());
        let sp = line_span(abs_start, abs_start + trimmed.len(), idx as u32);
        line_start += raw_line.len();

        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = raw_line.len() - raw_line.trim_start().len();
        if indent == 0 {
            section = None;
            if let Some((key, val)) = trimmed.split_once(':') {
                let k = key.trim();
                let v = val.trim().trim_matches(['"', '\'']);
                match k {
                    "packages" => section = Some("packages"),
                    "extra-deps" => section = Some("extra-deps"),
                    "resolver" | "snapshot" if !v.is_empty() => {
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
                    _ => {}
                }
            }
        } else if let Some(item) = trimmed.strip_prefix('-') {
            let val = item.trim().trim_matches(['"', '\'']);
            if val.is_empty() || val.starts_with('#') {
                continue;
            }
            match section {
                Some("packages") => {
                    if val != "." && val != "./" {
                        has_subdir_packages = true;
                    }
                    let off = subslice_offset(source, val);
                    members.push(arena.alloc(
                        sp,
                        NodePayload::ProjectReference {
                            target_path: SourceSlice::new(off, off + val.len()),
                            alias: SourceSlice::EMPTY,
                            kind: ProjectRefKind::WorkspaceGlob,
                        },
                    ));
                }
                Some("extra-deps") => {
                    if let Some((pkg, ver)) = split_hackage_pkg_ver(val) {
                        let p_off = subslice_offset(source, pkg);
                        let v_slice = match ver {
                            Some(v) => {
                                let v_off = subslice_offset(source, v);
                                SourceSlice::new(v_off, v_off + v.len())
                            }
                            None => SourceSlice::EMPTY,
                        };
                        deps.push(arena.alloc(
                            sp,
                            NodePayload::PackageDependency {
                                name: SourceSlice::new(p_off, p_off + pkg.len()),
                                version: v_slice,
                                scope: DependencyScope::Runtime,
                                is_workspace_inherited: false,
                            },
                        ));
                    }
                }
                _ => {}
            }
        }
    }

    let doc_span = doc_span_for(source);
    let eco = arena.intern_str("haskell");
    let dep_range = arena.push_children(&deps);
    let prop_range = arena.push_children(&props);
    let member_range = arena.push_children(&members);

    let root_child = if has_subdir_packages {
        let ws_name = arena.intern_str("stack-workspace");
        arena.alloc(
            doc_span,
            NodePayload::WorkspaceDeclaration {
                name: ws_name,
                ecosystem: eco,
                members: member_range,
                dependencies: dep_range,
                properties: prop_range,
            },
        )
    } else {
        let proj_name = arena.intern_str(ctx.file_stem());
        let ptype = arena.intern_str("stack");
        arena.alloc(
            doc_span,
            NodePayload::ProjectDeclaration {
                name: proj_name,
                package_name: proj_name,
                ecosystem: eco,
                project_type: ptype,
                role_hint: ProjectRoleHint::Application,
                is_test: false,
                dependencies: dep_range,
                project_refs: member_range,
                properties: prop_range,
                entries: NodeRange::EMPTY,
            },
        )
    };

    let children = arena.push_children(&[root_child]);
    let doc = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    Ok((arena, doc))
}

fn parse_cabal_file(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
    let mut deps = Vec::new();
    let mut props = Vec::new();
    let mut entries = Vec::new();

    let mut pkg_name: Option<&str> = None;
    let mut has_executable = false;
    let mut has_web_dep = false;
    let mut cur_scope = DependencyScope::Runtime;
    let mut in_build_depends = false;
    let mut build_depends_indent = 0usize;

    let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
    for (idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let trimmed = raw_line.trim();
        let indent = raw_line.len() - raw_line.trim_start().len();
        let abs_start = line_start + indent;
        let sp = line_span(abs_start, abs_start + trimmed.len(), idx as u32);
        line_start += raw_line.len();

        if trimmed.is_empty() || trimmed.starts_with("--") {
            continue;
        }

        if indent == 0 {
            in_build_depends = false;
            let low = trimmed.to_ascii_lowercase();
            if low.starts_with("executable ") || low == "executable" {
                has_executable = true;
                cur_scope = DependencyScope::Runtime;
                continue;
            }
            if low.starts_with("test-suite ") || low == "test-suite" {
                cur_scope = DependencyScope::Test;
                continue;
            }
            if low.starts_with("benchmark ") || low == "benchmark" {
                cur_scope = DependencyScope::Dev;
                continue;
            }
            if low.starts_with("library") || low.starts_with("common ") {
                cur_scope = DependencyScope::Runtime;
                continue;
            }
        }

        if in_build_depends && indent > build_depends_indent {
            parse_cabal_depends_line(
                source,
                trimmed,
                sp,
                cur_scope,
                &mut arena,
                &mut deps,
                &mut has_web_dep,
            );
            continue;
        } else if in_build_depends {
            in_build_depends = false;
        }

        if let Some((key, val)) = trimmed.split_once(':') {
            let k = key.trim();
            let k_low = k.to_ascii_lowercase();
            let v = val.trim();
            match k_low.as_str() {
                "name" if indent == 0 && !v.is_empty() => {
                    pkg_name = Some(v);
                }
                "version" | "cabal-version" | "license" | "default-language" if !v.is_empty() => {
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
                "hs-source-dirs" if !v.is_empty() => {
                    for dir in v.split(',') {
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
                "build-depends" => {
                    in_build_depends = true;
                    build_depends_indent = indent;
                    if !v.is_empty() {
                        parse_cabal_depends_line(
                            source,
                            v,
                            sp,
                            cur_scope,
                            &mut arena,
                            &mut deps,
                            &mut has_web_dep,
                        );
                    }
                }
                _ => {}
            }
        }
    }

    let proj_name = pkg_name.unwrap_or_else(|| ctx.file_stem());
    let name_slice = arena.intern_str(proj_name);
    let eco = arena.intern_str("haskell");
    let ptype = arena.intern_str("cabal");
    let role_hint = if has_executable && has_web_dep {
        ProjectRoleHint::Service
    } else if has_executable {
        ProjectRoleHint::Cli
    } else {
        ProjectRoleHint::Library
    };

    let doc_span = doc_span_for(source);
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

fn parse_cabal_depends_line(
    source: &str,
    line: &str,
    sp: TextSpan,
    scope: DependencyScope,
    arena: &mut UastArena,
    deps: &mut Vec<NodeId>,
    has_web_dep: &mut bool,
) {
    let clean_line = line.split("--").next().unwrap_or(line);
    for item in clean_line.split(',') {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        let mut parts = item.splitn(2, |c: char| {
            c.is_whitespace() || matches!(c, '>' | '<' | '=' | '^')
        });
        let pkg = parts.next().unwrap_or("").trim();
        if pkg.is_empty() {
            continue;
        }
        let low = pkg.to_ascii_lowercase();
        if matches!(
            low.as_str(),
            "servant" | "servant-server" | "warp" | "wai" | "scotty" | "yesod" | "snap"
        ) {
            *has_web_dep = true;
        }
        let ver_raw = item[pkg.len()..].trim();
        let p_off = subslice_offset(source, pkg);
        let v_slice = if ver_raw.is_empty() {
            SourceSlice::EMPTY
        } else {
            let v_off = subslice_offset(source, ver_raw);
            SourceSlice::new(v_off, v_off + ver_raw.len())
        };
        deps.push(arena.alloc(
            sp,
            NodePayload::PackageDependency {
                name: SourceSlice::new(p_off, p_off + pkg.len()),
                version: v_slice,
                scope,
                is_workspace_inherited: false,
            },
        ));
    }
}

/// Splits `foo-bar-1.2.3@rev:0` into `("foo-bar", Some("1.2.3"))`.
fn split_hackage_pkg_ver(spec: &str) -> Option<(&str, Option<&str>)> {
    let base = spec.split('@').next().unwrap_or(spec).trim();
    if base.is_empty() {
        return None;
    }
    if let Some(dash) = base.rfind('-') {
        let tail = &base[dash + 1..];
        if tail.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            return Some((&base[..dash], Some(tail)));
        }
    }
    Some((base, None))
}
