//! Pure UAST Dart / Flutter `pubspec.yaml` project manifest parser.
//!
//! Zero `std::fs`: parses only `ctx.source` into `ProjectDeclaration` + `PackageDependency`
//! + `ProjectReference` + `BuildProperty`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser, line_span, subslice_offset};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRefKind, ProjectRoleHint, SourceSlice,
    TextSpan, UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("dart.pubspec");

pub const DART_PREFERRED_PARSERS: &[ParserId] = &[
    files::dart::ID,
    ce_parser_common::yaml::ID,
    ce_parser_common::json::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct PubspecParser;

impl ProjectParser for PubspecParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "pub"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["pubspec.yaml"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        low == "pubspec.lock" || low == "analysis_options.yaml" || low == "build.yaml"
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &[".dart_tool", "build", ".pub-cache", ".flutter-plugins"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        DART_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
        let mut deps = Vec::new();
        let mut proj_refs = Vec::new();
        let mut props = Vec::new();

        let mut pkg_name: Option<&str> = None;
        let mut section: Option<PubSection> = None;
        let mut is_flutter = false;
        let mut is_server = false;
        let mut is_publish_none = false;
        let mut has_runtime_test_dep = false;

        let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
        let mut line_idx = 0u32;
        for raw_line in body.split_inclusive('\n') {
            parse_pubspec_line(
                source,
                raw_line,
                line_start,
                line_idx,
                &mut arena,
                &mut deps,
                &mut proj_refs,
                &mut props,
                &mut pkg_name,
                &mut section,
                &mut is_flutter,
                &mut is_server,
                &mut is_publish_none,
                &mut has_runtime_test_dep,
            );
            line_start += raw_line.len();
            line_idx += 1;
        }
        if line_start < source.len() {
            parse_pubspec_line(
                source,
                &source[line_start..],
                line_start,
                line_idx,
                &mut arena,
                &mut deps,
                &mut proj_refs,
                &mut props,
                &mut pkg_name,
                &mut section,
                &mut is_flutter,
                &mut is_server,
                &mut is_publish_none,
                &mut has_runtime_test_dep,
            );
        }

        let fallback = parent_dir_basename(ctx.file_path).unwrap_or("dart-app");
        let name = pkg_name.unwrap_or(fallback);
        let is_test = is_publish_none && has_runtime_test_dep && !is_server;
        let role_hint = if is_test {
            ProjectRoleHint::TestSuite
        } else if is_flutter {
            ProjectRoleHint::Application
        } else if is_server {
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
        let eco = arena.intern_str("pub");
        let ptype = arena.intern_str(if is_flutter { "flutter" } else { "pub" });
        let name_slice = arena.intern_str(name);
        let dep_range = arena.push_children(&deps);
        let ref_range = arena.push_children(&proj_refs);
        let prop_range = arena.push_children(&props);

        let proj = arena.alloc(
            doc_span,
            NodePayload::ProjectDeclaration {
                name: name_slice,
                package_name: name_slice,
                ecosystem: eco,
                project_type: ptype,
                role_hint,
                is_test,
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

#[derive(Clone, Copy)]
enum PubSection {
    Deps(DependencyScope),
    Environment,
}

#[allow(clippy::too_many_arguments)]
fn parse_pubspec_line<'a>(
    source: &'a str,
    raw_line: &'a str,
    line_start: usize,
    line_0based: u32,
    arena: &mut UastArena,
    deps: &mut Vec<NodeId>,
    proj_refs: &mut Vec<NodeId>,
    props: &mut Vec<NodeId>,
    pkg_name: &mut Option<&'a str>,
    section: &mut Option<PubSection>,
    is_flutter: &mut bool,
    is_server: &mut bool,
    is_publish_none: &mut bool,
    has_runtime_test_dep: &mut bool,
) {
    let trimmed = raw_line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return;
    }
    let indent = raw_line.len() - raw_line.trim_start().len();
    let abs_start = line_start + indent;
    let sp = line_span(abs_start, abs_start + trimmed.len(), line_0based);

    if indent == 0 {
        if let Some(val) = trimmed.strip_prefix("name:") {
            let n = val.trim().trim_matches(|c| c == '"' || c == '\'');
            if !n.is_empty() {
                *pkg_name = Some(n);
            }
            *section = None;
        } else if let Some(val) = trimmed.strip_prefix("version:") {
            let v = val.trim().trim_matches(|c| c == '"' || c == '\'');
            if !v.is_empty() {
                let k = arena.intern_str("version");
                let off = subslice_offset(source, v);
                props.push(arena.alloc(
                    sp,
                    NodePayload::BuildProperty {
                        key: k,
                        value: SourceSlice::new(off, off + v.len()),
                    },
                ));
            }
            *section = None;
        } else if trimmed == "dependencies:" {
            *section = Some(PubSection::Deps(DependencyScope::Runtime));
        } else if trimmed == "dev_dependencies:" {
            *section = Some(PubSection::Deps(DependencyScope::Dev));
        } else if trimmed == "environment:" {
            *section = Some(PubSection::Environment);
        } else if let Some(val) = trimmed.strip_prefix("publish_to:") {
            let v = val.trim().trim_matches(|c| c == '"' || c == '\'');
            if v.eq_ignore_ascii_case("none") {
                *is_publish_none = true;
            }
            *section = None;
        } else if trimmed == "flutter:" {
            *is_flutter = true;
            *section = None;
        } else {
            *section = None;
        }
        return;
    }

    match *section {
        Some(PubSection::Environment) if indent == 2 => {
            if let Some((k_raw, v_raw)) = trimmed.split_once(':') {
                let k_str = k_raw.trim();
                let v_str = v_raw.trim().trim_matches(|c| c == '"' || c == '\'');
                if !k_str.is_empty() && !v_str.is_empty() {
                    let k = arena.intern_str(k_str);
                    let off = subslice_offset(source, v_str);
                    props.push(arena.alloc(
                        sp,
                        NodePayload::BuildProperty {
                            key: k,
                            value: SourceSlice::new(off, off + v_str.len()),
                        },
                    ));
                }
            }
        }
        Some(PubSection::Deps(scope)) if indent == 2 => {
            if let Some((pkg_raw, ver_raw)) = trimmed.split_once(':') {
                let pkg = pkg_raw.trim();
                if !pkg.is_empty() && !pkg.starts_with('#') && pkg != "sdk" {
                    if pkg == "flutter" {
                        *is_flutter = true;
                    } else if scope == DependencyScope::Runtime
                        && matches!(pkg, "test" | "flutter_test" | "integration_test")
                    {
                        *has_runtime_test_dep = true;
                    } else if matches!(
                        pkg,
                        "shelf" | "shelf_router" | "dart_frog" | "serverpod" | "conduit"
                    ) {
                        *is_server = true;
                    }
                    let ver = ver_raw.trim().trim_matches(|c| c == '"' || c == '\'');
                    let ver_slice = if !ver.is_empty() && !ver.starts_with('{') {
                        let off = subslice_offset(source, ver);
                        SourceSlice::new(off, off + ver.len())
                    } else {
                        SourceSlice::EMPTY
                    };
                    let p_off = subslice_offset(source, pkg);
                    deps.push(arena.alloc(
                        sp,
                        NodePayload::PackageDependency {
                            name: SourceSlice::new(p_off, p_off + pkg.len()),
                            version: ver_slice,
                            scope,
                            is_workspace_inherited: false,
                        },
                    ));
                }
            }
        }
        Some(PubSection::Deps(_)) if indent >= 4 => {
            if let Some(rest) = trimmed.strip_prefix("path:") {
                let path_val = rest.trim().trim_matches(|c| c == '"' || c == '\'');
                if !path_val.is_empty() {
                    let off = subslice_offset(source, path_val);
                    proj_refs.push(arena.alloc(
                        sp,
                        NodePayload::ProjectReference {
                            target_path: SourceSlice::new(off, off + path_val.len()),
                            alias: SourceSlice::EMPTY,
                            kind: ProjectRefKind::ProjectRef,
                        },
                    ));
                }
            }
        }
        _ => {}
    }
}

fn parent_dir_basename(rel_path: &str) -> Option<&str> {
    let norm = rel_path.trim_end_matches(['/', '\\']);
    let (dir, _) = norm.rsplit_once(['/', '\\'])?;
    let base = dir.rsplit(['/', '\\']).next().unwrap_or(dir);
    (!base.is_empty()).then_some(base)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pub_role(src: &str) -> (ProjectRoleHint, bool) {
        let (arena, _) = PubspecParser
            .parse_manifest_to_uast(&ParseContext::new("pkg/pubspec.yaml", src))
            .expect("pubspec manifest");
        arena
            .nodes
            .iter()
            .find_map(|n| match &n.payload {
                NodePayload::ProjectDeclaration {
                    role_hint, is_test, ..
                } => Some((*role_hint, *is_test)),
                _ => None,
            })
            .expect("ProjectDeclaration")
    }

    #[test]
    fn pubspec_is_test_uses_publish_none_and_runtime_test_dep() {
        assert_eq!(
            pub_role("name: core_tests\ndev_dependencies:\n  test: ^1.25.0\n"),
            (ProjectRoleHint::Library, false)
        );
        assert_eq!(
            pub_role("name: harness\npublish_to: none\ndependencies:\n  flutter_test:\n    sdk: flutter\n"),
            (ProjectRoleHint::TestSuite, true)
        );
    }
}
