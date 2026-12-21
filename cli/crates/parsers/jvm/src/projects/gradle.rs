//! Pure UAST Gradle project & settings manifest parser (`build.gradle`, `build.gradle.kts`,
//! `settings.gradle`, `settings.gradle.kts`).
//!
//! Zero `std::fs`: parses only `ctx.source` into `WorkspaceDeclaration` (for `settings.gradle*`)
//! or `ProjectDeclaration` (for `build.gradle*`) + `PackageDependency` + `ProjectReference` +
//! `BuildProperty`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser, line_span, subslice_offset};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRefKind, ProjectRoleHint,
    PropertySheetKind, SourceSlice, TextSpan, UastArena,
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
    files::aidl::ID,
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
            "libs.versions.toml",
        ]
    }

    fn is_aggregator_manifest(&self, file_name: &str) -> bool {
        file_name.eq_ignore_ascii_case("settings.gradle")
            || file_name.eq_ignore_ascii_case("settings.gradle.kts")
            || file_name.eq_ignore_ascii_case("libs.versions.toml")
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

        let root_child = if fname.eq_ignore_ascii_case("libs.versions.toml") {
            parse_versions_toml(source, ctx.file_path, doc_span, eco, &mut arena)
        } else if is_settings {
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

    let mut in_include_block = false;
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
        let is_include_line = trimmed.starts_with("include(") || trimmed.starts_with("include ");
        if is_include_line || in_include_block {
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
            if is_include_line && trimmed.contains('(') && !trimmed.contains(')') {
                in_include_block = true;
            } else if in_include_block && trimmed.contains(')') {
                in_include_block = false;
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
    let mut has_runtime_test_dep = false;
    let mut has_non_test_runtime_dep = false;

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
            || trimmed.starts_with("jvmTestImplementation")
            || trimmed.starts_with("commonTestImplementation")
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
            || trimmed.starts_with("compile(")
            || trimmed.starts_with("compile ")
            || trimmed.starts_with("add(")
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

        // Gradle type-safe project accessors: `implementation(projects.fooBar)`
        if let Some(acc) = extract_gradle_accessor(trimmed, "projects.") {
            let kebab = camel_to_kebab(acc);
            let t_slice = arena.intern_str(&kebab);
            let off = subslice_offset(source, acc);
            proj_refs.push(arena.alloc(
                line_span(off, off + acc.len(), line_0),
                NodePayload::ProjectReference {
                    target_path: t_slice,
                    alias: SourceSlice::EMPTY,
                    kind: ProjectRefKind::ProjectRef,
                },
            ));
            continue;
        }

        // Gradle Version Catalog reference: `implementation(libs.kotlinx.coroutines.core)` or `libs.bundles.*`
        if let Some(alias) = extract_gradle_accessor(trimmed, "libs.") {
            let full_alias = format!("libs.{alias}");
            if sc == DependencyScope::Runtime {
                if is_gradle_test_harness_dep(&full_alias) {
                    has_runtime_test_dep = true;
                } else {
                    has_non_test_runtime_dep = true;
                }
            }
            let name_slice = arena.intern_str(&full_alias);
            let off = subslice_offset(source, alias);
            deps.push(arena.alloc(
                line_span(off, off + alias.len(), line_0),
                NodePayload::PackageDependency {
                    name: name_slice,
                    version: SourceSlice::EMPTY,
                    scope: sc,
                    is_workspace_inherited: true,
                },
            ));
            continue;
        }

        // Kotlin stdlib / test shorthand: `implementation(kotlin("test"))`
        if let Some(kt_pos) = trimmed.find("kotlin(")
            && let Some(mod_name) = extract_first_quoted(&trimmed[kt_pos + 7..])
            && !mod_name.contains(':')
        {
            let full = format!("org.jetbrains.kotlin:kotlin-{mod_name}");
            if sc == DependencyScope::Runtime {
                if is_gradle_test_harness_dep(&full) {
                    has_runtime_test_dep = true;
                } else {
                    has_non_test_runtime_dep = true;
                }
            }
            let name_slice = arena.intern_str(&full);
            let off = subslice_offset(source, mod_name);
            deps.push(arena.alloc(
                line_span(off, off + mod_name.len(), line_0),
                NodePayload::PackageDependency {
                    name: name_slice,
                    version: SourceSlice::EMPTY,
                    scope: sc,
                    is_workspace_inherited: true,
                },
            ));
            continue;
        }

        // Direct `"group:artifact[:version]"` coordinate (also works inside `add("cfg", "g:a:v")`)
        for quoted in extract_all_quoted(trimmed) {
            let mut parts = quoted.splitn(3, ':');
            if let (Some(g), Some(a)) = (parts.next(), parts.next())
                && !g.is_empty()
                && !a.is_empty()
                && !g.contains(' ')
                && !a.contains(' ')
            {
                let ver = parts.next().filter(|v| !v.is_empty());
                let full = format!("{g}:{a}");
                if sc == DependencyScope::Runtime {
                    if is_gradle_test_harness_dep(&full) {
                        has_runtime_test_dep = true;
                    } else {
                        has_non_test_runtime_dep = true;
                    }
                }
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
                break;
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

    let is_android_app = source.lines().any(|raw_line| {
        let line = raw_line.split("//").next().unwrap_or("");
        if line.contains("apply false") {
            return false;
        }
        line.contains("android.application")
            || line.contains("android-application")
            || ((line.contains("id(")
                || line.contains("id ")
                || line.contains("alias(")
                || line.contains("plugin"))
                && (line.contains("android.app\"")
                    || line.contains("android.app'")
                    || line.contains("android-app\"")
                    || line.contains("android-app'")
                    || line.contains(".android.app)")))
    });
    let is_java_library = source.contains("java-library")
        || source.contains("com.android.library")
        || has_disabled_boot_jar(source);
    let has_spring_boot_plugin = source.lines().any(|raw_line| {
        let line = raw_line.split("//").next().unwrap_or("");
        line.contains("org.springframework.boot") && !line.contains("org.springframework.boot:")
    });
    let is_web = !is_java_library
        && (has_spring_boot_plugin
            || source.contains("io.ktor.plugin")
            || source.contains("libs.plugins.ktor")
            || source.contains("ktorLibs.server")
            || source.contains("ktor-server")
            || source.contains("quarkus-resteasy")
            || source.contains("micronaut-http-server"));
    let is_gradle_application = !is_android_app
        && !is_java_library
        && !is_web
        && source.lines().any(|raw_line| {
            let line = raw_line.split("//").next().unwrap_or("").trim();
            if line.contains("apply false") {
                return false;
            }
            line == "application"
                || line == "application()"
                || line.contains("id(\"application\")")
                || line.contains("id 'application'")
                || line.contains("id(\"org.gradle.application\")")
                || line.contains("id 'org.gradle.application'")
                || line.contains("plugin: 'application'")
                || line.contains("plugin: \"application\"")
        });
    let is_test = has_gradle_test_harness_plugin(source)
        || (!is_android_app
            && !is_java_library
            && !is_web
            && !is_gradle_application
            && has_runtime_test_dep
            && !has_non_test_runtime_dep);
    let role_hint = if is_test {
        ProjectRoleHint::TestSuite
    } else if is_android_app {
        ProjectRoleHint::Application
    } else if is_web {
        ProjectRoleHint::Service
    } else if is_gradle_application {
        ProjectRoleHint::Cli
    } else {
        ProjectRoleHint::Library
    };

    let dep_range = arena.push_children(&deps);
    let ref_range = arena.push_children(&proj_refs);
    let prop_range = arena.push_children(&props);

    let is_root_aggregator = !file_path.contains(['/', '\\'])
        && deps.is_empty()
        && proj_refs.is_empty()
        && !is_android_app
        && !source.contains("kotlin(\"multiplatform\")")
        && (source.contains("allprojects")
            || source.contains("subprojects")
            || source.contains("apply false"));

    if is_root_aggregator {
        return arena.alloc(
            doc_span,
            NodePayload::PropertySheetDeclaration {
                kind: PropertySheetKind::PackageVersions,
                ecosystem: eco,
                extends: SourceSlice::EMPTY,
                dependencies: dep_range,
                properties: prop_range,
            },
        );
    }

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

fn is_gradle_test_harness_dep(coord: &str) -> bool {
    let artifact = coord
        .rsplit_once(':')
        .map_or(coord, |(_, a)| a)
        .to_ascii_lowercase();
    matches!(
        artifact.as_str(),
        "spring-boot-starter-test"
            | "spring-test"
            | "junit"
            | "junit-jupiter"
            | "junit-jupiter-api"
            | "junit-jupiter-engine"
            | "junit-jupiter-params"
            | "junit-platform-launcher"
            | "mockito-core"
            | "mockito-junit-jupiter"
            | "mockito-kotlin"
            | "mockk"
            | "assertj-core"
            | "testng"
            | "spock-core"
            | "kotlin-test"
            | "kotlin-test-junit"
            | "kotlin-test-junit5"
            | "kotest-runner-junit5"
            | "kotest-assertions-core"
            | "hamcrest"
            | "hamcrest-core"
            | "truth"
            | "rest-assured"
    )
}

fn has_gradle_test_harness_plugin(source: &str) -> bool {
    let mut has_android_test = false;
    let mut has_test_harness = false;
    let mut has_main_plugin = false;
    for raw_line in source.lines() {
        let line = raw_line.split("//").next().unwrap_or("").trim();
        if line.is_empty() || line.contains("apply false") {
            continue;
        }
        if line.contains("com.android.test") {
            has_android_test = true;
        }
        if line.contains("jvm-test-suite")
            || line.contains("io.gatling.gradle")
            || line.contains("org.jetbrains.kotlinx.benchmark")
            || line.contains("java-test-fixtures")
        {
            has_test_harness = true;
        }
        if line.contains("com.android.application")
            || line.contains("com.android.library")
            || line.contains("java-library")
            || line.contains("\"application\"")
            || line.contains("'application'")
            || line.contains("\"java\"")
            || line.contains("'java'")
            || line.contains("org.jetbrains.kotlin.jvm")
            || line.contains("kotlin(\"jvm\")")
            || line.contains("org.springframework.boot")
        {
            has_main_plugin = true;
        }
    }
    has_android_test || (has_test_harness && !has_main_plugin)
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

/// Parses Gradle Version Catalog (`gradle/libs.versions.toml`) into a `PropertySheetDeclaration`
/// carrying `catalog:<dotted_alias> = "<group:artifact[:version]>"` and
/// `catalog_bundle:<dotted_bundle> = "<alias1>,<alias2>,..."`.
fn parse_versions_toml(
    source: &str,
    file_path: &str,
    doc_span: TextSpan,
    eco: SourceSlice,
    arena: &mut UastArena,
) -> NodeId {
    use std::collections::HashMap;

    let mut versions: HashMap<String, String> = HashMap::new();
    let mut libs: Vec<(String, String, Option<String>, u32)> = Vec::new();
    let mut bundles: Vec<(String, Vec<String>, u32)> = Vec::new();
    let mut section = "";

    for (idx, raw_line) in source.lines().enumerate() {
        let line_0 = idx as u32;
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim();
            continue;
        }
        let Some((lhs, rhs)) = line.split_once('=') else {
            continue;
        };
        let key = lhs.trim().trim_matches(['"', '\'']);
        let val = rhs.trim();
        if key.is_empty() || val.is_empty() {
            continue;
        }

        match section {
            "versions" => {
                if let Some(v) = extract_first_quoted(val) {
                    versions.insert(key.to_owned(), v.to_owned());
                }
            }
            "libraries" => {
                let alias_norm = normalize_catalog_alias(key);
                if val.starts_with('"') || val.starts_with('\'') {
                    if let Some(coord) = extract_first_quoted(val) {
                        let mut parts = coord.splitn(3, ':');
                        if let (Some(g), Some(a)) = (parts.next(), parts.next()) {
                            let ver = parts.next().filter(|v| !v.is_empty()).map(str::to_owned);
                            libs.push((alias_norm, format!("{g}:{a}"), ver, line_0));
                        }
                    }
                } else if val.starts_with('{') {
                    let module = extract_toml_inline_str(val, "module");
                    let group = extract_toml_inline_str(val, "group");
                    let name = extract_toml_inline_str(val, "name");
                    let ver_ref = extract_toml_inline_str(val, "version.ref");
                    let ver_lit = if ver_ref.is_none() {
                        extract_toml_inline_str(val, "version")
                    } else {
                        None
                    };
                    let coord = if let Some(m) = module {
                        let mut parts = m.splitn(3, ':');
                        match (parts.next(), parts.next()) {
                            (Some(g), Some(a)) => Some((
                                format!("{g}:{a}"),
                                parts.next().filter(|v| !v.is_empty()).map(str::to_owned),
                            )),
                            _ => None,
                        }
                    } else if let (Some(g), Some(a)) = (group, name) {
                        Some((format!("{g}:{a}"), None))
                    } else {
                        None
                    };
                    if let Some((ga, inline_ver)) = coord {
                        let resolved_ver = inline_ver
                            .or_else(|| ver_lit.map(str::to_owned))
                            .or_else(|| ver_ref.and_then(|r| versions.get(r).cloned()));
                        libs.push((alias_norm, ga, resolved_ver, line_0));
                    }
                }
            }
            "bundles" => {
                let alias_norm = normalize_catalog_alias(key);
                let items: Vec<String> = extract_all_quoted(val)
                    .into_iter()
                    .map(normalize_catalog_alias)
                    .collect();
                if !items.is_empty() {
                    bundles.push((alias_norm, items, line_0));
                }
            }
            _ => {}
        }
    }

    let mut props = Vec::new();
    if parent_dir_name(file_path).eq_ignore_ascii_case("gradle") {
        let k = arena.intern_str("catalog_root");
        let v = arena.intern_str("..");
        props.push(arena.alloc(doc_span, NodePayload::BuildProperty { key: k, value: v }));
    }

    let mut deps = Vec::new();
    for (alias, ga, ver, line_0) in libs {
        let key_s = format!("catalog:{alias}");
        let val_s = match &ver {
            Some(v) => format!("{ga}:{v}"),
            None => ga.clone(),
        };
        let k = arena.intern_str(&key_s);
        let v = arena.intern_str(&val_s);
        props.push(arena.alloc(
            line_span(0, 0, line_0),
            NodePayload::BuildProperty { key: k, value: v },
        ));
        let name_s = arena.intern_str(&ga);
        let ver_s = match ver {
            Some(v) => arena.intern_str(&v),
            None => SourceSlice::EMPTY,
        };
        deps.push(arena.alloc(
            line_span(0, 0, line_0),
            NodePayload::PackageDependency {
                name: name_s,
                version: ver_s,
                scope: DependencyScope::Runtime,
                is_workspace_inherited: false,
            },
        ));
    }

    for (bundle_alias, items, line_0) in bundles {
        let key_s = format!("catalog_bundle:{bundle_alias}");
        let val_s = items.join(",");
        let k = arena.intern_str(&key_s);
        let v = arena.intern_str(&val_s);
        props.push(arena.alloc(
            line_span(0, 0, line_0),
            NodePayload::BuildProperty { key: k, value: v },
        ));
    }

    let prop_range = arena.push_children(&props);
    let dep_range = arena.push_children(&deps);
    arena.alloc(
        doc_span,
        NodePayload::PropertySheetDeclaration {
            kind: PropertySheetKind::PackageVersions,
            ecosystem: eco,
            extends: SourceSlice::EMPTY,
            dependencies: dep_range,
            properties: prop_range,
        },
    )
}

fn normalize_catalog_alias(raw: &str) -> String {
    raw.trim()
        .to_ascii_lowercase()
        .replace(['-', '_'], ".")
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_dq = false;
    let mut in_sq = false;
    for (i, ch) in line.char_indices() {
        match ch {
            '"' if !in_sq => in_dq = !in_dq,
            '\'' if !in_dq => in_sq = !in_sq,
            '#' if !in_dq && !in_sq => return &line[..i],
            _ => {}
        }
    }
    line
}

fn extract_toml_inline_str<'a>(table: &'a str, key: &str) -> Option<&'a str> {
    let mut rest = table;
    while let Some(pos) = rest.find(key) {
        let before_ok = pos == 0
            || !rest.as_bytes()[pos - 1].is_ascii_alphanumeric()
                && rest.as_bytes()[pos - 1] != b'_'
                && rest.as_bytes()[pos - 1] != b'.';
        let after = &rest[pos + key.len()..];
        let trimmed = after.trim_start();
        if before_ok && let Some(rhs) = trimmed.strip_prefix('=') {
            return extract_first_quoted(rhs);
        }
        rest = after;
    }
    None
}

fn extract_gradle_accessor<'a>(line: &'a str, prefix: &str) -> Option<&'a str> {
    let pos = line.find(prefix)?;
    if pos > 0 {
        let prev = line.as_bytes()[pos - 1];
        if prev.is_ascii_alphanumeric() || prev == b'_' || prev == b'.' {
            return None;
        }
    }
    let after = &line[pos + prefix.len()..];
    let end = after
        .bytes()
        .position(|b| !(b.is_ascii_alphanumeric() || b == b'_' || b == b'.'))
        .unwrap_or(after.len());
    let ident = after[..end].trim_end_matches('.');
    if ident.is_empty() { None } else { Some(ident) }
}

fn camel_to_kebab(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    for (i, ch) in s.chars().enumerate() {
        if ch == '.' {
            out.push('/');
        } else if ch.is_ascii_uppercase() {
            if i > 0 && !out.ends_with('/') && !out.ends_with('-') {
                out.push('-');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn has_disabled_boot_jar(source: &str) -> bool {
    if source.contains("bootJar.enabled = false")
        || source.contains("bootJar.enabled=false")
        || source.contains("bootJar { enabled = false }")
    {
        return true;
    }
    let mut rest = source;
    while let Some(pos) = rest.find("bootJar") {
        let after = &rest[pos + "bootJar".len()..];
        let trimmed = after.trim_start();
        if let Some(after_brace) = trimmed.strip_prefix('{') {
            let mut depth = 1usize;
            let mut end = after_brace.len();
            for (idx, b) in after_brace.bytes().enumerate() {
                match b {
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            end = idx;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let block = &after_brace[..end];
            if block.contains("enabled = false") || block.contains("enabled=false") {
                return true;
            }
        }
        rest = after;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradle_role(path: &str, src: &str) -> (ProjectRoleHint, bool) {
        let (arena, _) = GradleProjectParser
            .parse_manifest_to_uast(&ParseContext::new(path, src))
            .expect("gradle manifest");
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
    fn gradle_is_test_uses_test_plugins_not_project_name_suffix() {
        assert_eq!(
            gradle_role("my-app-tests/build.gradle.kts", "plugins { `java-library` }"),
            (ProjectRoleHint::Library, false)
        );
        assert_eq!(
            gradle_role("app/build.gradle.kts", "plugins { id(\"com.android.test\") }"),
            (ProjectRoleHint::TestSuite, true)
        );
        assert_eq!(
            gradle_role("perf/build.gradle.kts", "plugins { id(\"jvm-test-suite\") }"),
            (ProjectRoleHint::TestSuite, true)
        );
        assert_eq!(
            gradle_role(
                "core/unit-test/build.gradle.kts",
                "dependencies {\n    implementation(\"org.springframework.boot:spring-boot-starter-test\")\n}\n"
            ),
            (ProjectRoleHint::TestSuite, true)
        );
        assert_eq!(
            gradle_role(
                "core/service/build.gradle.kts",
                "dependencies {\n    implementation(\"org.springframework.boot:spring-boot-starter-web\")\n    implementation(\"org.springframework.boot:spring-boot-starter-test\")\n}\n"
            ),
            (ProjectRoleHint::Library, false)
        );
    }
}
