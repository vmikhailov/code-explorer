//! Pure UAST Meson build manifest parser (`meson.build`) — zero `std::fs`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser, line_span};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRefKind, ProjectRoleHint, SourceSlice,
    TextSpan, UastArena,
};

use super::cmake::CPP_PREFERRED_PARSERS;

pub const ID: ParserId = ParserId("cpp.meson");

#[derive(Debug, Default, Clone, Copy)]
pub struct MesonProjectParser;

impl ProjectParser for MesonProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "meson"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["meson.build"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        matches!(
            file_name.to_ascii_lowercase().as_str(),
            "meson.build" | "meson_options.txt" | "meson.options"
        )
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["builddir", "build", "subprojects", ".cache"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        CPP_PREFERRED_PARSERS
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

        let mut project_name: Option<String> = None;
        let mut has_exec = false;
        let mut has_lib = false;
        let mut has_test = false;
        let mut deps = Vec::new();
        let mut proj_refs = Vec::new();
        let mut props = Vec::new();
        let mut seen_deps = Vec::new();
        let mut seen_refs = Vec::new();

        for (idx, raw_line) in source.lines().enumerate() {
            let line = raw_line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let span = line_span(0, 0, idx as u32);

            if let Some(args) = call_args_after(line, "project") {
                if project_name.is_none()
                    && let Some(first) = first_quoted(args)
                {
                    project_name = Some(first);
                }
                if let Some(ver) = kw_quoted(args, "version") {
                    let k = arena.intern_str("version");
                    let v = arena.intern_str(&ver);
                    props.push(arena.alloc(span, NodePayload::BuildProperty { key: k, value: v }));
                }
            }
            if let Some(args) = call_args_after(line, "dependency")
                && let Some(dname) = first_quoted(args)
                && !seen_deps.iter().any(|d| d == &dname)
            {
                seen_deps.push(dname.clone());
                let ver = kw_quoted(args, "version").unwrap_or_default();
                let ns = arena.intern_str(&dname);
                let vs = if ver.is_empty() {
                    SourceSlice::EMPTY
                } else {
                    arena.intern_str(&ver)
                };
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
            if let Some(args) = call_args_after(line, "subdir")
                && let Some(sub) = first_quoted(args)
                && !seen_refs.iter().any(|r| r == &sub)
            {
                seen_refs.push(sub.clone());
                let ps = arena.intern_str(&sub);
                proj_refs.push(arena.alloc(
                    span,
                    NodePayload::ProjectReference {
                        target_path: ps,
                        alias: SourceSlice::EMPTY,
                        kind: ProjectRefKind::ProjectRef,
                    },
                ));
            }
            if call_args_after(line, "executable").is_some() {
                has_exec = true;
            }
            if call_args_after(line, "library").is_some()
                || call_args_after(line, "shared_library").is_some()
                || call_args_after(line, "static_library").is_some()
                || call_args_after(line, "both_libraries").is_some()
            {
                has_lib = true;
            }
            if call_args_after(line, "test").is_some() {
                has_test = true;
            }
        }

        // Skip sub-directory `meson.build` files that neither declare `project(...)` nor have targets/deps
        if project_name.is_none() && deps.is_empty() && proj_refs.is_empty() && !has_exec && !has_lib
        {
            let root = arena.alloc(
                doc_span,
                NodePayload::Document {
                    children: NodeRange::EMPTY,
                },
            );
            arena.root = Some(root);
            return Ok((arena, root));
        }

        let name = project_name.unwrap_or_else(|| {
            let norm = ctx.file_path.replace('\\', "/");
            norm.rsplit_once('/')
                .and_then(|(d, _)| d.rsplit('/').next())
                .filter(|s| !s.is_empty() && *s != ".")
                .unwrap_or("meson-project")
                .to_owned()
        });
        let is_test = has_test && !has_exec && !has_lib;
        let role_hint = if has_exec {
            ProjectRoleHint::Application
        } else if is_test {
            ProjectRoleHint::TestSuite
        } else {
            ProjectRoleHint::Library
        };

        let name_s = arena.intern_str(&name);
        let eco_s = arena.intern_str("meson");
        let ptype_s = arena.intern_str("meson");
        let dep_range = arena.push_children(&deps);
        let ref_range = arena.push_children(&proj_refs);
        let prop_range = arena.push_children(&props);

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
                properties: prop_range,
                entries: NodeRange::EMPTY,
            },
        );
        arena.set_parents(dep_range, proj);
        arena.set_parents(ref_range, proj);
        arena.set_parents(prop_range, proj);

        let children = arena.push_children(&[proj]);
        let root = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
}

fn call_args_after<'a>(line: &'a str, fn_name: &str) -> Option<&'a str> {
    let needle = format!("{fn_name}(");
    let pos = line.find(&needle)?;
    if pos > 0 {
        let prev = line.as_bytes()[pos - 1];
        if prev.is_ascii_alphanumeric() || prev == b'_' {
            return None;
        }
    }
    Some(&line[pos + needle.len()..])
}

fn first_quoted(s: &str) -> Option<String> {
    for (idx, ch) in s.char_indices() {
        if ch == '\'' || ch == '"' {
            let rest = &s[idx + 1..];
            let end = rest.find(ch)?;
            let val = rest[..end].trim();
            return (!val.is_empty()).then(|| val.to_owned());
        }
    }
    None
}

fn kw_quoted(s: &str, key: &str) -> Option<String> {
    let needle = format!("{key}:");
    let pos = s.find(&needle)?;
    first_quoted(&s[pos + needle.len()..])
}
