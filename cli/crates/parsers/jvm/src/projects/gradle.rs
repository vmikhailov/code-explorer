//! Pure UAST Gradle project & settings manifest parser (`build.gradle`, `build.gradle.kts`,
//! `settings.gradle`, `settings.gradle.kts`).
//!
//! Zero `std::fs`: parses only `ctx.source` into `WorkspaceDeclaration` (for `settings.gradle*`)
//! or `ProjectDeclaration` (for `build.gradle*`) + `PackageDependency` + `ProjectReference` +
//! `BuildProperty`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser, line_span, subslice_offset};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRefKind, ProjectRoleHint, SourceSlice,
    TextSpan, UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("jvm.gradle");

pub const GRADLE_PREFERRED_PARSERS: &[ParserId] = &[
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
pub struct GradleProjectParser;

impl ProjectParser for GradleProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "jvm"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &[
            "build.gradle",
            "build.gradle.kts",
            "settings.gradle",
            "settings.gradle.kts",
        ]
    }

    fn is_aggregator_manifest(&self, file_name: &str) -> bool {
        file_name.eq_ignore_ascii_case("settings.gradle")
            || file_name.eq_ignore_ascii_case("settings.gradle.kts")
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        low == "gradle.properties"
            || (low.starts_with("application")
                && (low.ends_with(".properties")
                    || low.ends_with(".yml")
                    || low.ends_with(".yaml")))
            || low == "logback.xml"
            || low == "logback-spring.xml"
            || low == "androidmanifest.xml"
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["build", ".gradle", "out"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        GRADLE_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let fname = ctx.file_name();
        let is_settings = self.is_aggregator_manifest(fname);
        let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: source.lines().count().saturating_sub(1) as u32,
            end_col: 0,
        };
        let eco = arena.intern_str("jvm");

        let root_child = if is_settings {
            parse_settings_gradle(source, ctx.file_path, doc_span, eco, &mut arena)
        } else {
            parse_build_gradle(source, ctx.file_path, doc_span, eco, &mut arena)
        };

        let children = arena.push_children(&[root_child]);
        let doc = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, doc);
        arena.root = Some(doc);
        Ok((arena, doc))
    }
}

fn parse_settings_gradle(
    source: &str,
    file_path: &str,
    doc_span: TextSpan,
    eco: SourceSlice,
    arena: &mut UastArena,
) -> NodeId {
    let mut root_name: Option<&str> = None;
    let mut members = Vec::new();

    for (idx, raw_line) in source.lines().enumerate() {
        let line_0 = idx as u32;
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        if trimmed.contains("rootProject.name")
            && let Some(q) = extract_first_quoted(trimmed)
        {
            root_name = Some(q);
        }
        if trimmed.starts_with("include(") || trimmed.starts_with("include ") {
            for mod_ref in extract_all_quoted(trimmed) {
                let norm = mod_ref.trim_start_matches(':').replace(':', "/");
                if !norm.is_empty() {
                    let target = arena.intern_str(&norm);
                    let off = subslice_offset(source, mod_ref);
                    members.push(arena.alloc(
                        line_span(off, off + mod_ref.len(), line_0),
                        NodePayload::ProjectReference {
                            target_path: target,
                            alias: SourceSlice::EMPTY,
                            kind: ProjectRefKind::SolutionMember,
                        },
                    ));
                }
            }
        }
    }

    let ws_name = root_name.unwrap_or_else(|| parent_dir_name(file_path));
    let name_slice = arena.intern_str(ws_name);
    let member_range = arena.push_children(&members);

    arena.alloc(
        doc_span,
        NodePayload::WorkspaceDeclaration {
            name: name_slice,
            ecosystem: eco,
            members: member_range,
            dependencies: NodeRange::EMPTY,
            properties: NodeRange::EMPTY,
        },
    )
}

fn parse_build_gradle(
    source: &str,
    file_path: &str,
    doc_span: TextSpan,
    eco: SourceSlice,
    arena: &mut UastArena,
) -> NodeId {
    let mut deps = Vec::new();
    let mut proj_refs = Vec::new();
    let mut props = Vec::new();
    let mut group_val: Option<&str> = None;

    for (idx, raw_line) in source.lines().enumerate() {
        let line_0 = idx as u32;
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        if (trimmed.starts_with("group ") || trimmed.starts_with("group="))
            && let Some(g) = extract_first_quoted(trimmed)
        {
            group_val = Some(g);
            let k = arena.intern_str("group");
            let off = subslice_offset(source, g);
            props.push(arena.alloc(
                line_span(off, off + g.len(), line_0),
                NodePayload::BuildProperty {
                    key: k,
                    value: SourceSlice::new(off, off + g.len()),
                },
            ));
            continue;
        }
        if (trimmed.starts_with("version ") || trimmed.starts_with("version="))
            && let Some(v) = extract_first_quoted(trimmed)
        {
            let k = arena.intern_str("version");
            let off = subslice_offset(source, v);
            props.push(arena.alloc(
                line_span(off, off + v.len(), line_0),
                NodePayload::BuildProperty {
                    key: k,
                    value: SourceSlice::new(off, off + v.len()),
                },
            ));
            continue;
        }

        let scope = if trimmed.starts_with("testImplementation")
            || trimmed.starts_with("testRuntimeOnly")
            || trimmed.starts_with("testCompileOnly")
            || trimmed.starts_with("androidTestImplementation")
        {
            Some(DependencyScope::Test)
        } else if trimmed.starts_with("compileOnly")
            || trimmed.starts_with("annotationProcessor")
            || trimmed.starts_with("kapt")
            || trimmed.starts_with("ksp")
        {
            Some(DependencyScope::Build)
        } else if trimmed.starts_with("implementation")
            || trimmed.starts_with("api")
            || trimmed.starts_with("runtimeOnly")
        {
            Some(DependencyScope::Runtime)
        } else {
            None
        };

        let Some(sc) = scope else {
            continue;
        };

        if let Some(proj_pos) = trimmed.find("project(") {
            if let Some(target_raw) = extract_first_quoted(&trimmed[proj_pos + 8..]) {
                let norm = target_raw.trim_start_matches(':').replace(':', "/");
                if !norm.is_empty() {
                    let t_slice = arena.intern_str(&norm);
                    let off = subslice_offset(source, target_raw);
                    proj_refs.push(arena.alloc(
                        line_span(off, off + target_raw.len(), line_0),
                        NodePayload::ProjectReference {
                            target_path: t_slice,
                            alias: SourceSlice::EMPTY,
                            kind: ProjectRefKind::ProjectRef,
                        },
                    ));
                }
            }
            continue;
        }

        if let Some(quoted) = extract_first_quoted(trimmed) {
            let mut parts = quoted.splitn(3, ':');
            if let (Some(g), Some(a)) = (parts.next(), parts.next())
                && !g.is_empty()
                && !a.is_empty()
            {
                let ver = parts.next().filter(|v| !v.is_empty());
                let full = format!("{g}:{a}");
                let name_slice = arena.intern_str(&full);
                let ver_slice = match ver {
                    Some(v) => {
                        let off = subslice_offset(source, v);
                        SourceSlice::new(off, off + v.len())
                    }
                    None => SourceSlice::EMPTY,
                };
                let off = subslice_offset(source, quoted);
                deps.push(arena.alloc(
                    line_span(off, off + quoted.len(), line_0),
                    NodePayload::PackageDependency {
                        name: name_slice,
                        version: ver_slice,
                        scope: sc,
                        is_workspace_inherited: ver.is_none(),
                    },
                ));
            }
        }
    }

    let proj_name = parent_dir_name(file_path);
    let pkg_name = match group_val {
        Some(g) => format!("{g}:{proj_name}"),
        None => proj_name.to_owned(),
    };
    let name_slice = arena.intern_str(proj_name);
    let pkg_slice = arena.intern_str(&pkg_name);
    let ptype = arena.intern_str(if file_path.ends_with(".kts") {
        "gradle-kts"
    } else {
        "gradle"
    });

    let is_android_app = source.contains("com.android.application");
    let is_web = source.contains("spring-boot-starter-web")
        || source.contains("spring-boot-starter-webflux")
        || source.contains("org.springframework.boot")
        || source.contains("io.ktor.plugin")
        || source.contains("ktor-server")
        || source.contains("quarkus-resteasy")
        || source.contains("micronaut-http-server");
    let low = proj_name.to_ascii_lowercase();
    let is_test = low.ends_with("-test") || low.ends_with("-tests");
    let role_hint = if is_test {
        ProjectRoleHint::TestSuite
    } else if is_android_app {
        ProjectRoleHint::Application
    } else if is_web {
        ProjectRoleHint::Service
    } else {
        ProjectRoleHint::Library
    };

    let dep_range = arena.push_children(&deps);
    let ref_range = arena.push_children(&proj_refs);
    let prop_range = arena.push_children(&props);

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
}

fn extract_first_quoted(s: &str) -> Option<&str> {
    let mut best: Option<(usize, &str)> = None;
    for q in ['"', '\''] {
        if let Some(start) = s.find(q) {
            let rest = &s[start + 1..];
            if let Some(end) = rest.find(q) {
                let inner = rest[..end].trim();
                if !inner.is_empty() && best.is_none_or(|(b, _)| start < b) {
                    best = Some((start, inner));
                }
            }
        }
    }
    best.map(|(_, v)| v)
}

fn extract_all_quoted(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = s;
    while !rest.is_empty() {
        let next_dq = rest.find('"');
        let next_sq = rest.find('\'');
        let (start, q) = match (next_dq, next_sq) {
            (Some(d), Some(sq)) if d < sq => (d, '"'),
            (Some(_), Some(sq)) => (sq, '\''),
            (Some(d), None) => (d, '"'),
            (None, Some(sq)) => (sq, '\''),
            (None, None) => break,
        };
        let after = &rest[start + 1..];
        let Some(end) = after.find(q) else {
            break;
        };
        let inner = after[..end].trim();
        if !inner.is_empty() {
            out.push(inner);
        }
        rest = &after[end + 1..];
    }
    out
}

fn parent_dir_name(file_path: &str) -> &str {
    let trimmed = file_path.trim_matches(['/', '\\']);
    let mut parts = trimmed.rsplit(['/', '\\']);
    let _fname = parts.next();
    parts.next().filter(|s| !s.is_empty()).unwrap_or("gradle-project")
}
