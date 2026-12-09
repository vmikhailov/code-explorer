//! Pure UAST Apple project manifest parser (`Package.swift`, `Podfile`, `*.xcodeproj`/`project.pbxproj`).
//!
//! Zero `std::fs`: parses only `ctx.source` into `ProjectDeclaration` + `PackageDependency`
//! + `BuildProperty` + `FileEntry`.

use ce_parser_sdk::{
    ParseContext, ParseResult, ParserId, ProjectParser, line_span, subslice_offset,
};
use ce_uast::{
    DependencyScope, FileEntryKind, NodeId, NodePayload, NodeRange, ProjectRoleHint, SourceSlice,
    TextSpan, UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("apple.swiftpm");

pub const APPLE_PREFERRED_PARSERS: &[ParserId] = &[
    files::swift::ID,
    files::objc::ID,
    ce_parser_common::json::ID,
    ce_parser_common::xml::ID,
    ce_parser_common::yaml::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct SwiftPmParser;

impl ProjectParser for SwiftPmParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "swiftpm"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["Package.swift", "Podfile", "project.pbxproj", "*.xcodeproj"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        low == "info.plist"
            || low == "entitlements.plist"
            || low.ends_with(".xcconfig")
            || low == "package.resolved"
            || low == "podfile.lock"
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &[".build", "DerivedData", "Pods", ".swiftpm", "Carthage"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        APPLE_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let fname = ctx.file_name();
        if fname.eq_ignore_ascii_case("Podfile") {
            parse_podfile(ctx)
        } else if fname.eq_ignore_ascii_case("project.pbxproj")
            || fname.to_ascii_lowercase().ends_with(".xcodeproj")
        {
            parse_pbxproj(ctx)
        } else {
            parse_package_swift(ctx)
        }
    }
}

fn parse_package_swift(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
    let mut deps = Vec::new();
    let mut props = Vec::new();

    let mut pkg_name: Option<&str> = None;
    let mut is_exec = false;
    let mut is_server = false;

    let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
    for (line_idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let trimmed = raw_line.trim();
        let abs_start = line_start + (raw_line.len() - raw_line.trim_start().len());
        let sp = line_span(abs_start, abs_start + trimmed.len(), line_idx as u32);

        if trimmed.starts_with("// swift-tools-version:") {
            let ver = trimmed
                .strip_prefix("// swift-tools-version:")
                .unwrap_or("")
                .trim();
            if !ver.is_empty() {
                let k = arena.intern_str("swift-tools-version");
                let off = subslice_offset(source, ver);
                props.push(arena.alloc(
                    sp,
                    NodePayload::BuildProperty {
                        key: k,
                        value: SourceSlice::new(off, off + ver.len()),
                    },
                ));
            }
        } else if !trimmed.starts_with("//") {
            if pkg_name.is_none()
                && let Some(idx) = trimmed.find("name:")
                && let Some(val) = extract_first_quoted(&trimmed[idx + 5..])
            {
                pkg_name = Some(val);
            }
            if trimmed.contains(".executableTarget(") || trimmed.contains(".executable(") {
                is_exec = true;
            }
            let low = trimmed.to_ascii_lowercase();
            if low.contains("vapor") || low.contains("hummingbird") {
                is_server = true;
            }
            if trimmed.contains(".package(")
                && let Some(url_idx) = trimmed.find("url:")
                && let Some(url) = extract_first_quoted(&trimmed[url_idx + 4..])
            {
                let dep_name = url
                    .trim_end_matches('/')
                    .rsplit('/')
                    .next()
                    .unwrap_or(url)
                    .trim_end_matches(".git");
                if !dep_name.is_empty() {
                    let ver = trimmed
                        .find("from:")
                        .and_then(|i| extract_first_quoted(&trimmed[i + 5..]))
                        .or_else(|| {
                            trimmed
                                .find("exact:")
                                .and_then(|i| extract_first_quoted(&trimmed[i + 6..]))
                        });
                    let d_slice = arena.intern_str(dep_name);
                    let v_slice = match ver {
                        Some(v) => {
                            let off = subslice_offset(source, v);
                            SourceSlice::new(off, off + v.len())
                        }
                        None => SourceSlice::EMPTY,
                    };
                    deps.push(arena.alloc(
                        sp,
                        NodePayload::PackageDependency {
                            name: d_slice,
                            version: v_slice,
                            scope: DependencyScope::Runtime,
                            is_workspace_inherited: false,
                        },
                    ));
                }
            }
        }

        line_start += raw_line.len();
    }

    let fallback = parent_dir_name(ctx.file_path).unwrap_or("swift-package");
    let name_str = pkg_name.unwrap_or(fallback);
    let role_hint = if is_server {
        ProjectRoleHint::Service
    } else if is_exec {
        ProjectRoleHint::Application
    } else {
        ProjectRoleHint::Library
    };

    finalize_apple_project(
        arena,
        source,
        name_str,
        "swiftpm",
        "swiftpm",
        role_hint,
        deps,
        props,
        Vec::new(),
    )
}

fn parse_podfile(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
    let mut deps = Vec::new();
    let mut props = Vec::new();
    let mut target_name: Option<&str> = None;
    let mut in_test_target = false;

    let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
    for (line_idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let trimmed = raw_line.trim();
        let abs_start = line_start + (raw_line.len() - raw_line.trim_start().len());
        let sp = line_span(abs_start, abs_start + trimmed.len(), line_idx as u32);

        if !trimmed.is_empty() && !trimmed.starts_with('#') {
            if let Some(rest) = trimmed.strip_prefix("target ")
                && let Some(t) = extract_first_quoted(rest)
            {
                let low = t.to_ascii_lowercase();
                if low.ends_with("tests") || low.ends_with("test") {
                    in_test_target = true;
                } else {
                    in_test_target = false;
                    if target_name.is_none() {
                        target_name = Some(t);
                    }
                }
            } else if trimmed == "end" {
                in_test_target = false;
            } else if let Some(rest) = trimmed.strip_prefix("platform ") {
                let k = arena.intern_str("platform");
                let off = subslice_offset(source, rest);
                props.push(arena.alloc(
                    sp,
                    NodePayload::BuildProperty {
                        key: k,
                        value: SourceSlice::new(off, off + rest.len()),
                    },
                ));
            } else if let Some(rest) = trimmed.strip_prefix("pod ")
                && let Some(pod_name) = extract_first_quoted(rest)
            {
                let after_name = rest
                    .find(pod_name)
                    .map(|i| &rest[i + pod_name.len() + 1..])
                    .unwrap_or("");
                let ver = after_name
                    .split_once(',')
                    .and_then(|(_, rhs)| extract_first_quoted(rhs));
                let p_off = subslice_offset(source, pod_name);
                let v_slice = match ver {
                    Some(v) => {
                        let off = subslice_offset(source, v);
                        SourceSlice::new(off, off + v.len())
                    }
                    None => SourceSlice::EMPTY,
                };
                deps.push(arena.alloc(
                    sp,
                    NodePayload::PackageDependency {
                        name: SourceSlice::new(p_off, p_off + pod_name.len()),
                        version: v_slice,
                        scope: if in_test_target {
                            DependencyScope::Test
                        } else {
                            DependencyScope::Runtime
                        },
                        is_workspace_inherited: false,
                    },
                ));
            }
        }

        line_start += raw_line.len();
    }

    let fallback = parent_dir_name(ctx.file_path).unwrap_or("cocoapods-app");
    let name_str = target_name.unwrap_or(fallback);
    finalize_apple_project(
        arena,
        source,
        name_str,
        "cocoapods",
        "cocoapods",
        ProjectRoleHint::Application,
        deps,
        props,
        Vec::new(),
    )
}

fn parse_pbxproj(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 64).max(32));
    let mut deps = Vec::new();
    let mut props = Vec::new();
    let mut entries = Vec::new();
    let mut target_name: Option<&str> = None;

    let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
    for (line_idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let trimmed = raw_line.trim();
        let abs_start = line_start + (raw_line.len() - raw_line.trim_start().len());
        let sp = line_span(abs_start, abs_start + trimmed.len(), line_idx as u32);

        if target_name.is_none()
            && let Some(rhs) = trimmed.strip_prefix("productName =")
        {
            let val = rhs.trim().trim_end_matches(';').trim_matches('"');
            if !val.is_empty() && !val.starts_with('$') {
                target_name = Some(val);
            }
        }
        if let Some(rhs) = trimmed.strip_prefix("PRODUCT_BUNDLE_IDENTIFIER =") {
            let val = rhs.trim().trim_end_matches(';').trim_matches('"');
            if !val.is_empty() {
                let k = arena.intern_str("PRODUCT_BUNDLE_IDENTIFIER");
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
        if let Some(rhs) = trimmed.strip_prefix("repositoryURL =")
            && let Some(url) = extract_first_quoted(rhs)
        {
            let pkg = url
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or(url)
                .trim_end_matches(".git");
            if !pkg.is_empty() {
                let name_slice = arena.intern_str(pkg);
                deps.push(arena.alloc(
                    sp,
                    NodePayload::PackageDependency {
                        name: name_slice,
                        version: SourceSlice::EMPTY,
                        scope: DependencyScope::Runtime,
                        is_workspace_inherited: false,
                    },
                ));
            }
        }
        if let Some(idx) = trimmed.find("path = ") {
            let after = &trimmed[idx + 7..];
            let path_val = after
                .split([';', '}'])
                .next()
                .unwrap_or("")
                .trim()
                .trim_matches('"');
            if matches!(
                path_val.rsplit('.').next().map(str::to_ascii_lowercase).as_deref(),
                Some("swift" | "m" | "mm" | "h")
            ) {
                let off = subslice_offset(source, path_val);
                entries.push(arena.alloc(
                    sp,
                    NodePayload::FileEntry {
                        path: SourceSlice::new(off, off + path_val.len()),
                        kind: FileEntryKind::Source,
                    },
                ));
            }
        }

        line_start += raw_line.len();
    }

    let fallback = xcodeproj_name(ctx.file_path)
        .or_else(|| parent_dir_name(ctx.file_path))
        .unwrap_or("xcode-app");
    let name_str = target_name.unwrap_or(fallback);
    finalize_apple_project(
        arena,
        source,
        name_str,
        "xcode",
        "xcode",
        ProjectRoleHint::Application,
        deps,
        props,
        entries,
    )
}

#[allow(clippy::too_many_arguments)]
fn finalize_apple_project(
    mut arena: UastArena,
    source: &str,
    name_str: &str,
    ecosystem: &str,
    project_type: &str,
    role_hint: ProjectRoleHint,
    deps: Vec<NodeId>,
    props: Vec<NodeId>,
    entries: Vec<NodeId>,
) -> ParseResult<(UastArena, NodeId)> {
    let name_slice = arena.intern_str(name_str);
    let pkg_slice = arena.intern_str(name_str);
    let eco_slice = arena.intern_str(ecosystem);
    let ptype_slice = arena.intern_str(project_type);

    let low_name = name_str.to_ascii_lowercase();
    let is_test = low_name.ends_with("tests") || low_name.ends_with("test");
    let final_role = if is_test {
        ProjectRoleHint::TestSuite
    } else {
        role_hint
    };

    let dep_range = arena.push_children(&deps);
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
            role_hint: final_role,
            is_test,
            dependencies: dep_range,
            project_refs: NodeRange::EMPTY,
            properties: prop_range,
            entries: entry_range,
        },
    );
    arena.set_parents(dep_range, proj_id);
    arena.set_parents(prop_range, proj_id);
    arena.set_parents(entry_range, proj_id);

    let children = arena.push_children(&[proj_id]);
    let doc = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    Ok((arena, doc))
}

fn extract_first_quoted(s: &str) -> Option<&str> {
    let s = s.trim();
    for q in ['"', '\''] {
        if let Some(start) = s.find(q) {
            let rest = &s[start + 1..];
            if let Some(end) = rest.find(q) {
                let inner = rest[..end].trim();
                if !inner.is_empty() {
                    return Some(inner);
                }
            }
        }
    }
    None
}

fn parent_dir_name(rel_path: &str) -> Option<&str> {
    let norm = rel_path.trim_matches(['/', '\\']);
    let (dir, _) = norm.rsplit_once(['/', '\\'])?;
    let base = dir.rsplit(['/', '\\']).next().unwrap_or(dir);
    (!base.is_empty()).then_some(base)
}

fn xcodeproj_name(rel_path: &str) -> Option<&str> {
    for seg in rel_path.split(['/', '\\']) {
        if let Some(stem) = seg.strip_suffix(".xcodeproj")
            && !stem.is_empty()
        {
            return Some(stem);
        }
    }
    None
}
