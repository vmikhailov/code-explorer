//! Pure UAST SBT project manifest parser (`*.sbt`: `build.sbt`, `project/plugins.sbt`,
//! `version.sbt`, etc.).
//!
//! Zero `std::fs`: parses `name := "..."`, `organization := "..."`, `scalaVersion := "..."`,
//! `libraryDependencies` / `addSbtPlugin` (`"org" %% "artifact" % "ver"`), and `file("...")`
//! subproject refs into `ProjectDeclaration` (for `build.sbt`) or `PropertySheetDeclaration`
//! (for auxiliary `*.sbt` files) + `PackageDependency` + `ProjectReference` + `BuildProperty`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser, line_span, subslice_offset};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRefKind, ProjectRoleHint,
    PropertySheetKind, SourceSlice, TextSpan, UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("jvm.sbt");

pub const SBT_PREFERRED_PARSERS: &[ParserId] = &[
    files::scala::ID,
    files::java::ID,
    ce_parser_common::json::ID,
    ce_parser_common::yaml::ID,
    ce_parser_common::sql::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct SbtProjectParser;

impl ProjectParser for SbtProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "jvm"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["*.sbt"]
    }

    fn is_aggregator_manifest(&self, file_name: &str) -> bool {
        !file_name.eq_ignore_ascii_case("build.sbt")
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        low == "application.conf" || low == "reference.conf" || low == "logback.xml"
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["target", "project/target", ".bsp"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        SBT_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
        let mut deps = Vec::new();
        let mut proj_refs = Vec::new();
        let mut props = Vec::new();

        let mut name_val: Option<&str> = None;
        let mut org_val: Option<&str> = None;

        for (idx, raw_line) in source.lines().enumerate() {
            let line_0 = idx as u32;
            let trimmed = raw_line.trim();
            if trimmed.is_empty() || trimmed.starts_with("//") {
                continue;
            }

            if trimmed.starts_with("name")
                && let Some((_, rhs)) = trimmed.split_once(":=")
                && let Some(val) = extract_first_quoted(rhs)
            {
                name_val = Some(val);
            } else if trimmed.starts_with("organization")
                && let Some((_, rhs)) = trimmed.split_once(":=")
                && let Some(val) = extract_first_quoted(rhs)
            {
                org_val = Some(val);
                let k = arena.intern_str("organization");
                let off = subslice_offset(source, val);
                props.push(arena.alloc(
                    line_span(off, off + val.len(), line_0),
                    NodePayload::BuildProperty {
                        key: k,
                        value: SourceSlice::new(off, off + val.len()),
                    },
                ));
            } else if trimmed.starts_with("scalaVersion")
                && let Some((_, rhs)) = trimmed.split_once(":=")
                && let Some(val) = extract_first_quoted(rhs)
            {
                let k = arena.intern_str("scalaVersion");
                let off = subslice_offset(source, val);
                props.push(arena.alloc(
                    line_span(off, off + val.len(), line_0),
                    NodePayload::BuildProperty {
                        key: k,
                        value: SourceSlice::new(off, off + val.len()),
                    },
                ));
            }

            if let Some(in_pos) = trimmed.find("file(")
                && let Some(sub_dir) = extract_first_quoted(&trimmed[in_pos + 5..])
                && sub_dir != "."
            {
                let off = subslice_offset(source, sub_dir);
                proj_refs.push(arena.alloc(
                    line_span(off, off + sub_dir.len(), line_0),
                    NodePayload::ProjectReference {
                        target_path: SourceSlice::new(off, off + sub_dir.len()),
                        alias: SourceSlice::EMPTY,
                        kind: ProjectRefKind::ProjectRef,
                    },
                ));
            }

            if trimmed.contains("%%") || trimmed.contains(" % ") {
                let parts: Vec<&str> = trimmed.split('"').collect();
                if parts.len() >= 5 {
                    let org = parts[1].trim();
                    let art = parts[3].trim();
                    if !org.is_empty() && !art.is_empty() && org.contains('.') {
                        let ver = parts.get(5).map(|v| v.trim()).filter(|v| !v.is_empty());
                        let scope = if trimmed.contains("% Test") || trimmed.contains("% \"test\"") {
                            DependencyScope::Test
                        } else {
                            DependencyScope::Runtime
                        };
                        let full = format!("{org}:{art}");
                        let name_slice = arena.intern_str(&full);
                        let ver_slice = match ver {
                            Some(v) => arena.intern_str(v),
                            None => SourceSlice::EMPTY,
                        };
                        let off = subslice_offset(source, org);
                        deps.push(arena.alloc(
                            line_span(off, off + org.len(), line_0),
                            NodePayload::PackageDependency {
                                name: name_slice,
                                version: ver_slice,
                                scope,
                                is_workspace_inherited: false,
                            },
                        ));
                    }
                }
            }
        }

        let proj_name = name_val.unwrap_or_else(|| parent_dir_name(ctx.file_path));
        let pkg_name = match org_val {
            Some(o) => format!("{o}:{proj_name}"),
            None => proj_name.to_owned(),
        };

        let lower = source.to_ascii_lowercase();
        let is_service = lower.contains("akka-http")
            || lower.contains("pekko-http")
            || lower.contains("play-server")
            || lower.contains("http4s")
            || lower.contains("tapir");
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
        let dep_range = arena.push_children(&deps);
        let prop_range = arena.push_children(&props);
        let is_aux_sbt = !ctx.file_name().eq_ignore_ascii_case("build.sbt");
        let root_child = if is_aux_sbt {
            arena.alloc(
                doc_span,
                NodePayload::PropertySheetDeclaration {
                    ecosystem: eco,
                    kind: PropertySheetKind::BuildProps,
                    extends: SourceSlice::EMPTY,
                    dependencies: dep_range,
                    properties: prop_range,
                },
            )
        } else {
            let name_slice = arena.intern_str(proj_name);
            let pkg_slice = arena.intern_str(&pkg_name);
            let ptype = arena.intern_str("sbt");
            let ref_range = arena.push_children(&proj_refs);
            arena.alloc(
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
            )
        };
        let children = arena.push_children(&[root_child]);
        let doc = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, doc);
        arena.root = Some(doc);
        Ok((arena, doc))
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
    parts.next().filter(|s| !s.is_empty()).unwrap_or("scala-project")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auxiliary_sbt_files_emit_property_sheet_with_plugin_deps() {
        assert!(!SbtProjectParser.is_aggregator_manifest("build.sbt"));
        assert!(SbtProjectParser.is_aggregator_manifest("plugins.sbt"));
        assert!(SbtProjectParser.is_aggregator_manifest("version.sbt"));

        let src = r#"
addSbtPlugin("org.typelevel" % "sbt-typelevel" % "0.7.4")
addSbtPlugin("org.scalameta" % "sbt-scalafmt" % "2.5.2")
"#;
        let ctx = ParseContext::new("project/plugins.sbt", src);
        let (arena, doc) = SbtProjectParser.parse_manifest_to_uast(&ctx).expect("parses");
        let NodePayload::Document { children } = arena.get(doc).expect("doc").payload else {
            panic!("expected Document");
        };
        let child = arena.children_of(children)[0];
        let NodePayload::PropertySheetDeclaration { dependencies, .. } =
            arena.get(child).expect("sheet").payload
        else {
            panic!("expected PropertySheetDeclaration");
        };
        assert_eq!(arena.children_of(dependencies).len(), 2);
    }
}
