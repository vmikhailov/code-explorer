//! Pure UAST parser for CI/CD pipelines:
//! GitHub Actions (`.github/workflows/*.yml/yaml`), GitLab CI (`.gitlab-ci.yml`),
//! Azure Pipelines (`azure-pipelines.yml/yaml`), CircleCI (`.circleci/config.yml`),
//! and Google Cloud Build (`cloudbuild*.yml/yaml`).

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, NodeId, NodePayload, NodeRange,
    SourceSlice, SyntaxModifiers, TypeSyntaxKind, UastArena,
};
use serde_yaml::Value;

use crate::uast_util::{LineIndex, make_tag_ann};

pub const ID: ParserId = ParserId("ci_pipeline");

/// Pure-Rust UAST parser for CI/CD workflow definitions.
#[derive(Debug, Default, Clone, Copy)]
pub struct CiPipelineParser;

impl FileParser for CiPipelineParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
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
            "cloudbuild.yml",
            "cloudbuild.yaml",
        ]
    }

    fn matches_path(&self, rel_path: &str) -> bool {
        is_ci_path(rel_path)
    }

    #[inline]
    fn extraction_policy(
        &self,
        _ctx: &ce_parser_sdk::ExtractionContext<'_>,
    ) -> ce_parser_sdk::ExtractionPolicy {
        ce_parser_sdk::ExtractionPolicy::INFRA_DECLARATIVE
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(build_ci_uast(ctx.source))
    }
}

fn is_ci_path(rel_path: &str) -> bool {
    let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
    let fname = lower.rsplit('/').next().unwrap_or(&lower);
    if matches!(
        fname,
        ".gitlab-ci.yml"
            | ".gitlab-ci.yaml"
            | "azure-pipelines.yml"
            | "azure-pipelines.yaml"
            | "cloudbuild.yml"
            | "cloudbuild.yaml"
    ) {
        return true;
    }
    if fname.starts_with("cloudbuild")
        && (fname.ends_with(".yml") || fname.ends_with(".yaml"))
    {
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

        if let Some(jobs) = doc.get("jobs").and_then(Value::as_mapping) {
            for (job_key, job_val) in jobs {
                let Some(job_id) = job_key.as_str() else {
                    continue;
                };
                let (j_slice, j_span) = li.find_slice(source, job_id, 0);
                let hint = j_span.start_byte as usize;

                let runs_on = job_val
                    .get("runs-on")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let mut anns = vec![make_tag_ann(
                    &mut arena,
                    j_span,
                    "ci:job",
                    &["github_actions_job", runs_on],
                )];
                let mut body_stmts = Vec::new();

                for need in extract_needs(job_val) {
                    let (n_slice, n_span) = li.find_slice(source, &need, hint);
                    anns.push(make_tag_ann(&mut arena, n_span, "ci:needs", &[&need]));
                    doc_children.push(arena.alloc(
                        n_span,
                        NodePayload::ImportDeclaration {
                            source: n_slice,
                            alias: SourceSlice::EMPTY,
                            modifiers: SyntaxModifiers::NONE,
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
                            anns.push(make_tag_ann(&mut arena, u_span, "ci:uses", &[uses]));
                            doc_children.push(arena.alloc(
                                u_span,
                                NodePayload::ImportDeclaration {
                                    source: u_slice,
                                    alias: SourceSlice::EMPTY,
                                    modifiers: SyntaxModifiers::NONE,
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
                    let blk = arena.alloc(
                        j_span,
                        NodePayload::BlockStatement {
                            statements: stmts,
                            has_comment: false,
                        },
                    );
                    arena.set_parents(stmts, blk);
                    Some(blk)
                };

                let annotations = arena.push_children(&anns);
                let fid = arena.alloc(
                    j_span,
                    NodePayload::FunctionDeclaration {
                        kind: FunctionSyntaxKind::Function,
                        name: j_slice,
                        receiver_type: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::PUBLIC,
                        annotations,
                        parameters: NodeRange::EMPTY,
                        return_type: None,
                        body: body_id,
                    },
                );
                arena.set_parents(annotations, fid);
                if let Some(b) = body_id {
                    arena.set_parent(b, fid);
                }
                job_nodes.push(fid);
            }
        } else if let Some(steps) = doc.get("steps").and_then(Value::as_sequence) {
            // Google Cloud Build (`cloudbuild*.yaml`): top-level `steps:` sequence with
            // `id`, `name` (builder image), and `waitFor` (explicit DAG or sequential default).
            let mut prev_step_id: Option<String> = None;
            let mut search_offset: usize = 0;
            for step in steps {
                let builder = step.get("name").and_then(Value::as_str).unwrap_or("");
                let raw_id = step.get("id").and_then(Value::as_str).filter(|s| !s.is_empty());
                let fallback_leaf = builder
                    .rsplit('/')
                    .next()
                    .unwrap_or(builder)
                    .split(':')
                    .next()
                    .unwrap_or("");
                let step_label = raw_id.unwrap_or(fallback_leaf);
                if step_label.is_empty() {
                    continue;
                }
                let (j_slice, j_span) = li.find_slice(source, step_label, search_offset);
                search_offset = (j_span.end_byte as usize).min(source.len());
                let mut anns = vec![make_tag_ann(
                    &mut arena,
                    j_span,
                    "ci:job",
                    &["cloud_build_step", builder],
                )];
                if !builder.is_empty() {
                    let (b_slice, b_span) = li.find_slice(source, builder, j_span.start_byte as usize);
                    anns.push(make_tag_ann(&mut arena, b_span, "ci:uses", &[builder]));
                    doc_children.push(arena.alloc(
                        b_span,
                        NodePayload::ImportDeclaration {
                            source: b_slice,
                            alias: SourceSlice::EMPTY,
                            modifiers: SyntaxModifiers::NONE,
                            is_reexport: false,
                            is_wildcard: false,
                            specifiers: NodeRange::EMPTY,
                        },
                    ));
                }
                if let Some(wait_for) = step.get("waitFor").and_then(Value::as_sequence) {
                    for dep in wait_for {
                        if let Some(dep_id) = dep.as_str()
                            && !dep_id.is_empty()
                            && dep_id != "-"
                        {
                            let (_, n_span) = li.find_slice(source, dep_id, j_span.start_byte as usize);
                            anns.push(make_tag_ann(&mut arena, n_span, "ci:needs", &[dep_id]));
                        }
                    }
                } else if let Some(ref prev) = prev_step_id {
                    anns.push(make_tag_ann(&mut arena, j_span, "ci:needs", &[prev]));
                }
                let annotations = arena.push_children(&anns);
                let fid = arena.alloc(
                    j_span,
                    NodePayload::FunctionDeclaration {
                        kind: FunctionSyntaxKind::Function,
                        name: j_slice,
                        receiver_type: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::PUBLIC,
                        annotations,
                        parameters: NodeRange::EMPTY,
                        return_type: None,
                        body: None,
                    },
                );
                arena.set_parents(annotations, fid);
                job_nodes.push(fid);
                prev_step_id = Some(step_label.to_owned());
            }
        } else if let Some(map) = doc.as_mapping() {
            for (k, v) in map {
                let Some(job_id) = k.as_str() else {
                    continue;
                };
                if job_id.starts_with('.') || v.get("script").is_none() {
                    continue;
                }
                let (j_slice, j_span) = li.find_slice(source, job_id, 0);
                let ann = make_tag_ann(&mut arena, j_span, "ci:job", &["gitlab_ci_job", ""]);
                let annotations = arena.push_children(&[ann]);
                let fid = arena.alloc(
                    j_span,
                    NodePayload::FunctionDeclaration {
                        kind: FunctionSyntaxKind::Function,
                        name: j_slice,
                        receiver_type: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::PUBLIC,
                        annotations,
                        parameters: NodeRange::EMPTY,
                        return_type: None,
                        body: None,
                    },
                );
                arena.set_parents(annotations, fid);
                job_nodes.push(fid);
            }
        }

        if let Some(wf) = wf_name {
            let (wf_slice, wf_span) = li.find_slice(source, wf, 0);
            let wf_ann = make_tag_ann(&mut arena, wf_span, "ci:workflow", &[]);
            let annotations = arena.push_children(&[wf_ann]);
            let members = arena.push_children(&job_nodes);
            let tid = arena.alloc(
                wf_span,
                NodePayload::TypeDeclaration {
                    kind: TypeSyntaxKind::Struct,
                    name: wf_slice,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations,
                    base_types: NodeRange::EMPTY,
                    members,
                },
            );
            arena.set_parents(annotations, tid);
            arena.set_parents(members, tid);
            doc_children.push(tid);
        } else {
            doc_children.extend(job_nodes);
        }
    }

    let range = arena.push_children(&doc_children);
    let root = arena.alloc(li.full_span(), NodePayload::Document { children: range });
    arena.set_parents(range, root);
    arena.root = Some(root);
    (arena, root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloudbuild_yaml_matches_and_emits_steps_and_wait_for_deps() {
        assert!(is_ci_path("cloudbuild.yaml"));
        assert!(is_ci_path("infra/cloudbuild-prod.yml"));

        let yaml = r#"
steps:
  - id: test
    name: gcr.io/cloud-builders/npm
    args: ['test']
    waitFor: ['-']
  - id: build
    name: gcr.io/cloud-builders/docker
    args: ['build', '-t', 'gcr.io/proj/app', '.']
    waitFor: ['test']
  - id: deploy
    name: gcr.io/google.com/cloudsdktool/cloud-sdk
    args: ['gcloud', 'run', 'deploy']
"#;
        let (arena, root) = build_ci_uast(yaml);
        let mut jobs = Vec::new();
        let mut needs = Vec::new();
        arena.walk_preorder_pruning(root, |id| {
            let Some(node) = arena.get(id) else {
                return false;
            };
            if let NodePayload::FunctionDeclaration { name, .. } = &node.payload {
                jobs.push(arena.slice_trimmed(*name, yaml).to_owned());
            } else if let NodePayload::Annotation {
                name, arguments, ..
            } = &node.payload
                && arena.slice_trimmed(*name, yaml) == "ci:needs"
                && let Some(&arg) = arena.children_of(*arguments).first()
                && let Some(an) = arena.get(arg)
                && let NodePayload::LiteralExpression { value, .. } = &an.payload
            {
                needs.push(arena.slice_trimmed(*value, yaml).to_owned());
            }
            true
        });

        assert_eq!(jobs, vec!["test", "build", "deploy"]);
        assert_eq!(needs, vec!["test", "build"]);
    }
}
