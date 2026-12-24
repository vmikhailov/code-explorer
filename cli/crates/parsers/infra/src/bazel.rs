//! Pure UAST Bazel / Buck2 project & workspace manifest parser
//! (`MODULE.bazel`, `WORKSPACE`, `WORKSPACE.bazel`, `BUILD`, `BUILD.bazel`, `BUCK`).
//!
//! Zero `std::fs`: parses Starlark build definitions into canonical `WorkspaceDeclaration` /
//! `ProjectDeclaration`, `PackageDependency`, `ProjectReference`, and `BuildProperty` UAST nodes.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser, line_span};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRefKind, ProjectRoleHint, SourceSlice,
    TextSpan, UastArena,
};
use rustc_hash::FxHashSet;

use crate::starlark;

pub const PROJECT_ID: ParserId = ParserId("infra.bazel");

pub const BAZEL_PREFERRED_PARSERS: &[ParserId] = &[
    starlark::ID,
    ParserId("json"),
    ParserId("yaml"),
    ParserId("toml"),
];

/// Stateless Layer 2 manifest parser for Bazel & Buck2 workspaces and packages.
#[derive(Debug, Default, Clone, Copy)]
pub struct BazelProjectParser;

impl ProjectParser for BazelProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        PROJECT_ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "bazel"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &[
            "MODULE.bazel",
            "WORKSPACE",
            "WORKSPACE.bazel",
            "BUILD",
            "BUILD.bazel",
            "BUCK",
        ]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        matches!(
            low.as_str(),
            ".bazelrc" | ".bazelversion" | ".bazelignore" | ".buckconfig" | "module.bazel.lock"
        )
    }

    fn manifest_is_also_source(&self, _file_name: &str) -> bool {
        true
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &[
            "bazel-bin",
            "bazel-out",
            "bazel-testlogs",
            "buck-out",
            ".bazel",
        ]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        BAZEL_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let fname = ctx.file_name();
        let is_workspace = matches!(
            fname,
            "MODULE.bazel" | "WORKSPACE" | "WORKSPACE.bazel"
        );
        if is_workspace {
            Ok(parse_bazel_workspace(ctx))
        } else {
            Ok(parse_bazel_build(ctx))
        }
    }
}

fn doc_span_for(src: &str) -> TextSpan {
    TextSpan {
        start_byte: 0,
        end_byte: src.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: src.lines().count().saturating_sub(1) as u32,
        end_col: 0,
    }
}

fn parent_dir_or_default(file_path: &str, default_name: &str) -> String {
    let norm = file_path.replace('\\', "/");
    if let Some((dir, _)) = norm.rsplit_once('/') {
        let leaf = dir.rsplit('/').next().unwrap_or(dir);
        if !leaf.is_empty() && leaf != "." {
            return leaf.to_owned();
        }
    }
    default_name.to_owned()
}

/// Scans top-level Starlark function calls `callee( ... )`, returning `(callee, args_body, line_0)`.
fn scan_starlark_calls(source: &str) -> Vec<(String, String, u32)> {
    let mut out = Vec::new();
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut line = 0u32;

    while i < len {
        match bytes[i] {
            b'\n' => {
                line += 1;
                i += 1;
            }
            b'#' => {
                while i < len && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'"' | b'\'' => {
                i = skip_starlark_string(bytes, i, &mut line);
            }
            b if b.is_ascii_alphabetic() || b == b'_' => {
                let start = i;
                let start_line = line;
                while i < len
                    && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.')
                {
                    i += 1;
                }
                let ident = &source[start..i];
                let mut j = i;
                while j < len && matches!(bytes[j], b' ' | b'\t') {
                    j += 1;
                }
                if j < len && bytes[j] == b'(' {
                    let body_start = j + 1;
                    let mut depth = 1usize;
                    let mut k = body_start;
                    while k < len && depth > 0 {
                        match bytes[k] {
                            b'\n' => {
                                line += 1;
                                k += 1;
                            }
                            b'#' => {
                                while k < len && bytes[k] != b'\n' {
                                    k += 1;
                                }
                            }
                            b'"' | b'\'' => {
                                k = skip_starlark_string(bytes, k, &mut line);
                            }
                            b'(' => {
                                depth += 1;
                                k += 1;
                            }
                            b')' => {
                                depth -= 1;
                                k += 1;
                            }
                            _ => k += 1,
                        }
                    }
                    let body_end = if depth == 0 { k - 1 } else { k };
                    out.push((
                        ident.to_owned(),
                        source[body_start..body_end].to_owned(),
                        start_line,
                    ));
                    i = k;
                }
            }
            _ => i += 1,
        }
    }
    out
}

fn skip_starlark_string(bytes: &[u8], mut i: usize, line: &mut u32) -> usize {
    let q = bytes[i];
    let len = bytes.len();
    let triple = i + 2 < len && bytes[i + 1] == q && bytes[i + 2] == q;
    i += if triple { 3 } else { 1 };
    while i < len {
        if bytes[i] == b'\n' {
            *line += 1;
        }
        if bytes[i] == b'\\' && i + 1 < len {
            if bytes[i + 1] == b'\n' {
                *line += 1;
            }
            i += 2;
            continue;
        }
        if triple {
            if i + 2 < len && bytes[i] == q && bytes[i + 1] == q && bytes[i + 2] == q {
                return i + 3;
            }
        } else if bytes[i] == q {
            return i + 1;
        }
        i += 1;
    }
    len
}

fn extract_kw_string(args: &str, key: &str) -> Option<String> {
    let bytes = args.as_bytes();
    let key_bytes = key.as_bytes();
    let mut i = 0usize;
    let mut dummy_line = 0u32;
    let mut bracket_depth = 0usize;

    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => i = skip_starlark_string(bytes, i, &mut dummy_line),
            b'[' | b'{' | b'(' => {
                bracket_depth += 1;
                i += 1;
            }
            b']' | b'}' | b')' => {
                bracket_depth = bracket_depth.saturating_sub(1);
                i += 1;
            }
            b if bracket_depth == 0
                && (b.is_ascii_alphabetic() || b == b'_')
                && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_')) =>
            {
                let start = i;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                if &bytes[start..i] == key_bytes {
                    let mut j = i;
                    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if j < bytes.len() && bytes[j] == b'=' && bytes.get(j + 1) != Some(&b'=') {
                        j += 1;
                        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                            j += 1;
                        }
                        if let Some(s) = parse_quoted_at(args, j) {
                            return Some(s);
                        }
                    }
                }
            }
            _ => i += 1,
        }
    }
    None
}

fn extract_kw_string_list(args: &str, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = args.as_bytes();
    let key_bytes = key.as_bytes();
    let mut i = 0usize;
    let mut dummy_line = 0u32;
    let mut bracket_depth = 0usize;

    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => i = skip_starlark_string(bytes, i, &mut dummy_line),
            b'[' | b'{' | b'(' => {
                bracket_depth += 1;
                i += 1;
            }
            b']' | b'}' | b')' => {
                bracket_depth = bracket_depth.saturating_sub(1);
                i += 1;
            }
            b if bracket_depth == 0
                && (b.is_ascii_alphabetic() || b == b'_')
                && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_')) =>
            {
                let start = i;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                if &bytes[start..i] == key_bytes {
                    let mut j = i;
                    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if j < bytes.len() && bytes[j] == b'=' {
                        j += 1;
                        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                            j += 1;
                        }
                        if j < bytes.len() && bytes[j] == b'[' {
                            let list_start = j + 1;
                            let mut d = 1usize;
                            let mut k = list_start;
                            while k < bytes.len() && d > 0 {
                                match bytes[k] {
                                    b'"' | b'\'' => {
                                        if d == 1
                                            && let Some(s) = parse_quoted_at(args, k)
                                        {
                                            out.push(s);
                                        }
                                        k = skip_starlark_string(bytes, k, &mut dummy_line);
                                    }
                                    b'[' => {
                                        d += 1;
                                        k += 1;
                                    }
                                    b']' => {
                                        d -= 1;
                                        k += 1;
                                    }
                                    _ => k += 1,
                                }
                            }
                            return out;
                        }
                    }
                }
            }
            _ => i += 1,
        }
    }
    out
}

fn parse_quoted_at(s: &str, pos: usize) -> Option<String> {
    let bytes = s.as_bytes();
    let q = *bytes.get(pos)?;
    if q != b'"' && q != b'\'' {
        return None;
    }
    let mut i = pos + 1;
    let mut buf = String::new();
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && i + 1 < bytes.len() {
            i += 1;
            if let Some(ch) = s[i..].chars().next() {
                buf.push(ch);
                i += ch.len_utf8();
            }
            continue;
        }
        if b == q {
            return Some(buf);
        }
        if let Some(ch) = s[i..].chars().next() {
            buf.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    None
}

fn parse_bazel_workspace(ctx: &ParseContext<'_>) -> (UastArena, NodeId) {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
    let doc_span = doc_span_for(source);

    let mut ws_name: Option<String> = None;
    let mut ws_version: Option<String> = None;
    let mut deps = Vec::new();
    let mut props = Vec::new();
    let mut seen_deps: FxHashSet<String> = FxHashSet::default();

    for (callee, args, line_0) in scan_starlark_calls(source) {
        let span = line_span(0, 0, line_0);
        match callee.as_str() {
            "module" | "workspace" => {
                if ws_name.is_none() {
                    ws_name = extract_kw_string(&args, "name");
                }
                if ws_version.is_none() {
                    ws_version = extract_kw_string(&args, "version");
                }
            }
            "bazel_dep" => {
                if let Some(dep_name) = extract_kw_string(&args, "name")
                    && seen_deps.insert(dep_name.clone())
                {
                    let ver = extract_kw_string(&args, "version").unwrap_or_default();
                    let is_dev = args.contains("dev_dependency = True")
                        || args.contains("dev_dependency=True");
                    let n = arena.intern_str(&dep_name);
                    let v = if ver.is_empty() {
                        SourceSlice::EMPTY
                    } else {
                        arena.intern_str(&ver)
                    };
                    deps.push(arena.alloc(
                        span,
                        NodePayload::PackageDependency {
                            name: n,
                            version: v,
                            scope: if is_dev {
                                DependencyScope::Dev
                            } else {
                                DependencyScope::Runtime
                            },
                            is_workspace_inherited: false,
                        },
                    ));
                }
            }
            "http_archive" | "git_repository" | "go_repository" | "maven_install" => {
                if let Some(dep_name) = extract_kw_string(&args, "name")
                    && seen_deps.insert(dep_name.clone())
                {
                    let n = arena.intern_str(&dep_name);
                    deps.push(arena.alloc(
                        span,
                        NodePayload::PackageDependency {
                            name: n,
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

    if let Some(ver) = ws_version {
        let k = arena.intern_str("version");
        let v = arena.intern_str(&ver);
        props.push(arena.alloc(doc_span, NodePayload::BuildProperty { key: k, value: v }));
    }

    let name_str = ws_name.unwrap_or_else(|| parent_dir_or_default(ctx.file_path, "bazel-workspace"));
    let name_s = arena.intern_str(&name_str);
    let eco_s = arena.intern_str("bazel");
    let dep_range = arena.push_children(&deps);
    let prop_range = arena.push_children(&props);
    let ws = arena.alloc(
        doc_span,
        NodePayload::WorkspaceDeclaration {
            name: name_s,
            ecosystem: eco_s,
            members: NodeRange::EMPTY,
            dependencies: dep_range,
            properties: prop_range,
        },
    );
    arena.set_parents(dep_range, ws);
    arena.set_parents(prop_range, ws);

    let children = arena.push_children(&[ws]);
    let root = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, root);
    arena.root = Some(root);
    (arena, root)
}

fn is_buildable_target_rule(callee: &str) -> bool {
    let leaf = callee.rsplit('.').next().unwrap_or(callee);
    if matches!(
        leaf,
        "load"
            | "package"
            | "exports_files"
            | "licenses"
            | "distribs"
            | "filegroup"
            | "alias"
            | "config_setting"
            | "constraint_setting"
            | "constraint_value"
            | "platform"
            | "toolchain"
            | "toolchain_type"
            | "genrule"
            | "test_suite"
            | "sh_library"
            | "glob"
            | "select"
    ) {
        return false;
    }
    leaf == "binary"
        || leaf == "library"
        || leaf == "test"
        || leaf.ends_with("_binary")
        || leaf.ends_with("_library")
        || leaf.ends_with("_test")
        || leaf.ends_with("_service")
        || leaf.ends_with("_server")
        || leaf.ends_with("_app")
        || leaf.ends_with("_package")
        || leaf.ends_with("_project")
        || leaf.ends_with("_module")
        || leaf.ends_with("_plugin")
        || leaf.ends_with("_image")
        || leaf.ends_with("_bundle")
        || leaf.ends_with("_proto")
        || leaf.ends_with("_grpc")
        || matches!(
            leaf,
            "rust_proc_macro" | "ts_project" | "npm_package" | "py_wheel" | "oci_image" | "pkg_tar" | "pkg_deb" | "helm_chart"
        )
}

fn parse_bazel_build(ctx: &ParseContext<'_>) -> (UastArena, NodeId) {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
    let doc_span = doc_span_for(source);

    let mut primary_name: Option<String> = None;
    let mut has_buildable_target = false;
    let mut has_binary = false;
    let mut has_library = false;
    let mut has_test = false;
    let mut deps = Vec::new();
    let mut proj_refs = Vec::new();
    let mut seen_deps: FxHashSet<String> = FxHashSet::default();
    let mut seen_refs: FxHashSet<String> = FxHashSet::default();

    for (callee, args, line_0) in scan_starlark_calls(source) {
        if !is_buildable_target_rule(&callee) {
            continue;
        }
        let leaf = callee.rsplit('.').next().unwrap_or(callee.as_str());
        let span = line_span(0, 0, line_0);
        let tname_opt = extract_kw_string(&args, "name");
        if tname_opt.is_some() || !args.trim().is_empty() {
            has_buildable_target = true;
        }
        if let Some(tname) = tname_opt {
            if leaf.ends_with("_binary") || leaf == "binary" {
                has_binary = true;
                if primary_name.is_none() {
                    primary_name = Some(tname);
                }
            } else if leaf.ends_with("_test") || leaf == "test" {
                has_test = true;
            } else if leaf.ends_with("_library") || leaf == "library" {
                has_library = true;
                if primary_name.is_none() {
                    primary_name = Some(tname);
                }
            } else if primary_name.is_none() {
                primary_name = Some(tname);
            }
        }

        let is_test_rule = leaf.ends_with("_test") || leaf == "test";
        for label in extract_kw_string_list(&args, "deps") {
            if let Some(rest) = label.strip_prefix('@') {
                // External repo label `@rules_go//go:def` or `@crate_index//:serde`
                let repo_or_pkg = rest
                    .split_once("//")
                    .map(|(repo, sub)| {
                        let target = sub.rsplit(':').next().unwrap_or("");
                        if target.is_empty() || target == repo {
                            repo.to_owned()
                        } else {
                            format!("{repo}/{target}")
                        }
                    })
                    .unwrap_or_else(|| rest.to_owned());
                if !repo_or_pkg.is_empty() && seen_deps.insert(repo_or_pkg.clone()) {
                    let ns = arena.intern_str(&repo_or_pkg);
                    deps.push(arena.alloc(
                        span,
                        NodePayload::PackageDependency {
                            name: ns,
                            version: SourceSlice::EMPTY,
                            scope: if is_test_rule {
                                DependencyScope::Test
                            } else {
                                DependencyScope::Runtime
                            },
                            is_workspace_inherited: false,
                        },
                    ));
                }
            } else if let Some(local_pkg) = label.strip_prefix("//") {
                // Local workspace target `//services/orders:orders_lib` -> `services/orders`
                let pkg_path = local_pkg.split(':').next().unwrap_or(local_pkg).trim();
                if !pkg_path.is_empty() && seen_refs.insert(pkg_path.to_owned()) {
                    let ps = arena.intern_str(pkg_path);
                    proj_refs.push(arena.alloc(
                        span,
                        NodePayload::ProjectReference {
                            target_path: ps,
                            alias: SourceSlice::EMPTY,
                            kind: ProjectRefKind::ProjectRef,
                        },
                    ));
                }
            }
        }
    }

    if !has_buildable_target {
        let root = arena.alloc(
            doc_span,
            NodePayload::Document {
                children: NodeRange::EMPTY,
            },
        );
        arena.root = Some(root);
        return (arena, root);
    }

    let proj_name = parent_dir_or_default(
        ctx.file_path,
        primary_name.as_deref().unwrap_or("bazel-package"),
    );
    let role_hint = if has_binary {
        ProjectRoleHint::Application
    } else if has_test && !has_library {
        ProjectRoleHint::TestSuite
    } else {
        ProjectRoleHint::Library
    };
    let is_test = has_test && !has_binary && !has_library;

    let name_s = arena.intern_str(&proj_name);
    let eco_s = arena.intern_str("bazel");
    let ptype_s = arena.intern_str(if ctx.file_name() == "BUCK" {
        "buck2"
    } else {
        "bazel"
    });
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
    (arena, root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bazel_module_and_build_extract_deps_and_project_refs() {
        let module_src = r#"
module(
    name = "acme_monorepo",
    version = "1.2.0",
)
bazel_dep(name = "rules_rust", version = "0.54.0")
bazel_dep(name = "googletest", version = "1.14.0", dev_dependency = True)
"#;
        let (wa, wr) = BazelProjectParser
            .parse_manifest_to_uast(&ParseContext::new("MODULE.bazel", module_src))
            .expect("MODULE.bazel");
        let mut dep_names = Vec::new();
        wa.walk_preorder_pruning(wr, |id| {
            if let Some(n) = wa.get(id)
                && let NodePayload::PackageDependency { name, .. } = &n.payload
            {
                dep_names.push(wa.slice_trimmed(*name, module_src).to_owned());
            }
            true
        });
        assert_eq!(dep_names, vec!["rules_rust", "googletest"]);

        let build_src = r#"
go_binary(
    name = "orders_srv",
    srcs = ["main.go"],
    deps = [
        "//libs/auth:auth_lib",
        "@com_github_gin_gonic_gin//:gin",
    ],
)
"#;
        let (ba, br) = BazelProjectParser
            .parse_manifest_to_uast(&ParseContext::new("services/orders/BUILD.bazel", build_src))
            .expect("BUILD.bazel");
        let mut refs = Vec::new();
        let mut ext = Vec::new();
        ba.walk_preorder_pruning(br, |id| {
            if let Some(n) = ba.get(id) {
                match &n.payload {
                    NodePayload::ProjectReference { target_path, .. } => {
                        refs.push(ba.slice_trimmed(*target_path, build_src).to_owned());
                    }
                    NodePayload::PackageDependency { name, .. } => {
                        ext.push(ba.slice_trimmed(*name, build_src).to_owned());
                    }
                    _ => {}
                }
            }
            true
        });
        assert_eq!(refs, vec!["libs/auth"]);
        assert_eq!(ext, vec!["com_github_gin_gonic_gin/gin"]);
    }

    #[test]
    fn bazel_build_skips_non_buildable_load_exports_and_filegroup_only_files() {
        let non_buildable = r#"
load("@rules_pkg//pkg:mappings.bzl", "pkg_files")
package(default_visibility = ["//visibility:public"])
exports_files(["README.md", "config.json"])
filegroup(
    name = "all_assets",
    srcs = glob(["**/*"]),
)
alias(
    name = "default",
    actual = "//other:target",
)
"#;
        let (arena, root) = BazelProjectParser
            .parse_manifest_to_uast(&ParseContext::new("assets/BUILD.bazel", non_buildable))
            .expect("BUILD.bazel");
        let mut proj_count = 0usize;
        arena.walk_preorder_pruning(root, |id| {
            if let Some(n) = arena.get(id)
                && matches!(n.payload, NodePayload::ProjectDeclaration { .. })
            {
                proj_count += 1;
            }
            true
        });
        assert_eq!(
            proj_count, 0,
            "BUILD.bazel with only load/exports_files/filegroup must not emit ProjectDeclaration"
        );

        let macro_build = r#"
load("//tools/macros:service.bzl", "go_service")
go_service(
    name = "billing",
    deps = ["//libs/money:money"],
)
"#;
        let (ma, mr) = BazelProjectParser
            .parse_manifest_to_uast(&ParseContext::new("services/billing/BUILD", macro_build))
            .expect("BUILD");
        let mut macro_proj_count = 0usize;
        ma.walk_preorder_pruning(mr, |id| {
            if let Some(n) = ma.get(id)
                && matches!(n.payload, NodePayload::ProjectDeclaration { .. })
            {
                macro_proj_count += 1;
            }
            true
        });
        assert_eq!(macro_proj_count, 1, "service macro must emit ProjectDeclaration");
    }
}
