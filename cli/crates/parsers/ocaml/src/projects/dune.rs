//! Pure UAST OCaml manifest parser (`dune-project`, `*.opam`).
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

pub const ID: ParserId = ParserId("ocaml.dune");

pub const OCAML_PREFERRED_PARSERS: &[ParserId] = &[
    files::ocaml::ID,
    ce_parser_common::json::ID,
    ce_parser_common::yaml::ID,
    ce_parser_common::sql::ID,
    ce_parser_common::markdown::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct DuneParser;

impl ProjectParser for DuneParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "ocaml"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["dune-project", "*.opam"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        low == "dune" || low == "dune-workspace" || low == ".ocamlformat"
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["_build", "_opam", ".dune"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        OCAML_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        if ctx.file_name().to_ascii_lowercase().ends_with(".opam") {
            return parse_opam_file(ctx);
        }
        parse_dune_project(ctx)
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

fn parse_dune_project(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 48).max(24));
    let mut deps = Vec::new();
    let mut props = Vec::new();

    let mut proj_name: Option<&str> = None;
    let mut has_web_dep = false;
    let mut in_depends = false;
    let mut depends_depth = 0i32;

    let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
    for (idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let trimmed = raw_line.split(';').next().unwrap_or(raw_line).trim();
        let abs_start = line_start + (raw_line.len() - raw_line.trim_start().len());
        let sp = line_span(abs_start, abs_start + trimmed.len(), idx as u32);
        line_start += raw_line.len();

        if trimmed.is_empty() {
            continue;
        }

        if proj_name.is_none()
            && let Some(rest) = trimmed.strip_prefix("(name ")
        {
            let n = rest
                .trim()
                .trim_end_matches(')')
                .trim_matches('"')
                .trim();
            if !n.is_empty() {
                proj_name = Some(n);
            }
        }

        if let Some(rest) = trimmed.strip_prefix("(lang ") {
            let val = rest.trim().trim_end_matches(')').trim();
            if !val.is_empty() {
                let k = arena.intern_str("lang");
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

        if let Some(rest) = trimmed.strip_prefix("(version ") {
            let val = rest.trim().trim_end_matches(')').trim_matches('"').trim();
            if !val.is_empty() {
                let k = arena.intern_str("version");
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

        if trimmed.starts_with("(depends") {
            in_depends = true;
            depends_depth = paren_delta(trimmed);
            let after = trimmed.strip_prefix("(depends").unwrap_or("").trim();
            if !after.is_empty() {
                extract_dune_dep_from_line(
                    source,
                    after,
                    sp,
                    &mut arena,
                    &mut deps,
                    &mut has_web_dep,
                );
            }
            if depends_depth <= 0 {
                in_depends = false;
            }
            continue;
        }

        if in_depends {
            extract_dune_dep_from_line(
                source,
                trimmed,
                sp,
                &mut arena,
                &mut deps,
                &mut has_web_dep,
            );
            depends_depth += paren_delta(trimmed);
            if depends_depth <= 0 {
                in_depends = false;
            }
        }
    }

    let name = proj_name.unwrap_or_else(|| {
        let stem = ctx.file_stem();
        if stem.eq_ignore_ascii_case("dune-project") {
            "ocaml-project"
        } else {
            stem
        }
    });
    let name_slice = arena.intern_str(name);
    let eco = arena.intern_str("ocaml");
    let ptype = arena.intern_str("dune");
    let role_hint = if has_web_dep {
        ProjectRoleHint::Service
    } else {
        ProjectRoleHint::Library
    };

    let doc_span = doc_span_for(source);
    let dep_range = arena.push_children(&deps);
    let prop_range = arena.push_children(&props);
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
            entries: NodeRange::EMPTY,
        },
    );
    let children = arena.push_children(&[proj]);
    let doc = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    Ok((arena, doc))
}

fn extract_dune_dep_from_line(
    source: &str,
    line: &str,
    sp: TextSpan,
    arena: &mut UastArena,
    deps: &mut Vec<NodeId>,
    has_web_dep: &mut bool,
) {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed == ")" {
        return;
    }
    let scope = if trimmed.contains(":with-test") {
        DependencyScope::Test
    } else if trimmed.contains(":with-doc") {
        DependencyScope::Dev
    } else if trimmed.contains(":build") {
        DependencyScope::Build
    } else {
        DependencyScope::Runtime
    };

    let pkg = trimmed
        .trim_start_matches('(')
        .split(|c: char| c.is_whitespace() || c == ')')
        .next()
        .unwrap_or("")
        .trim_matches('"');
    if pkg.is_empty() || pkg.starts_with(':') || matches!(pkg, "and" | "or" | "not") {
        return;
    }
    if is_ocaml_web_pkg(pkg) {
        *has_web_dep = true;
    }
    let off = subslice_offset(source, pkg);
    deps.push(arena.alloc(
        sp,
        NodePayload::PackageDependency {
            name: SourceSlice::new(off, off + pkg.len()),
            version: SourceSlice::EMPTY,
            scope,
            is_workspace_inherited: false,
        },
    ));
}

fn parse_opam_file(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 48).max(24));
    let mut deps = Vec::new();
    let mut props = Vec::new();

    let mut pkg_name: Option<&str> = None;
    let mut has_web_dep = false;
    let mut in_depends = false;

    let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
    for (idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let trimmed = raw_line.split('#').next().unwrap_or(raw_line).trim();
        let abs_start = line_start + (raw_line.len() - raw_line.trim_start().len());
        let sp = line_span(abs_start, abs_start + trimmed.len(), idx as u32);
        line_start += raw_line.len();

        if trimmed.is_empty() {
            continue;
        }

        if in_depends {
            if trimmed.starts_with(']') {
                in_depends = false;
                continue;
            }
            if let Some(dep_name) = first_quoted(trimmed) {
                if is_ocaml_web_pkg(dep_name) {
                    has_web_dep = true;
                }
                let scope = if trimmed.contains("with-test") {
                    DependencyScope::Test
                } else if trimmed.contains("with-doc") {
                    DependencyScope::Dev
                } else if trimmed.contains("build") {
                    DependencyScope::Build
                } else {
                    DependencyScope::Runtime
                };
                let off = subslice_offset(source, dep_name);
                deps.push(arena.alloc(
                    sp,
                    NodePayload::PackageDependency {
                        name: SourceSlice::new(off, off + dep_name.len()),
                        version: SourceSlice::EMPTY,
                        scope,
                        is_workspace_inherited: false,
                    },
                ));
            }
            if trimmed.contains(']') {
                in_depends = false;
            }
            continue;
        }

        if let Some((key, val)) = trimmed.split_once(':') {
            let k = key.trim();
            let v = val.trim();
            match k {
                "name" => {
                    if let Some(q) = first_quoted(v) {
                        pkg_name = Some(q);
                    }
                }
                "version" | "opam-version" | "synopsis" => {
                    if let Some(q) = first_quoted(v) {
                        let k_slice = arena.intern_str(k);
                        let off = subslice_offset(source, q);
                        props.push(arena.alloc(
                            sp,
                            NodePayload::BuildProperty {
                                key: k_slice,
                                value: SourceSlice::new(off, off + q.len()),
                            },
                        ));
                    }
                }
                "depends" => {
                    if v.contains('[') && !v.contains(']') {
                        in_depends = true;
                    } else if let Some(dep_name) = first_quoted(v) {
                        if is_ocaml_web_pkg(dep_name) {
                            has_web_dep = true;
                        }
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
                }
                _ => {}
            }
        }
    }

    let name = pkg_name.unwrap_or_else(|| ctx.file_stem());
    let name_slice = arena.intern_str(name);
    let eco = arena.intern_str("ocaml");
    let ptype = arena.intern_str("opam");
    let role_hint = if has_web_dep {
        ProjectRoleHint::Service
    } else {
        ProjectRoleHint::Library
    };

    let doc_span = doc_span_for(source);
    let dep_range = arena.push_children(&deps);
    let prop_range = arena.push_children(&props);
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
            entries: NodeRange::EMPTY,
        },
    );
    let children = arena.push_children(&[proj]);
    let doc = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    Ok((arena, doc))
}

fn paren_delta(s: &str) -> i32 {
    let mut d = 0i32;
    for b in s.bytes() {
        if b == b'(' {
            d += 1;
        } else if b == b')' {
            d -= 1;
        }
    }
    d
}

fn first_quoted(s: &str) -> Option<&str> {
    let start = s.find('"')?;
    let rest = &s[start + 1..];
    let end = rest.find('"')?;
    let val = rest[..end].trim();
    (!val.is_empty()).then_some(val)
}

fn is_ocaml_web_pkg(pkg: &str) -> bool {
    matches!(
        pkg,
        "dream" | "opium" | "cohttp-lwt-unix" | "httpaf" | "piaf" | "ocsigenserver"
    )
}
