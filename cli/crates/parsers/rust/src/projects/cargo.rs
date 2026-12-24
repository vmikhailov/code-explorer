//! Pure UAST Cargo manifest parser (`Cargo.toml` — both workspace and package manifests).
//!
//! Zero `std::fs`: parses only `ctx.source` into `WorkspaceDeclaration`,
//! `PropertySheetDeclaration` (for `[workspace.dependencies]` / `[workspace.package]` inheritance),
//! and/or `ProjectDeclaration` + `PackageDependency` + `ProjectReference` + `BuildProperty`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRefKind, ProjectRoleHint,
    PropertySheetKind, SourceSlice, TextSpan, UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("rust.cargo");

pub const RUST_PREFERRED_PARSERS: &[ParserId] = &[
    files::rust::ID,
    ce_parser_common::toml::ID,
    ce_parser_common::json::ID,
    ce_parser_common::yaml::ID,
    ce_parser_common::sql::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct CargoTomlParser;

impl ProjectParser for CargoTomlParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "rust"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["Cargo.toml"]
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["target", ".git"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        RUST_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let dspan = TextSpan {
            start_byte: 0,
            end_byte: source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: source.lines().count().saturating_sub(1) as u32,
            end_col: 0,
        };
        let mut arena = UastArena::with_capacity((source.len() / 32).max(32));
        let Ok(val) = source.parse::<toml::Value>() else {
            let doc = arena.alloc(
                dspan,
                NodePayload::Document {
                    children: NodeRange::EMPTY,
                },
            );
            arena.root = Some(doc);
            return Ok((arena, doc));
        };

        let eco = arena.intern_str("rust");
        let mut root_children = Vec::new();

        // 1. `[workspace]` section (workspace root / virtual manifest or mixed root)
        if let Some(ws) = val.get("workspace").and_then(|v| v.as_table()) {
            let mut members = Vec::new();
            if let Some(arr) = ws.get("members").and_then(|v| v.as_array()) {
                for m in arr.iter().filter_map(|v| v.as_str()) {
                    let norm = normalize_cargo_member_path(m);
                    if norm.is_empty() {
                        continue;
                    }
                    let kind = if norm.contains('*') || norm.contains('?') {
                        ProjectRefKind::WorkspaceGlob
                    } else {
                        ProjectRefKind::SolutionMember
                    };
                    let target = arena.intern_str(&norm);
                    members.push(arena.alloc(
                        dspan,
                        NodePayload::ProjectReference {
                            target_path: target,
                            alias: SourceSlice::EMPTY,
                            kind,
                        },
                    ));
                }
            }
            if let Some(arr) = ws.get("exclude").and_then(|v| v.as_array()) {
                for ex in arr.iter().filter_map(|v| v.as_str()) {
                    let norm = normalize_cargo_member_path(ex);
                    if norm.is_empty() {
                        continue;
                    }
                    let target = arena.intern_str(&norm);
                    members.push(arena.alloc(
                        dspan,
                        NodePayload::ProjectReference {
                            target_path: target,
                            alias: SourceSlice::EMPTY,
                            kind: ProjectRefKind::ExcludeGlob,
                        },
                    ));
                }
            }

            let mut ws_deps = Vec::new();
            if let Some(dep_tbl) = ws.get("dependencies").and_then(|v| v.as_table()) {
                collect_cargo_deps(
                    dep_tbl,
                    DependencyScope::Runtime,
                    dspan,
                    &mut arena,
                    &mut ws_deps,
                    &mut Vec::new(),
                    &mut false,
                    &mut false,
                );
            }

            let mut ws_props = Vec::new();
            if let Some(pkg_tbl) = ws.get("package").and_then(|v| v.as_table()) {
                for key in ["version", "edition", "rust-version", "license"] {
                    if let Some(s) = pkg_tbl.get(key).and_then(|v| v.as_str()) {
                        let k = arena.intern_str(key);
                        let v = arena.intern_str(s);
                        ws_props.push(arena.alloc(
                            dspan,
                            NodePayload::BuildProperty { key: k, value: v },
                        ));
                    }
                }
            }

            let ws_name = ctx
                .project_name
                .unwrap_or_else(|| dir_name_from_path(ctx.file_path));
            let name_slice = arena.intern_str(ws_name);
            let member_range = arena.push_children(&members);
            let dep_range = arena.push_children(&ws_deps);
            let prop_range = arena.push_children(&ws_props);

            let ws_id = arena.alloc(
                dspan,
                NodePayload::WorkspaceDeclaration {
                    name: name_slice,
                    ecosystem: eco,
                    members: member_range,
                    dependencies: dep_range,
                    properties: prop_range,
                },
            );
            arena.set_parents(member_range, ws_id);
            arena.set_parents(dep_range, ws_id);
            arena.set_parents(prop_range, ws_id);
            root_children.push(ws_id);

            // Emit a PropertySheetDeclaration so `ce_semantics::project_resolver` automatically
            // propagates `[workspace.dependencies]` versions and `[workspace.package]` props to
            // member crates without re-reading Cargo.toml.
            if !ws_deps.is_empty() || !ws_props.is_empty() {
                let mut sheet_deps = Vec::new();
                if let Some(dep_tbl) = ws.get("dependencies").and_then(|v| v.as_table()) {
                    collect_cargo_deps(
                        dep_tbl,
                        DependencyScope::Runtime,
                        dspan,
                        &mut arena,
                        &mut sheet_deps,
                        &mut Vec::new(),
                        &mut false,
                        &mut false,
                    );
                }
                let mut sheet_props = Vec::new();
                if let Some(pkg_tbl) = ws.get("package").and_then(|v| v.as_table()) {
                    for key in ["version", "edition", "rust-version", "license"] {
                        if let Some(s) = pkg_tbl.get(key).and_then(|v| v.as_str()) {
                            let k = arena.intern_str(key);
                            let v = arena.intern_str(s);
                            sheet_props.push(arena.alloc(
                                dspan,
                                NodePayload::BuildProperty { key: k, value: v },
                            ));
                        }
                    }
                }
                let sdep_range = arena.push_children(&sheet_deps);
                let sprop_range = arena.push_children(&sheet_props);
                let sheet_id = arena.alloc(
                    dspan,
                    NodePayload::PropertySheetDeclaration {
                        ecosystem: eco,
                        kind: PropertySheetKind::PackageVersions,
                        extends: SourceSlice::EMPTY,
                        dependencies: sdep_range,
                        properties: sprop_range,
                    },
                );
                arena.set_parents(sdep_range, sheet_id);
                arena.set_parents(sprop_range, sheet_id);
                root_children.push(sheet_id);
            }
        }

        // 2. `[package]` section (concrete Rust crate)
        if let Some(pkg) = val.get("package").and_then(|v| v.as_table()) {
            let pkg_name = pkg
                .get("name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| dir_name_from_path(ctx.file_path));

            let mut props = Vec::new();
            for key in ["version", "edition", "rust-version", "license"] {
                if let Some(s) = pkg.get(key).and_then(|v| v.as_str()) {
                    let k = arena.intern_str(key);
                    let v = arena.intern_str(s);
                    props.push(arena.alloc(
                        dspan,
                        NodePayload::BuildProperty { key: k, value: v },
                    ));
                }
            }

            let mut deps = Vec::new();
            let mut proj_refs = Vec::new();
            let mut has_web_dep = false;
            let mut has_cli_dep = false;

            for (section, scope) in [
                ("dependencies", DependencyScope::Runtime),
                ("dev-dependencies", DependencyScope::Dev),
                ("build-dependencies", DependencyScope::Build),
            ] {
                if let Some(tbl) = val.get(section).and_then(|v| v.as_table()) {
                    collect_cargo_deps(
                        tbl,
                        scope,
                        dspan,
                        &mut arena,
                        &mut deps,
                        &mut proj_refs,
                        &mut has_web_dep,
                        &mut has_cli_dep,
                    );
                }
            }

            let has_bin = val.get("bin").is_some();
            let role_hint = if has_web_dep && has_bin {
                ProjectRoleHint::Service
            } else if has_web_dep {
                ProjectRoleHint::Unknown
            } else if has_bin || has_cli_dep {
                ProjectRoleHint::Cli
            } else {
                ProjectRoleHint::Library
            };

            let name_slice = arena.intern_str(pkg_name);
            let pkg_slice = arena.intern_str(pkg_name);
            let ptype = arena.intern_str("rust");
            let dep_range = arena.push_children(&deps);
            let ref_range = arena.push_children(&proj_refs);
            let prop_range = arena.push_children(&props);

            let proj_id = arena.alloc(
                dspan,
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
            arena.set_parents(dep_range, proj_id);
            arena.set_parents(ref_range, proj_id);
            arena.set_parents(prop_range, proj_id);
            root_children.push(proj_id);
        }

        let children = arena.push_children(&root_children);
        let doc = arena.alloc(dspan, NodePayload::Document { children });
        arena.set_parents(children, doc);
        arena.root = Some(doc);
        Ok((arena, doc))
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_cargo_deps(
    table: &toml::map::Map<String, toml::Value>,
    scope: DependencyScope,
    span: TextSpan,
    arena: &mut UastArena,
    deps: &mut Vec<NodeId>,
    proj_refs: &mut Vec<NodeId>,
    has_web_dep: &mut bool,
    has_cli_dep: &mut bool,
) {
    for (dep_name, dep_val) in table {
        let is_optional = dep_val
            .get("optional")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if scope == DependencyScope::Runtime && !is_optional {
            let low = dep_name.to_ascii_lowercase();
            if matches!(
                low.as_str(),
                "axum" | "actix-web" | "rocket" | "tonic" | "warp" | "poem" | "salvo" | "tide"
            ) {
                *has_web_dep = true;
            } else if matches!(low.as_str(), "clap" | "structopt" | "argh") {
                *has_cli_dep = true;
            }
        }

        if scope != DependencyScope::Dev
            && let Some(path_str) = dep_val.get("path").and_then(|v| v.as_str())
        {
            let target = arena.intern_str(path_str);
            let alias = arena.intern_str(dep_name);
            proj_refs.push(arena.alloc(
                span,
                NodePayload::ProjectReference {
                    target_path: target,
                    alias,
                    kind: ProjectRefKind::ProjectRef,
                },
            ));
            continue;
        }

        let is_ws = dep_val
            .get("workspace")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let version_str = dep_val
            .as_str()
            .or_else(|| dep_val.get("version").and_then(|v| v.as_str()));
        let effective_scope = if is_optional && scope == DependencyScope::Runtime {
            DependencyScope::Optional
        } else {
            scope
        };

        let name_slice = arena.intern_str(dep_name);
        let ver_slice = version_str
            .map(|v| arena.intern_str(v))
            .unwrap_or(SourceSlice::EMPTY);

        deps.push(arena.alloc(
            span,
            NodePayload::PackageDependency {
                name: name_slice,
                version: ver_slice,
                scope: effective_scope,
                is_workspace_inherited: is_ws,
            },
        ));
    }
}

fn normalize_cargo_member_path(raw: &str) -> String {
    let slash = raw.trim().replace('\\', "/");
    let mut s = slash.as_str();
    while let Some(rest) = s.strip_prefix("./") {
        s = rest;
    }
    s = s.trim_start_matches('/').trim_end_matches('/');
    if s == "." {
        String::new()
    } else {
        s.to_owned()
    }
}

fn dir_name_from_path(rel_path: &str) -> &str {
    let norm = rel_path.trim_end_matches(['/', '\\']);
    match norm.rsplit_once(['/', '\\']) {
        Some((dir, _)) => dir.rsplit(['/', '\\']).next().unwrap_or("rust-crate"),
        None => "rust-crate",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cargo_workspace_members_strip_leading_dot_slash_and_trailing_slash() {
        let src = r#"
[workspace]
members = ["./crates/*", "apps/api/", "."]
exclude = ["./crates/fixture/"]
"#;
        let (arena, doc) = CargoTomlParser
            .parse_manifest_to_uast(&ParseContext::new("Cargo.toml", src))
            .expect("Cargo.toml parses");
        let mut refs = Vec::new();
        arena.walk_preorder_pruning(doc, |id| {
            if let Some(n) = arena.get(id)
                && let NodePayload::ProjectReference {
                    target_path, kind, ..
                } = &n.payload
            {
                refs.push((arena.slice_trimmed(*target_path, src).to_owned(), *kind));
            }
            true
        });
        assert_eq!(
            refs,
            vec![
                ("crates/*".to_owned(), ProjectRefKind::WorkspaceGlob),
                ("apps/api".to_owned(), ProjectRefKind::SolutionMember),
                ("crates/fixture".to_owned(), ProjectRefKind::ExcludeGlob),
            ]
        );
    }
}
