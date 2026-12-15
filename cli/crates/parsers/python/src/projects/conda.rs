//! Pure UAST Conda environment manifest parser (`environment.yml`, `environment.yaml`) — zero `std::fs`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRoleHint, SourceSlice, TextSpan,
    UastArena,
};
use serde_yaml::Value;

use super::pyproject::PYTHON_PREFERRED_PARSERS;

pub const ID: ParserId = ParserId("python.conda");

#[derive(Debug, Default, Clone, Copy)]
pub struct CondaProjectParser;

impl ProjectParser for CondaProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "python"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["environment.yml", "environment.yaml"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        matches!(
            file_name.to_ascii_lowercase().as_str(),
            "environment.yml" | "environment.yaml" | ".condarc"
        )
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["__pycache__", ".venv", "venv", ".conda", "dist", "build"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        PYTHON_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity(32);
        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: source.lines().count().saturating_sub(1) as u32,
            end_col: 0,
        };

        let Ok(doc) = serde_yaml::from_str::<Value>(source) else {
            let root = arena.alloc(
                doc_span,
                NodePayload::Document {
                    children: NodeRange::EMPTY,
                },
            );
            arena.root = Some(root);
            return Ok((arena, root));
        };

        // Guard against non-Conda `environment.yml` files: require `dependencies` sequence.
        let Some(dep_seq) = doc.get("dependencies").and_then(Value::as_sequence) else {
            let root = arena.alloc(
                doc_span,
                NodePayload::Document {
                    children: NodeRange::EMPTY,
                },
            );
            arena.root = Some(root);
            return Ok((arena, root));
        };

        let name = doc
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                let norm = ctx.file_path.replace('\\', "/");
                norm.rsplit_once('/')
                    .and_then(|(d, _)| d.rsplit('/').next())
                    .filter(|s| !s.is_empty() && *s != ".")
                    .unwrap_or("conda-env")
                    .to_owned()
            });

        let mut deps = Vec::new();
        for item in dep_seq {
            if let Some(spec) = item.as_str() {
                push_conda_spec(spec, doc_span, &mut arena, &mut deps);
            } else if let Some(pip_list) = item.get("pip").and_then(Value::as_sequence) {
                for p in pip_list {
                    if let Some(spec) = p.as_str() {
                        push_conda_spec(spec, doc_span, &mut arena, &mut deps);
                    }
                }
            }
        }

        let name_s = arena.intern_str(&name);
        let eco_s = arena.intern_str("python");
        let ptype_s = arena.intern_str("conda");
        let dep_range = arena.push_children(&deps);
        let proj = arena.alloc(
            doc_span,
            NodePayload::ProjectDeclaration {
                name: name_s,
                package_name: name_s,
                ecosystem: eco_s,
                project_type: ptype_s,
                role_hint: ProjectRoleHint::Library,
                is_test: false,
                dependencies: dep_range,
                project_refs: NodeRange::EMPTY,
                properties: NodeRange::EMPTY,
                entries: NodeRange::EMPTY,
            },
        );
        arena.set_parents(dep_range, proj);

        let children = arena.push_children(&[proj]);
        let root = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
}

fn push_conda_spec(
    raw: &str,
    span: TextSpan,
    arena: &mut UastArena,
    deps: &mut Vec<NodeId>,
) {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('-') {
        return;
    }
    // Strip channel prefix (`conda-forge::numpy=1.26`)
    let no_chan = trimmed.rsplit("::").next().unwrap_or(trimmed);
    let split_idx = no_chan
        .find(['=', '>', '<', '!', '~', '[', ' '])
        .unwrap_or(no_chan.len());
    let pkg = no_chan[..split_idx].trim();
    let ver = no_chan[split_idx..].trim();
    if pkg.is_empty() {
        return;
    }
    let ns = arena.intern_str(pkg);
    let vs = if ver.is_empty() {
        SourceSlice::EMPTY
    } else {
        arena.intern_str(ver)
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
