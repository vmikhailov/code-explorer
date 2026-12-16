//! Pure UAST Nx `project.json` project manifest parser (zero `std::fs`).

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser, line_span};
use ce_uast::{
    NodeId, NodePayload, NodeRange, ProjectRefKind, ProjectRoleHint, SourceSlice, TextSpan,
    UastArena,
};
use serde_json::Value;

use super::package_json::JS_PREFERRED_PARSERS;
use super::strip_jsonc;

pub const ID: ParserId = ParserId("js.nx_project");

#[derive(Debug, Default, Clone, Copy)]
pub struct NxProjectParser;

impl ProjectParser for NxProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "js"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["project.json"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        file_name.eq_ignore_ascii_case("project.json")
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["node_modules", "dist", "build", ".nx", ".turbo", "coverage"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        JS_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity((source.len() / 48).max(16));
        let doc_span = doc_span_for(source);

        let cleaned = strip_jsonc(source);
        let val: Value = serde_json::from_str(&cleaned).unwrap_or(Value::Null);
        let Some(obj) = val.as_object() else {
            let doc = arena.alloc(
                doc_span,
                NodePayload::Document {
                    children: NodeRange::EMPTY,
                },
            );
            arena.root = Some(doc);
            return Ok((arena, doc));
        };

        // Sidecar `project.json` files (e.g. `{"projectType": "application"}` alongside
        // `package.json`) carry neither a project name nor Nx source/target metadata; skip
        // emitting a duplicate project declaration for those.
        let raw_name = obj
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let has_nx_structure = raw_name.is_some()
            || obj.contains_key("sourceRoot")
            || obj.contains_key("root")
            || obj.contains_key("targets");
        if !has_nx_structure {
            let doc = arena.alloc(
                doc_span,
                NodePayload::Document {
                    children: NodeRange::EMPTY,
                },
            );
            arena.root = Some(doc);
            return Ok((arena, doc));
        }

        let proj_name = raw_name
            .map(|n| {
                if let Some(rest) = n.strip_prefix('@')
                    && let Some((_, pkg)) = rest.split_once('/')
                {
                    let trimmed = pkg.trim();
                    if !trimmed.is_empty() {
                        return trimmed;
                    }
                }
                n
            })
            .unwrap_or_else(|| dir_name_or_default(ctx.file_path, "nx-project"));

        let mut props = Vec::new();
        for key in ["projectType", "sourceRoot", "root"] {
            if let Some(v) = obj
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let ks = arena.intern_str(key);
                let vs = arena.intern_str(v);
                props.push(arena.alloc(doc_span, NodePayload::BuildProperty { key: ks, value: vs }));
            }
        }

        let mut is_docs_tag = false;
        let mut is_test_tag = false;
        if let Some(tags) = obj.get("tags").and_then(Value::as_array) {
            for tag in tags.iter().filter_map(Value::as_str) {
                let t = tag.trim();
                if t.is_empty() {
                    continue;
                }
                let tl = t.to_ascii_lowercase();
                if tl == "scope:docs" || tl == "type:docs" || tl == "docs" {
                    is_docs_tag = true;
                }
                if tl == "type:e2e" || tl == "scope:e2e" || tl.ends_with(":e2e") || tl == "type:test" {
                    is_test_tag = true;
                }
                let ks = arena.intern_str("tag");
                let vs = arena.intern_str(t);
                props.push(arena.alloc(doc_span, NodePayload::BuildProperty { key: ks, value: vs }));
            }
        }

        let nx_type = NxProjectType::from_str_ci(
            obj.get("projectType")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or(""),
        );
        let has_e2e_target_executor = obj
            .get("targets")
            .and_then(Value::as_object)
            .is_some_and(|targets| {
                let has_app_build = targets.contains_key("build")
                    || targets.contains_key("serve")
                    || targets.contains_key("start");
                let has_e2e_executor = targets.values().any(|t| {
                    t.get("executor")
                        .and_then(Value::as_str)
                        .is_some_and(|ex| {
                            let ex_low = ex.to_ascii_lowercase();
                            ex_low.contains("cypress")
                                || ex_low.contains("playwright")
                                || ex_low.contains("detox")
                                || ex_low.contains("nightwatch")
                                || ex_low.contains("webdriverio")
                        })
                });
                has_e2e_executor || (!has_app_build && targets.contains_key("e2e"))
            });
        let is_test = is_test_tag || nx_type == NxProjectType::E2e || has_e2e_target_executor;

        let role_hint = if is_test {
            ProjectRoleHint::TestSuite
        } else if is_docs_tag || nx_type == NxProjectType::Library {
            ProjectRoleHint::Library
        } else if nx_type == NxProjectType::Application {
            ProjectRoleHint::Application
        } else {
            ProjectRoleHint::Library
        };

        let mut proj_refs = Vec::new();
        if let Some(imp_deps) = obj.get("implicitDependencies").and_then(Value::as_array) {
            for dep in imp_deps.iter().filter_map(Value::as_str) {
                let target = dep.trim();
                if target.is_empty() || target.starts_with('!') {
                    continue;
                }
                let target_slice = arena.intern_str(target);
                proj_refs.push(arena.alloc(
                    doc_span,
                    NodePayload::ProjectReference {
                        target_path: target_slice,
                        alias: SourceSlice::EMPTY,
                        kind: ProjectRefKind::ProjectRef,
                    },
                ));
            }
        }

        let eco = arena.intern_str("js");
        let name_slice = arena.intern_str(proj_name);
        let pkg_slice = arena.intern_str(raw_name.unwrap_or(proj_name));
        let ptype_slice = arena.intern_str("typescript");
        let ref_range = arena.push_children(&proj_refs);
        let prop_range = arena.push_children(&props);

        let proj = arena.alloc(
            doc_span,
            NodePayload::ProjectDeclaration {
                name: name_slice,
                package_name: pkg_slice,
                ecosystem: eco,
                project_type: ptype_slice,
                role_hint,
                is_test,
                dependencies: NodeRange::EMPTY,
                project_refs: ref_range,
                properties: prop_range,
                entries: NodeRange::EMPTY,
            },
        );
        arena.set_parents(ref_range, proj);
        arena.set_parents(prop_range, proj);
        let children = arena.push_children(&[proj]);
        let doc = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, doc);
        arena.root = Some(doc);
        Ok((arena, doc))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NxProjectType {
    Application,
    Library,
    E2e,
    Other,
}

impl NxProjectType {
    fn from_str_ci(raw: &str) -> Self {
        match raw.to_ascii_lowercase().as_str() {
            "application" => Self::Application,
            "library" => Self::Library,
            "e2e" => Self::E2e,
            _ => Self::Other,
        }
    }
}

fn dir_name_or_default<'a>(file_path: &'a str, fallback: &'a str) -> &'a str {
    if let Some((parent, _)) = file_path.rsplit_once(['/', '\\']) {
        let leaf = parent.rsplit(['/', '\\']).next().unwrap_or("");
        if !leaf.is_empty() {
            return leaf;
        }
    }
    fallback
}

fn doc_span_for(source: &str) -> TextSpan {
    let mut line_count = 0usize;
    let mut first_len = 0usize;
    let mut last_len = 0usize;
    for (idx, line) in source.lines().enumerate() {
        if idx == 0 {
            first_len = line.len();
        }
        last_len = line.len();
        line_count += 1;
    }
    if line_count == 0 {
        return TextSpan::default();
    }
    let mut s = line_span(0, first_len, 0);
    s.end_byte = source.len() as u32;
    s.end_line = (line_count - 1) as u32;
    s.end_col = last_len as u32;
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nx_project_json_and_skips_thin_sidecar() {
        let app_src = r#"{"name": "web-app", "projectType": "application", "sourceRoot": "apps/web-app/src"}"#;
        let (arena, _) = NxProjectParser
            .parse_manifest_to_uast(&ParseContext::new("apps/web-app/project.json", app_src))
            .expect("nx app");
        let decl = arena.nodes.iter().find_map(|n| match &n.payload {
            NodePayload::ProjectDeclaration {
                name, role_hint, ..
            } => Some((arena.slice_trimmed(*name, app_src), *role_hint)),
            _ => None,
        });
        assert_eq!(decl, Some(("web-app", ProjectRoleHint::Application)));

        let sidecar = r#"{"projectType": "application"}"#;
        let (sa, _) = NxProjectParser
            .parse_manifest_to_uast(&ParseContext::new("packages/server/project.json", sidecar))
            .expect("nx sidecar");
        assert!(
            !sa.nodes
                .iter()
                .any(|n| matches!(n.payload, NodePayload::ProjectDeclaration { .. }))
        );

        let e2e_src = r#"{
            "name": "web-harness",
            "projectType": "application",
            "targets": {
                "e2e": { "executor": "@nx/playwright:playwright" }
            }
        }"#;
        let (ea, _) = NxProjectParser
            .parse_manifest_to_uast(&ParseContext::new("apps/web-harness/project.json", e2e_src))
            .expect("nx e2e");
        let e2e_decl = ea.nodes.iter().find_map(|n| match &n.payload {
            NodePayload::ProjectDeclaration {
                role_hint, is_test, ..
            } => Some((*role_hint, *is_test)),
            _ => None,
        });
        assert_eq!(e2e_decl, Some((ProjectRoleHint::TestSuite, true)));

        let app_with_path = r#"{"name": "portal-tests", "projectType": "application", "targets": {"build": {"executor": "@nx/vite:build"}}}"#;
        let (aa, _) = NxProjectParser
            .parse_manifest_to_uast(&ParseContext::new("apps/e2e/portal/project.json", app_with_path))
            .expect("nx app");
        let app_decl = aa.nodes.iter().find_map(|n| match &n.payload {
            NodePayload::ProjectDeclaration {
                role_hint, is_test, ..
            } => Some((*role_hint, *is_test)),
            _ => None,
        });
        assert_eq!(app_decl, Some((ProjectRoleHint::Application, false)));
    }
}
