//! Pure UAST Deno project & workspace manifest parser (`deno.json`, `deno.jsonc`) — zero `std::fs`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser, line_span};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRefKind, ProjectRoleHint, SourceSlice,
    TextSpan, UastArena,
};
use serde_json::Value;

use super::package_json::JS_PREFERRED_PARSERS;
use super::strip_jsonc;

pub const ID: ParserId = ParserId("js.deno");

#[derive(Debug, Default, Clone, Copy)]
pub struct DenoProjectParser;

impl ProjectParser for DenoProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "deno"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["deno.json", "deno.jsonc"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        matches!(
            file_name.to_ascii_lowercase().as_str(),
            "deno.json" | "deno.jsonc" | "deno.lock" | "import_map.json"
        )
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["node_modules", ".deno", "cov", "dist", "build"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        JS_PREFERRED_PARSERS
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

        let cleaned = strip_jsonc(source);
        let Ok(val) = serde_json::from_str::<Value>(&cleaned) else {
            let root = arena.alloc(
                doc_span,
                NodePayload::Document {
                    children: NodeRange::EMPTY,
                },
            );
            arena.root = Some(root);
            return Ok((arena, root));
        };
        let Some(obj) = val.as_object() else {
            let root = arena.alloc(
                doc_span,
                NodePayload::Document {
                    children: NodeRange::EMPTY,
                },
            );
            arena.root = Some(root);
            return Ok((arena, root));
        };

        let fallback = {
            let norm = ctx.file_path.replace('\\', "/");
            norm.rsplit_once('/')
                .and_then(|(d, _)| d.rsplit('/').next())
                .filter(|s| !s.is_empty() && *s != ".")
                .unwrap_or("deno-project")
                .to_owned()
        };
        let proj_name = obj
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or(fallback);

        let mut deps = Vec::new();
        if let Some(imports) = obj.get("imports").and_then(Value::as_object) {
            for (alias, target_val) in imports {
                let Some(target) = target_val.as_str() else {
                    continue;
                };
                let (pkg, ver) = parse_deno_import_spec(alias, target);
                if pkg.is_empty() {
                    continue;
                }
                let ns = arena.intern_str(&pkg);
                let vs = if ver.is_empty() {
                    SourceSlice::EMPTY
                } else {
                    arena.intern_str(&ver)
                };
                deps.push(arena.alloc(
                    doc_span,
                    NodePayload::PackageDependency {
                        name: ns,
                        version: vs,
                        scope: DependencyScope::Runtime,
                        is_workspace_inherited: false,
                    },
                ));
            }
        }

        let mut props = Vec::new();
        if let Some(ver) = obj.get("version").and_then(Value::as_str) {
            let k = arena.intern_str("version");
            let v = arena.intern_str(ver);
            props.push(arena.alloc(
                line_span(0, 0, 0),
                NodePayload::BuildProperty { key: k, value: v },
            ));
        }
        if let Some(tasks) = obj.get("tasks").and_then(Value::as_object) {
            for (tk, tv) in tasks {
                if let Some(cmd) = tv.as_str() {
                    let k = arena.intern_str(&format!("task.{tk}"));
                    let v = arena.intern_str(cmd);
                    props.push(arena.alloc(
                        doc_span,
                        NodePayload::BuildProperty { key: k, value: v },
                    ));
                }
            }
        }

        let mut ws_members = Vec::new();
        if let Some(ws) = obj.get("workspace").and_then(Value::as_array) {
            for m in ws {
                if let Some(path) = m.as_str()
                    && !path.is_empty()
                {
                    let ps = arena.intern_str(path.trim_start_matches("./"));
                    ws_members.push(arena.alloc(
                        doc_span,
                        NodePayload::ProjectReference {
                            target_path: ps,
                            alias: SourceSlice::EMPTY,
                            kind: ProjectRefKind::WorkspaceGlob,
                        },
                    ));
                }
            }
        }

        let mut doc_children = Vec::new();
        let name_s = arena.intern_str(&proj_name);
        let eco_s = arena.intern_str("deno");
        let dep_range = arena.push_children(&deps);
        let prop_range = arena.push_children(&props);

        if !ws_members.is_empty() {
            let mem_range = arena.push_children(&ws_members);
            let ws_node = arena.alloc(
                doc_span,
                NodePayload::WorkspaceDeclaration {
                    name: name_s,
                    ecosystem: eco_s,
                    members: mem_range,
                    dependencies: dep_range,
                    properties: prop_range,
                },
            );
            arena.set_parents(mem_range, ws_node);
            arena.set_parents(dep_range, ws_node);
            arena.set_parents(prop_range, ws_node);
            doc_children.push(ws_node);
        } else {
            let role_hint = if obj.contains_key("exports") {
                ProjectRoleHint::Library
            } else {
                ProjectRoleHint::Application
            };
            let ptype_s = arena.intern_str("deno");
            let proj = arena.alloc(
                doc_span,
                NodePayload::ProjectDeclaration {
                    name: name_s,
                    package_name: name_s,
                    ecosystem: eco_s,
                    project_type: ptype_s,
                    role_hint,
                    is_test: false,
                    dependencies: dep_range,
                    project_refs: NodeRange::EMPTY,
                    properties: prop_range,
                    entries: NodeRange::EMPTY,
                },
            );
            arena.set_parents(dep_range, proj);
            arena.set_parents(prop_range, proj);
            doc_children.push(proj);
        }

        let children = arena.push_children(&doc_children);
        let root = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
}

fn parse_deno_import_spec(alias: &str, target: &str) -> (String, String) {
    let trimmed = target.trim();
    for prefix in ["npm:", "jsr:"] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            // Handle scoped `@std/http@^1.0.0` vs unscoped `express@^4.18`
            let (pkg, ver) = if let Some(after_at) = rest.strip_prefix('@') {
                match after_at.find('@') {
                    Some(idx) => (&rest[..idx + 1], &after_at[idx + 1..]),
                    None => (rest, ""),
                }
            } else {
                match rest.find('@') {
                    Some(idx) => (&rest[..idx], &rest[idx + 1..]),
                    None => (rest, ""),
                }
            };
            return (pkg.trim_end_matches('/').to_owned(), ver.to_owned());
        }
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return (alias.trim_end_matches('/').to_owned(), String::new());
    }
    (String::new(), String::new())
}
