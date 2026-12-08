//! Pure-Rust UAST parser for CI/CD pipelines:
//! GitHub Actions (`.github/workflows/*.yml/yaml`), GitLab CI (`.gitlab-ci.yml`),
//! Azure Pipelines (`azure-pipelines.yml/yaml`), and CircleCI (`.circleci/config.yml`).
//!
//! Emits native [`ce_uast::UastArena`] trees (`TypeDeclaration` for workflow, `FunctionDeclaration`
//! per job, `ImportDeclaration` for `uses:` actions & `needs:` job dependencies, `CallExpression`
//! for `run:` shell commands) and graph `Job` nodes with `DependsOn` / `Calls` edges.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{
    extract_file_node, ids, ExtractedEdge, ExtractedNode, LanguageParser, ParseContext,
    ParseResult, ParsedFile, UnresolvedRef,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, NodeId, NodePayload, NodeRange,
    SourceSlice, SyntaxModifiers, TypeSyntaxKind, UastArena,
};
use serde_yaml::Value;

use crate::uast_util::LineIndex;

/// Pure-Rust UAST parser for CI/CD workflow definitions.
#[derive(Debug, Default, Clone, Copy)]
pub struct CiPipelineParser;

fn is_ci_path(rel_path: &str) -> bool {
    let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
    let fname = lower.rsplit('/').next().unwrap_or(&lower);
    if matches!(
        fname,
        ".gitlab-ci.yml" | ".gitlab-ci.yaml" | "azure-pipelines.yml" | "azure-pipelines.yaml"
    ) {
        return true;
    }
    if (lower.contains(".github/workflows/") || lower.starts_with("workflows/"))
        && (fname.ends_with(".yml") || fname.ends_with(".yaml"))
    {
        return true;
    }
    lower.ends_with(".circleci/config.yml") || lower.ends_with(".circleci/config.yaml")
}

fn extract_needs(job_val: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(needs) = job_val.get("needs") {
        match needs {
            Value::String(s) => out.push(s.clone()),
            Value::Sequence(seq) => {
                for item in seq {
                    if let Some(s) = item.as_str() {
                        out.push(s.to_owned());
                    } else if let Some(s) = item.get("job").and_then(Value::as_str) {
                        out.push(s.to_owned());
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn extract_first_command(run_block: &str) -> Option<&str> {
    for line in run_block.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        return trimmed.split_whitespace().next();
    }
    None
}

fn build_ci_uast(source: &str) -> (UastArena, NodeId) {
    let li = LineIndex::new(source);
    let mut arena = UastArena::with_capacity(64);
    let mut doc_children = Vec::new();

    if let Ok(doc) = serde_yaml::from_str::<Value>(source) {
        let wf_name = doc.get("name").and_then(Value::as_str);
        let mut job_nodes = Vec::new();

        // GitHub Actions / CircleCI: `jobs:` mapping
        if let Some(jobs) = doc.get("jobs").and_then(Value::as_mapping) {
            for (job_key, job_val) in jobs {
                let Some(job_id) = job_key.as_str() else { continue };
                let (j_slice, j_span) = li.find_slice(source, job_id, 0);
                let hint = j_span.start_byte as usize;

                let mut body_stmts = Vec::new();
                for need in extract_needs(job_val) {
                    let (n_slice, n_span) = li.find_slice(source, &need, hint);
                    doc_children.push(arena.alloc(
                        n_span,
                        NodePayload::ImportDeclaration {
                            source: n_slice,
                            alias: SourceSlice::EMPTY,
                            modifiers: ce_parsers_shared::ce_uast::SyntaxModifiers::NONE,
                            is_reexport: false,
                            is_wildcard: false,
                            specifiers: NodeRange::EMPTY,
                        },
                    ));
                }

                if let Some(steps) = job_val.get("steps").and_then(Value::as_sequence) {
                    for step in steps {
                        if let Some(uses) = step.get("uses").and_then(Value::as_str) {
                            let (u_slice, u_span) = li.find_slice(source, uses, hint);
                            doc_children.push(arena.alloc(
                                u_span,
                                NodePayload::ImportDeclaration {
                                    source: u_slice,
                                    alias: SourceSlice::EMPTY,
                                    modifiers: ce_parsers_shared::ce_uast::SyntaxModifiers::NONE,
                                    is_reexport: false,
                                    is_wildcard: false,
                                    specifiers: NodeRange::EMPTY,
                                },
                            ));
                        }
                        if let Some(run) = step.get("run").and_then(Value::as_str)
                            && let Some(cmd) = extract_first_command(run)
                        {
                            let (c_slice, c_span) = li.find_slice(source, cmd, hint);
                            body_stmts.push(arena.alloc(
                                c_span,
                                NodePayload::CallExpression {
                                    kind: CallSyntaxKind::Function,
                                    semantics: CallValueSemantics::None,
                                    callee: None,
                                    receiver: SourceSlice::EMPTY,
                                    method: c_slice,
                                    arguments: NodeRange::EMPTY,
                                },
                            ));
                        }
                    }
                }

                let body_id = if body_stmts.is_empty() {
                    None
                } else {
                    let stmts = arena.push_children(&body_stmts);
                    Some(arena.alloc(
                        j_span,
                        NodePayload::BlockStatement {
                            statements: stmts,
                            has_comment: false,
                        },
                    ))
                };

                job_nodes.push(arena.alloc(
                    j_span,
                    NodePayload::FunctionDeclaration {
                        kind: FunctionSyntaxKind::Function,
                        name: j_slice,
                        receiver_type: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::PUBLIC,
                        annotations: NodeRange::EMPTY,
                        parameters: NodeRange::EMPTY,
                        return_type: None,
                        body: body_id,
                    },
                ));
            }
        } else if let Some(map) = doc.as_mapping() {
            // GitLab CI top-level job entries (mappings containing `script:`)
            for (k, v) in map {
                let Some(job_id) = k.as_str() else { continue };
                if job_id.starts_with('.') || v.get("script").is_none() {
                    continue;
                }
                let (j_slice, j_span) = li.find_slice(source, job_id, 0);
                job_nodes.push(arena.alloc(
                    j_span,
                    NodePayload::FunctionDeclaration {
                        kind: FunctionSyntaxKind::Function,
                        name: j_slice,
                        receiver_type: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::PUBLIC,
                        annotations: NodeRange::EMPTY,
                        parameters: NodeRange::EMPTY,
                        return_type: None,
                        body: None,
                    },
                ));
            }
        }

        if let Some(wf) = wf_name {
            let (wf_slice, wf_span) = li.find_slice(source, wf, 0);
            let members = arena.push_children(&job_nodes);
            doc_children.push(arena.alloc(
                wf_span,
                NodePayload::TypeDeclaration {
                    kind: TypeSyntaxKind::Struct,
                    name: wf_slice,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations: NodeRange::EMPTY,
                    base_types: NodeRange::EMPTY,
                    members,
                },
            ));
        } else {
            doc_children.extend(job_nodes);
        }
    }

    let range = arena.push_children(&doc_children);
    let root = arena.alloc(li.full_span(), NodePayload::Document { children: range });
    (arena, root)
}

impl LanguageParser for CiPipelineParser {
    #[inline]
    fn name(&self) -> &'static str {
        "ci"
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &[]
    }

    #[inline]
    fn filenames(&self) -> &'static [&'static str] {
        &[
            ".gitlab-ci.yml",
            ".gitlab-ci.yaml",
            "azure-pipelines.yml",
            "azure-pipelines.yaml",
        ]
    }

    #[inline]
    fn has_path_matcher(&self) -> bool {
        true
    }

    fn matches_path(&self, rel_path: &str) -> bool {
        is_ci_path(rel_path)
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> Option<(UastArena, NodeId)> {
        Some(build_ci_uast(ctx.source))
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let file_id = ctx.file_id();
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let Ok(doc) = serde_yaml::from_str::<Value>(ctx.source) else {
            return Ok(pf);
        };

        let mut job_ids: Vec<(String, String)> = Vec::new();
        if let Some(jobs) = doc.get("jobs").and_then(Value::as_mapping) {
            for (job_key, job_val) in jobs {
                let Some(job_name) = job_key.as_str() else { continue };
                let jid = ids::symbol_id(ctx.file_path, NodeKind::Pipeline, job_name);
                let mut node = ExtractedNode::new(&jid, NodeKind::Pipeline, job_name)
                    .with_file_path(ctx.file_path)
                    .with_language("ci")
                    .with_prop("ci_kind", "github_actions_job");
                if let Some(runs_on) = job_val.get("runs-on").and_then(Value::as_str) {
                    node = node.with_prop("runs_on", runs_on);
                }
                pf.add_node(node);
                pf.add_edge(ExtractedEdge::new(&file_id, &jid, RelationshipKind::Contains));

                if let Some(steps) = job_val.get("steps").and_then(Value::as_sequence) {
                    for step in steps {
                        if let Some(uses) = step.get("uses").and_then(Value::as_str) {
                            pf.add_unresolved(UnresolvedRef::new(
                                &jid,
                                uses,
                                RelationshipKind::DependsOn,
                            ));
                        }
                    }
                }
                job_ids.push((job_name.to_owned(), jid));
            }
            // Wire `needs:` between jobs in the same workflow
            for (job_key, job_val) in jobs {
                let Some(job_name) = job_key.as_str() else { continue };
                let Some((_, from_id)) = job_ids.iter().find(|(n, _)| n == job_name) else {
                    continue;
                };
                for need in extract_needs(job_val) {
                    if let Some((_, to_id)) = job_ids.iter().find(|(n, _)| n == &need) {
                        pf.add_edge(ExtractedEdge::new(from_id, to_id, RelationshipKind::DependsOn));
                    }
                }
            }
        } else if let Some(map) = doc.as_mapping() {
            for (k, v) in map {
                let Some(job_name) = k.as_str() else { continue };
                if job_name.starts_with('.') || v.get("script").is_none() {
                    continue;
                }
                let jid = ids::symbol_id(ctx.file_path, NodeKind::Pipeline, job_name);
                pf.add_node(
                    ExtractedNode::new(&jid, NodeKind::Pipeline, job_name)
                        .with_file_path(ctx.file_path)
                        .with_language("ci")
                        .with_prop("ci_kind", "gitlab_ci_job"),
                );
                pf.add_edge(ExtractedEdge::new(&file_id, &jid, RelationshipKind::Contains));
            }
        }

        Ok(pf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ce_uast::SyntaxKind;

    #[test]
    fn github_actions_emits_uast_and_job_deps() {
        let src = r#"name: CI
on: [push]
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: cargo test --workspace
  release:
    needs: [build]
    runs-on: ubuntu-latest
    steps:
      - run: cargo build --release
"#;
        let ctx = ParseContext::new(".github/workflows/ci.yml", src);
        let parser = CiPipelineParser;
        assert!(parser.matches_path(".github/workflows/ci.yml"));

        let (arena, root) = parser.parse_to_uast(&ctx).expect("CI UAST");
        assert_eq!(arena.get(root).expect("root").syntax_kind(), SyntaxKind::Document);
        assert!(arena.nodes.iter().any(|n| matches!(
            n.payload,
            NodePayload::FunctionDeclaration { name, .. } if name.as_str(src) == "build"
        )));
        assert!(arena.nodes.iter().any(|n| matches!(
            n.payload,
            NodePayload::ImportDeclaration { source: s, .. } if s.as_str(src) == "actions/checkout@v4"
        )));

        let pf = parser.parse(&ctx).expect("CI parse");
        assert_eq!(pf.nodes.iter().filter(|n| n.kind == NodeKind::Pipeline).count(), 2);
        assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::DependsOn));
    }
}
