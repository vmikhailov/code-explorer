//! Pure UAST Composer project manifest parser (`composer.json`).
//!
//! Zero `std::fs`: parses only `ctx.source` into `ProjectDeclaration` + `PackageDependency`
//! + `BuildProperty`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRoleHint, TextSpan, UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("php.composer");

pub const PHP_PREFERRED_PARSERS: &[ParserId] = &[
    files::blade::ID,
    files::php::ID,
    files::twig::ID,
    ce_parser_common::json::ID,
    ce_parser_common::xml::ID,
    ce_parser_common::yaml::ID,
    ce_parser_common::sql::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct ComposerParser;

impl ProjectParser for ComposerParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "composer"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["composer.json"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        low == "composer.lock"
            || low.starts_with(".env")
            || low.starts_with("phpunit.xml")
            || low.starts_with("phpstan.neon")
            || low == "psalm.xml"
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["vendor", "node_modules", "storage", "bootstrap/cache", "var/cache"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        PHP_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: source.lines().count().saturating_sub(1) as u32,
            end_col: 0,
        };

        let mut deps = Vec::new();
        let mut props = Vec::new();
        let mut pkg_name_opt: Option<String> = None;
        let mut comp_type_opt: Option<String> = None;
        let mut is_web_framework = false;
        let mut has_bin = false;

        if let Ok(val) = serde_json::from_str::<serde_json::Value>(source) {
            if let Some(n) = val.get("name").and_then(|v| v.as_str()).map(str::trim)
                && !n.is_empty()
            {
                pkg_name_opt = Some(n.to_owned());
            }
            if let Some(t) = val.get("type").and_then(|v| v.as_str()).map(str::trim)
                && !t.is_empty()
            {
                comp_type_opt = Some(t.to_owned());
                let k = arena.intern_str("type");
                let v = arena.intern_str(t);
                props.push(arena.alloc(doc_span, NodePayload::BuildProperty { key: k, value: v }));
            }
            if let Some(ver) = val.get("version").and_then(|v| v.as_str()).map(str::trim)
                && !ver.is_empty()
            {
                let k = arena.intern_str("version");
                let v = arena.intern_str(ver);
                props.push(arena.alloc(doc_span, NodePayload::BuildProperty { key: k, value: v }));
            }
            if val
                .get("bin")
                .and_then(|v| v.as_array())
                .is_some_and(|a| !a.is_empty())
            {
                has_bin = true;
            }

            for (section, scope) in [
                ("require", DependencyScope::Runtime),
                ("require-dev", DependencyScope::Dev),
            ] {
                if let Some(obj) = val.get(section).and_then(|v| v.as_object()) {
                    for (dep_name, dep_ver) in obj {
                        let ver_str = dep_ver.as_str().unwrap_or("");
                        if dep_name == "php" {
                            let k = arena.intern_str("php");
                            let v = arena.intern_str(ver_str);
                            props.push(arena.alloc(
                                doc_span,
                                NodePayload::BuildProperty { key: k, value: v },
                            ));
                            continue;
                        }
                        if dep_name.starts_with("ext-") || dep_name.starts_with("lib-") {
                            continue;
                        }
                        let low = dep_name.to_ascii_lowercase();
                        if scope == DependencyScope::Runtime
                            && (low.starts_with("laravel/")
                                || low == "symfony/symfony"
                                || low.starts_with("symfony/framework-bundle")
                                || low.starts_with("slim/")
                                || low.starts_with("cakephp/")
                                || low.starts_with("yiisoft/")
                                || low.starts_with("laminas/")
                                || low.contains("wordpress"))
                        {
                            is_web_framework = true;
                        }
                        let n_slice = arena.intern_str(dep_name);
                        let v_slice = arena.intern_str(ver_str);
                        deps.push(arena.alloc(
                            doc_span,
                            NodePayload::PackageDependency {
                                name: n_slice,
                                version: v_slice,
                                scope,
                                is_workspace_inherited: false,
                            },
                        ));
                    }
                }
            }
        }

        let fallback_name = parent_dir_basename(ctx.file_path).unwrap_or("php-app");
        let full_pkg = pkg_name_opt.as_deref().unwrap_or(fallback_name);
        let short_name = full_pkg.rsplit('/').next().unwrap_or(full_pkg);
        let is_test = false;
        let is_explicit_lib_type = comp_type_opt.as_deref().is_some_and(|t| {
            matches!(
                t,
                "library"
                    | "symfony-bundle"
                    | "symfony-bridge"
                    | "drupal-module"
                    | "wordpress-plugin"
                    | "composer-plugin"
                    | "metapackage"
            )
        });
        let role_hint = if is_explicit_lib_type {
            ProjectRoleHint::Library
        } else if is_web_framework {
            ProjectRoleHint::Service
        } else if comp_type_opt.as_deref() == Some("project") {
            ProjectRoleHint::Application
        } else if has_bin {
            ProjectRoleHint::Cli
        } else {
            ProjectRoleHint::Library
        };

        let eco = arena.intern_str("composer");
        let ptype = arena.intern_str("composer");
        let name_slice = arena.intern_str(short_name);
        let pkg_slice = arena.intern_str(full_pkg);
        let dep_range = arena.push_children(&deps);
        let prop_range = arena.push_children(&props);

        let proj = arena.alloc(
            doc_span,
            NodePayload::ProjectDeclaration {
                name: name_slice,
                package_name: pkg_slice,
                ecosystem: eco,
                project_type: ptype,
                role_hint,
                is_test,
                dependencies: dep_range,
                project_refs: NodeRange::EMPTY,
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

fn parent_dir_basename(rel_path: &str) -> Option<&str> {
    let norm = rel_path.trim_end_matches(['/', '\\']);
    let (dir, _) = norm.rsplit_once(['/', '\\'])?;
    let base = dir.rsplit(['/', '\\']).next().unwrap_or(dir);
    (!base.is_empty()).then_some(base)
}
