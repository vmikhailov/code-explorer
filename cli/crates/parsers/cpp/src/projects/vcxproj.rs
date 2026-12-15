//! Pure UAST MSBuild C++ project manifest parser (`*.vcxproj`) — zero `std::fs`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser, line_span};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRefKind, ProjectRoleHint, SourceSlice,
    TextSpan, UastArena,
};

use super::cmake::CPP_PREFERRED_PARSERS;

pub const ID: ParserId = ParserId("cpp.vcxproj");

#[derive(Debug, Default, Clone, Copy)]
pub struct VcxprojProjectParser;

impl ProjectParser for VcxprojProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "cpp"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["*.vcxproj"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        low.ends_with(".vcxproj.filters") || low.ends_with(".props") || low.ends_with(".targets")
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["Debug", "Release", "x64", "x86", "ARM64", ".vs", "out", "build"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        CPP_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity((source.len() / 64).max(32));
        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: source.lines().count().saturating_sub(1) as u32,
            end_col: 0,
        };

        let mut proj_name: Option<String> = None;
        let mut config_type: Option<String> = None;
        let mut explicit_is_test = false;
        let mut proj_refs = Vec::new();
        let mut deps = Vec::new();
        let mut seen_refs = Vec::new();
        let mut seen_deps = Vec::new();

        for (idx, raw) in source.lines().enumerate() {
            let line = raw.trim();
            let line_0 = idx as u32;
            let span = line_span(0, 0, line_0);

            if proj_name.is_none()
                && let Some(val) =
                    extract_xml_tag_text(line, "ProjectName").or_else(|| extract_xml_tag_text(line, "RootNamespace"))
            {
                proj_name = Some(val.to_owned());
            }
            if config_type.is_none()
                && let Some(val) = extract_xml_tag_text(line, "ConfigurationType")
            {
                config_type = Some(val.to_owned());
            }
            if !explicit_is_test
                && let Some(val) = extract_xml_tag_text(line, "IsTestProject")
                && val.eq_ignore_ascii_case("true")
            {
                explicit_is_test = true;
            }
            if line.contains("<ProjectReference")
                && let Some(inc) = extract_xml_attr(line, "Include")
                && !seen_refs.iter().any(|r| r == inc)
            {
                seen_refs.push(inc.to_owned());
                let norm = inc.replace('\\', "/");
                let ps = arena.intern_str(&norm);
                proj_refs.push(arena.alloc(
                    span,
                    NodePayload::ProjectReference {
                        target_path: ps,
                        alias: SourceSlice::EMPTY,
                        kind: ProjectRefKind::ProjectRef,
                    },
                ));
            }
            if line.contains("<PackageReference")
                && let Some(inc) = extract_xml_attr(line, "Include")
                && !seen_deps.iter().any(|d| d == inc)
            {
                seen_deps.push(inc.to_owned());
                let ns = arena.intern_str(inc);
                let vs = extract_xml_attr(line, "Version")
                    .map(|v| arena.intern_str(v))
                    .unwrap_or(SourceSlice::EMPTY);
                deps.push(arena.alloc(
                    span,
                    NodePayload::PackageDependency {
                        name: ns,
                        version: vs,
                        scope: DependencyScope::Runtime,
                        is_workspace_inherited: false,
                    },
                ));
            }
            if let Some(libs) = extract_xml_tag_text(line, "AdditionalDependencies") {
                for raw_lib in libs.split(';') {
                    let lib = raw_lib.trim();
                    if lib.is_empty() || lib.starts_with('%') || lib.starts_with('$') {
                        continue;
                    }
                    let clean = lib.strip_suffix(".lib").unwrap_or(lib);
                    if !clean.is_empty() && !seen_deps.iter().any(|d| d.eq_ignore_ascii_case(clean))
                    {
                        seen_deps.push(clean.to_owned());
                        let ns = arena.intern_str(clean);
                        deps.push(arena.alloc(
                            span,
                            NodePayload::PackageDependency {
                                name: ns,
                                version: SourceSlice::EMPTY,
                                scope: DependencyScope::Runtime,
                                is_workspace_inherited: false,
                            },
                        ));
                    }
                }
            }
        }

        let name = proj_name.unwrap_or_else(|| ctx.file_stem().to_owned());
        let has_test_framework = seen_deps.iter().any(|d| {
            matches!(
                d.to_ascii_lowercase().as_str(),
                "gtest"
                    | "gtest_main"
                    | "gmock"
                    | "gmock_main"
                    | "catch2"
                    | "doctest"
                    | "cppunit"
                    | "boost_unit_test_framework"
            )
        });
        let is_test = explicit_is_test || has_test_framework;
        let role_hint = if is_test {
            ProjectRoleHint::TestSuite
        } else if config_type
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case("Application"))
        {
            ProjectRoleHint::Application
        } else {
            ProjectRoleHint::Library
        };

        let name_s = arena.intern_str(&name);
        let eco_s = arena.intern_str("cpp");
        let ptype_s = arena.intern_str("vcxproj");
        let dep_range = arena.push_children(&deps);
        let ref_range = arena.push_children(&proj_refs);

        let proj = arena.alloc(
            doc_span,
            NodePayload::ProjectDeclaration {
                name: name_s,
                package_name: name_s,
                ecosystem: eco_s,
                project_type: ptype_s,
                role_hint,
                is_test,
                dependencies: dep_range,
                project_refs: ref_range,
                properties: NodeRange::EMPTY,
                entries: NodeRange::EMPTY,
            },
        );
        arena.set_parents(dep_range, proj);
        arena.set_parents(ref_range, proj);

        let children = arena.push_children(&[proj]);
        let root = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
}

fn extract_xml_tag_text<'a>(line: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let start_pos = line.find(&open)?;
    let after_open = &line[start_pos + open.len()..];
    let gt = after_open.find('>')?;
    let body = &after_open[gt + 1..];
    let end = body.find(&close)?;
    let val = body[..end].trim();
    (!val.is_empty()).then_some(val)
}

fn extract_xml_attr<'a>(line: &'a str, attr: &str) -> Option<&'a str> {
    for quote in ['"', '\''] {
        let needle = format!("{attr}={quote}");
        if let Some(pos) = line.find(&needle) {
            let rest = &line[pos + needle.len()..];
            if let Some(end) = rest.find(quote) {
                let val = rest[..end].trim();
                if !val.is_empty() {
                    return Some(val);
                }
            }
        }
    }
    None
}
