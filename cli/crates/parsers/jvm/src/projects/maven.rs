//! Pure UAST Maven project & multi-module workspace manifest parser (`pom.xml`).
//!
//! Zero `std::fs`: parses only `ctx.source` into `ProjectDeclaration` (or `WorkspaceDeclaration`
//! when `<packaging>pom</packaging>` declares `<modules>`) + `PackageDependency` +
//! `ProjectReference` + `BuildProperty`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser, line_span, subslice_offset};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRefKind, ProjectRoleHint, SourceSlice,
    TextSpan, UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("jvm.maven");

pub const MAVEN_PREFERRED_PARSERS: &[ParserId] = &[
    files::java::ID,
    files::kotlin::ID,
    files::groovy::ID,
    files::scala::ID,
    files::jvm_views::ID,
    files::android::ID,
    ce_parser_common::xml::ID,
    ce_parser_common::yaml::ID,
    ce_parser_common::json::ID,
    ce_parser_common::sql::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct MavenProjectParser;

impl ProjectParser for MavenProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "jvm"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["pom.xml"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        (low.starts_with("application")
            && (low.ends_with(".properties") || low.ends_with(".yml") || low.ends_with(".yaml")))
            || (low.starts_with("bootstrap")
                && (low.ends_with(".properties")
                    || low.ends_with(".yml")
                    || low.ends_with(".yaml")))
            || low == "logback.xml"
            || low == "logback-spring.xml"
            || low == "log4j2.xml"
            || low == "persistence.xml"
            || low == "web.xml"
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["target", ".mvn"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        MAVEN_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
        let mut deps = Vec::new();
        let mut proj_refs = Vec::new();
        let mut props = Vec::new();

        let parent_blk = find_xml_block(source, "parent");
        let parent_group = parent_blk.and_then(|blk| extract_first_xml_tag(blk, "groupId"));
        let parent_version = parent_blk.and_then(|blk| extract_first_xml_tag(blk, "version"));

        let header_xml = strip_xml_blocks(
            &strip_xml_blocks(
                &strip_xml_blocks(
                    &strip_xml_blocks(&strip_xml_blocks(source, "parent"), "dependencies"),
                    "dependencyManagement",
                ),
                "build",
            ),
            "profiles",
        );

        let artifact = extract_first_xml_tag(&header_xml, "artifactId");
        let group = extract_first_xml_tag(&header_xml, "groupId").or(parent_group);
        let version = extract_first_xml_tag(&header_xml, "version").or(parent_version);
        let packaging = extract_first_xml_tag(&header_xml, "packaging").unwrap_or("jar");

        let doc_span = full_doc_span(source);

        if let Some(v) = version {
            let k = arena.intern_str("version");
            let val = arena.intern_str(v);
            props.push(arena.alloc(doc_span, NodePayload::BuildProperty { key: k, value: val }));
        }
        {
            let k = arena.intern_str("packaging");
            let val = arena.intern_str(packaging);
            props.push(arena.alloc(doc_span, NodePayload::BuildProperty { key: k, value: val }));
        }

        let mut prop_map: Vec<(&str, &str)> = Vec::new();
        if let Some(g) = group {
            prop_map.push(("project.groupId", g));
        }
        if let Some(a) = artifact {
            prop_map.push(("project.artifactId", a));
        }
        if let Some(v) = version {
            prop_map.push(("project.version", v));
        }
        if let Some(pg) = parent_group {
            prop_map.push(("project.parent.groupId", pg));
            prop_map.push(("parent.groupId", pg));
        }
        if let Some(pv) = parent_version {
            prop_map.push(("project.parent.version", pv));
            prop_map.push(("parent.version", pv));
        }

        // Extract `<properties>` entries
        if let Some(props_blk) = find_xml_block(source, "properties") {
            for (line_idx, line) in props_blk.lines().enumerate() {
                if let Some((tag, val)) = extract_simple_xml_tag(line.trim()) {
                    prop_map.push((tag, val));
                    let k = arena.intern_str(tag);
                    let v = arena.intern_str(val);
                    props.push(arena.alloc(
                        line_span(0, 0, line_idx as u32),
                        NodePayload::BuildProperty { key: k, value: v },
                    ));
                }
            }
        }

        // Extract `<modules><module>...</module></modules>`
        if let Some(mods_blk) = find_xml_block(source, "modules") {
            let mut rest = mods_blk;
            while let Some(s) = rest.find("<module>") {
                let after = &rest[s + 8..];
                let Some(e) = after.find("</module>") else {
                    break;
                };
                let module_dir = after[..e].trim();
                if !module_dir.is_empty() {
                    let off = subslice_offset(source, module_dir);
                    let line_0 = byte_to_line_0based(source, off);
                    proj_refs.push(arena.alloc(
                        line_span(off, off + module_dir.len(), line_0),
                        NodePayload::ProjectReference {
                            target_path: SourceSlice::new(off, off + module_dir.len()),
                            alias: SourceSlice::EMPTY,
                            kind: ProjectRefKind::SolutionMember,
                        },
                    ));
                }
                rest = &after[e + 9..];
            }
        }

        // Extract `<dependency>` blocks outside `<dependencyManagement>` and `<build>`
        let deps_xml = strip_xml_blocks(&strip_xml_blocks(source, "dependencyManagement"), "build");
        let mut rest = deps_xml.as_str();
        while let Some(start) = rest.find("<dependency>") {
            rest = &rest[start + 12..];
            let Some(end) = rest.find("</dependency>") else {
                break;
            };
            let blk = &rest[..end];
            rest = &rest[end + 13..];

            let g_raw = extract_first_xml_tag(blk, "groupId").unwrap_or("");
            let a_raw = extract_first_xml_tag(blk, "artifactId").unwrap_or("");
            let g = resolve_maven_placeholders(g_raw, &prop_map);
            let a = resolve_maven_placeholders(a_raw, &prop_map);
            if a.is_empty() {
                continue;
            }
            let ver = extract_first_xml_tag(blk, "version")
                .map(|v| resolve_maven_placeholders(v, &prop_map));
            let scope_raw = extract_first_xml_tag(blk, "scope").unwrap_or("compile");
            let scope = match scope_raw.to_ascii_lowercase().as_str() {
                "test" => DependencyScope::Test,
                "provided" => DependencyScope::Build,
                "optional" => DependencyScope::Optional,
                _ => DependencyScope::Runtime,
            };
            let full = if g.is_empty() {
                a.clone()
            } else {
                format!("{g}:{a}")
            };
            let name_slice = arena.intern_str(&full);
            let ver_slice = match ver.as_deref() {
                Some(v) => arena.intern_str(v),
                None => SourceSlice::EMPTY,
            };
            deps.push(arena.alloc(
                doc_span,
                NodePayload::PackageDependency {
                    name: name_slice,
                    version: ver_slice,
                    scope,
                    is_workspace_inherited: ver.is_none(),
                },
            ));
        }

        let proj_name = artifact
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| parent_dir_name(ctx.file_path));
        let full_pkg = match (group, artifact) {
            (Some(g), Some(a)) if !g.is_empty() && !a.is_empty() => format!("{g}:{a}"),
            _ => proj_name.to_owned(),
        };

        let eco = arena.intern_str("jvm");
        let name_slice = arena.intern_str(proj_name);
        let dep_range = arena.push_children(&deps);
        let ref_range = arena.push_children(&proj_refs);
        let prop_range = arena.push_children(&props);

        let root_child = if packaging.eq_ignore_ascii_case("pom") && !proj_refs.is_empty() {
            arena.alloc(
                doc_span,
                NodePayload::WorkspaceDeclaration {
                    name: name_slice,
                    ecosystem: eco,
                    members: ref_range,
                    dependencies: dep_range,
                    properties: prop_range,
                },
            )
        } else {
            let pkg_slice = arena.intern_str(&full_pkg);
            let ptype = arena.intern_str("maven");
            let is_web = !packaging.eq_ignore_ascii_case("pom")
                && (source.contains("spring-boot-starter-web")
                    || source.contains("spring-boot-starter-webflux")
                    || source.contains("spring-cloud-starter-gateway")
                    || source.contains("spring-cloud-config-server")
                    || source.contains("spring-cloud-starter-netflix-eureka-server")
                    || source.contains("spring-boot-admin-starter-server")
                    || source.contains("quarkus-resteasy")
                    || source.contains("quarkus-rest")
                    || source.contains("micronaut-http-server"));
            let is_test = packaging.eq_ignore_ascii_case("test-jar");
            let role_hint = if is_test {
                ProjectRoleHint::TestSuite
            } else if is_web || packaging.eq_ignore_ascii_case("war") {
                ProjectRoleHint::Service
            } else {
                ProjectRoleHint::Library
            };
            arena.alloc(
                doc_span,
                NodePayload::ProjectDeclaration {
                    name: name_slice,
                    package_name: pkg_slice,
                    ecosystem: eco,
                    project_type: ptype,
                    role_hint,
                    is_test,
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

fn find_xml_block<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)?;
    let after = &xml[start + open.len()..];
    let end = after.find(&close)?;
    Some(&after[..end])
}

fn strip_xml_blocks(xml: &str, tag: &str) -> String {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(s) = rest.find(&open) {
        out.push_str(&rest[..s]);
        let after = &rest[s..];
        if let Some(e) = after.find(&close) {
            rest = &after[e + close.len()..];
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn extract_first_xml_tag<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)?;
    let after = &xml[start + open.len()..];
    let end = after.find(&close)?;
    let val = after[..end].trim();
    (!val.is_empty()).then_some(val)
}

fn extract_simple_xml_tag(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix('<')?;
    if rest.starts_with('/') || rest.starts_with('!') || rest.starts_with('?') {
        return None;
    }
    let gt = rest.find('>')?;
    let tag = rest[..gt].trim();
    if tag.is_empty()
        || !tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_')
    {
        return None;
    }
    let body = &rest[gt + 1..];
    let close = format!("</{tag}>");
    let end = body.find(&close)?;
    let val = body[..end].trim();
    if val.is_empty() || val.contains('<') {
        return None;
    }
    Some((tag, val))
}

fn parent_dir_name(file_path: &str) -> &str {
    let trimmed = file_path.trim_matches(['/', '\\']);
    let mut parts = trimmed.rsplit(['/', '\\']);
    let _fname = parts.next();
    parts.next().filter(|s| !s.is_empty()).unwrap_or("maven-project")
}

fn full_doc_span(source: &str) -> TextSpan {
    TextSpan {
        start_byte: 0,
        end_byte: source.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: source.lines().count().saturating_sub(1) as u32,
        end_col: 0,
    }
}

fn byte_to_line_0based(src: &str, offset: usize) -> u32 {
    src.as_bytes()[..offset.min(src.len())]
        .iter()
        .filter(|&&b| b == b'\n')
        .count() as u32
}

fn resolve_maven_placeholders(input: &str, props: &[(&str, &str)]) -> String {
    const MAX_PASSES: usize = 8;
    const MAX_EXPANDED_LEN: usize = 4096;

    if !input.contains("${") {
        return input.to_owned();
    }
    let mut out = input.to_owned();
    for _ in 0..MAX_PASSES {
        if !out.contains("${") || out.len() > MAX_EXPANDED_LEN {
            break;
        }
        let mut changed = false;
        for (k, v) in props {
            let needle = format!("${{{k}}}");
            if out.contains(&needle) {
                let next = out.replace(&needle, v);
                if next.len() <= MAX_EXPANDED_LEN && next != out {
                    out = next;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn maven_role(src: &str) -> (ProjectRoleHint, bool) {
        let (arena, _) = MavenProjectParser
            .parse_manifest_to_uast(&ParseContext::new("svc/pom.xml", src))
            .expect("maven manifest");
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
    fn maven_is_test_uses_packaging_not_artifact_suffix() {
        assert_eq!(
            maven_role("<project><artifactId>billing-tests</artifactId><packaging>jar</packaging></project>"),
            (ProjectRoleHint::Library, false)
        );
        assert_eq!(
            maven_role("<project><artifactId>billing-suite</artifactId><packaging>test-jar</packaging></project>"),
            (ProjectRoleHint::TestSuite, true)
        );
    }
}
