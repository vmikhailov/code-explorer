//! Pure UAST Clojure project manifest parser (`project.clj` Leiningen & `deps.edn` tools.deps).
//!
//! Zero `std::fs`: parses only `ctx.source` into `ProjectDeclaration` + `PackageDependency` +
//! `ProjectReference` + `BuildProperty`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser, line_span, subslice_offset};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRefKind, ProjectRoleHint, SourceSlice,
    TextSpan, UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("jvm.clojure");

pub const CLOJURE_PREFERRED_PARSERS: &[ParserId] = &[
    files::clojure::ID,
    files::java::ID,
    ce_parser_common::json::ID,
    ce_parser_common::yaml::ID,
    ce_parser_common::sql::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct ClojureProjectParser;

impl ProjectParser for ClojureProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "jvm"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["project.clj", "deps.edn"]
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["target", ".cpcache", ".shadow-cljs"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        CLOJURE_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let fname = ctx.file_name();
        let is_lein = fname.eq_ignore_ascii_case("project.clj");
        let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
        let mut deps = Vec::new();
        let mut proj_refs = Vec::new();
        let mut props = Vec::new();
        let mut proj_name: Option<&str> = None;

        if is_lein {
            parse_project_clj(source, &mut arena, &mut proj_name, &mut deps, &mut props);
        } else {
            parse_deps_edn(source, &mut arena, &mut deps, &mut proj_refs);
        }

        let name = proj_name.unwrap_or_else(|| parent_dir_name(ctx.file_path));
        let lower = source.to_ascii_lowercase();
        let is_service = lower.contains("ring/ring")
            || lower.contains("compojure")
            || lower.contains("reitit")
            || lower.contains("pedestal")
            || lower.contains("http-kit");
        let role_hint = if is_service {
            ProjectRoleHint::Service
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
        let eco = arena.intern_str("jvm");
        let name_slice = arena.intern_str(name);
        let pkg_slice = arena.intern_str(name);
        let ptype = arena.intern_str(if is_lein { "leiningen" } else { "deps-edn" });
        let dep_range = arena.push_children(&deps);
        let ref_range = arena.push_children(&proj_refs);
        let prop_range = arena.push_children(&props);

        let proj = arena.alloc(
            doc_span,
            NodePayload::ProjectDeclaration {
                name: name_slice,
                package_name: pkg_slice,
                ecosystem: eco,
                project_type: ptype,
                role_hint,
                is_test: false,
                dependencies: dep_range,
                project_refs: ref_range,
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
}

fn parse_project_clj<'a>(
    source: &'a str,
    arena: &mut UastArena,
    proj_name: &mut Option<&'a str>,
    deps: &mut Vec<NodeId>,
    props: &mut Vec<NodeId>,
) {
    let mut in_deps = false;
    for (idx, raw_line) in source.lines().enumerate() {
        let line_0 = idx as u32;
        let line = raw_line.split(';').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if let Some(pos) = line.find("defproject") {
            let rest = line[pos + "defproject".len()..].trim();
            let mut toks = rest.split_whitespace();
            if let Some(n) = toks.next() {
                let clean = n.trim_matches(|c| c == '(' || c == ')');
                if !clean.is_empty() {
                    *proj_name = Some(clean);
                }
            }
            if let Some(v) = extract_first_quoted(rest) {
                let k = arena.intern_str("version");
                let off = subslice_offset(source, v);
                props.push(arena.alloc(
                    line_span(off, off + v.len(), line_0),
                    NodePayload::BuildProperty {
                        key: k,
                        value: SourceSlice::new(off, off + v.len()),
                    },
                ));
            }
        }
        if line.contains(":dependencies") {
            in_deps = true;
        }
        if in_deps {
            let mut rest = line;
            while let Some(open) = rest.find('[') {
                let after = &rest[open + 1..];
                let Some(close) = after.find(']') else {
                    break;
                };
                let inside = after[..close].trim();
                let mut toks = inside.split_whitespace();
                if let Some(coord) = toks.next()
                    && !coord.starts_with('[')
                    && !coord.starts_with(':')
                    && coord.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                {
                    let ver = extract_first_quoted(inside);
                    let off = subslice_offset(source, coord);
                    let ver_slice = match ver {
                        Some(v) => {
                            let v_off = subslice_offset(source, v);
                            SourceSlice::new(v_off, v_off + v.len())
                        }
                        None => SourceSlice::EMPTY,
                    };
                    deps.push(arena.alloc(
                        line_span(off, off + coord.len(), line_0),
                        NodePayload::PackageDependency {
                            name: SourceSlice::new(off, off + coord.len()),
                            version: ver_slice,
                            scope: DependencyScope::Runtime,
                            is_workspace_inherited: false,
                        },
                    ));
                }
                rest = &after[close + 1..];
            }
            if line.ends_with("]]") {
                in_deps = false;
            }
        }
    }
}

fn parse_deps_edn(
    source: &str,
    arena: &mut UastArena,
    deps: &mut Vec<NodeId>,
    proj_refs: &mut Vec<NodeId>,
) {
    for (idx, raw_line) in source.lines().enumerate() {
        let line_0 = idx as u32;
        let line = raw_line.split(';').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let marker = line
            .find(":local/root")
            .map(|p| (p, true))
            .or_else(|| line.find(":mvn/version").map(|p| (p, false)));
        if let Some((m_pos, is_local)) = marker
            && let Some(brace) = line[..m_pos].rfind('{')
        {
            let before = line[..brace].trim();
            let coord = before
                .split_whitespace()
                .last()
                .unwrap_or("")
                .trim_start_matches('{');
            let map_body = &line[brace..];
            if !coord.is_empty() && coord.contains('/') && !coord.starts_with(':') {
                if is_local
                    && let Some(lr_pos) = map_body.find(":local/root")
                    && let Some(path) =
                        extract_first_quoted(&map_body[lr_pos + ":local/root".len()..])
                {
                    let off = subslice_offset(source, path);
                    let alias_off = subslice_offset(source, coord);
                    proj_refs.push(arena.alloc(
                        line_span(off, off + path.len(), line_0),
                        NodePayload::ProjectReference {
                            target_path: SourceSlice::new(off, off + path.len()),
                            alias: SourceSlice::new(alias_off, alias_off + coord.len()),
                            kind: ProjectRefKind::ProjectRef,
                        },
                    ));
                } else if !is_local
                    && let Some(mv_pos) = map_body.find(":mvn/version")
                    && let Some(ver) =
                        extract_first_quoted(&map_body[mv_pos + ":mvn/version".len()..])
                {
                    let off = subslice_offset(source, coord);
                    let v_off = subslice_offset(source, ver);
                    deps.push(arena.alloc(
                        line_span(off, off + coord.len(), line_0),
                        NodePayload::PackageDependency {
                            name: SourceSlice::new(off, off + coord.len()),
                            version: SourceSlice::new(v_off, v_off + ver.len()),
                            scope: DependencyScope::Runtime,
                            is_workspace_inherited: false,
                        },
                    ));
                }
            }
        }
    }
}

fn extract_first_quoted(s: &str) -> Option<&str> {
    let start = s.find('"')?;
    let rest = &s[start + 1..];
    let end = rest.find('"')?;
    let inner = rest[..end].trim();
    (!inner.is_empty()).then_some(inner)
}

fn parent_dir_name(file_path: &str) -> &str {
    let trimmed = file_path.trim_matches(['/', '\\']);
    let mut parts = trimmed.rsplit(['/', '\\']);
    let _fname = parts.next();
    parts.next().filter(|s| !s.is_empty()).unwrap_or("clojure-project")
}
