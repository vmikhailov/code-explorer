//! Pure UAST parser for CI/CD pipelines:
//! GitHub Actions (`.github/workflows/*.yml/yaml`, `action.yml/yaml`),
//! GitLab CI (`.gitlab-ci.yml`), Azure Pipelines (`azure-pipelines.yml/yaml`),
//! CircleCI (`.circleci/config.yml`), Google Cloud Build (`cloudbuild*.yml/yaml`),
//! Bitbucket Pipelines (`bitbucket-pipelines.yml/yaml`),
//! Jenkinsfile (`Jenkinsfile`, `Jenkinsfile.*`, `*.jenkinsfile`),
//! and Argo Workflows (`argoproj.io/v1alpha1` `Workflow` / `CronWorkflow` / `WorkflowTemplate`).

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, NodeId, NodePayload, NodeRange,
    SourceSlice, SyntaxModifiers, TypeSyntaxKind, UastArena,
};
use rustc_hash::FxHashMap;
use serde::Deserialize;
use serde_yaml::Value;

use crate::uast_util::{LineIndex, make_tag_ann, yaml_path};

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
    fn supports_live_uast_hooks(&self) -> bool {
        true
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
            "bitbucket-pipelines.yml",
            "bitbucket-pipelines.yaml",
            "action.yml",
            "action.yaml",
            "Jenkinsfile",
        ]
    }

    #[inline]
    fn has_path_matcher(&self) -> Option<bool> {
        Some(true)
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
        Ok(build_ci_uast(ctx.source, ctx.file_path))
    }
}

fn is_jenkinsfile_path(rel_path: &str) -> bool {
    let fname = rel_path.rsplit(['/', '\\']).next().unwrap_or(rel_path);
    let fb = fname.as_bytes();
    fname.eq_ignore_ascii_case("jenkinsfile")
        || (fb.len() >= 12 && fb[..12].eq_ignore_ascii_case(b"jenkinsfile."))
        || (fb.len() >= 12 && fb[fb.len() - 12..].eq_ignore_ascii_case(b".jenkinsfile"))
}

fn is_ci_path(rel_path: &str) -> bool {
    if is_jenkinsfile_path(rel_path) {
        return true;
    }
    let fname_raw = rel_path.rsplit(['/', '\\']).next().unwrap_or(rel_path);
    let fb = fname_raw.as_bytes();
    let is_yaml = (fb.len() >= 4 && fb[fb.len() - 4..].eq_ignore_ascii_case(b".yml"))
        || (fb.len() >= 5 && fb[fb.len() - 5..].eq_ignore_ascii_case(b".yaml"));
    if !is_yaml {
        return false;
    }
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
            | "bitbucket-pipelines.yml"
            | "bitbucket-pipelines.yaml"
            | "action.yml"
            | "action.yaml"
    ) {
        return true;
    }
    if fname.starts_with("cloudbuild") {
        return true;
    }
    if lower.contains(".github/workflows/")
        || lower.starts_with("workflows/")
        || lower.contains("/workflows/")
        || lower.starts_with("argo-workflows/")
        || lower.contains("/argo-workflows/")
        || fname.starts_with("argo-workflow")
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

fn build_ci_uast(source: &str, rel_path: &str) -> (UastArena, NodeId) {
    let li = LineIndex::new(source);
    let mut arena = UastArena::with_capacity(64);
    let mut doc_children = Vec::new();

    if is_jenkinsfile_path(rel_path) {
        emit_jenkinsfile_uast(source, &li, &mut arena, &mut doc_children);
        let range = arena.push_children(&doc_children);
        let root = arena.alloc(li.full_span(), NodePayload::Document { children: range });
        arena.set_parents(range, root);
        arena.root = Some(root);
        return (arena, root);
    }

    // Multi-document YAML support for Argo Workflows manifests.
    let mut docs = Vec::new();
    for de in serde_yaml::Deserializer::from_str(source).take(64) {
        match Value::deserialize(de) {
            Ok(val) if !val.is_null() => docs.push(val),
            Ok(_) => {}
            Err(_) => break,
        }
    }

    for doc in &docs {
        if is_argo_workflow_doc(doc) {
            let wf_name = yaml_path(doc, &["metadata", "name"])
                .or_else(|| yaml_path(doc, &["metadata", "generateName"]))
                .and_then(Value::as_str);
            let mut job_nodes = Vec::new();
            emit_argo_workflow_tasks(doc, source, &li, &mut arena, &mut doc_children, &mut job_nodes);
            wrap_workflow_or_extend(
                wf_name,
                source,
                &li,
                &mut arena,
                job_nodes,
                &mut doc_children,
            );
            continue;
        }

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

                let body_id = build_optional_block(&mut arena, j_span, &body_stmts);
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
        } else if let Some(pipelines) = doc.get("pipelines").and_then(Value::as_mapping) {
            emit_bitbucket_pipelines(doc, pipelines, source, &li, &mut arena, &mut doc_children, &mut job_nodes);
        } else if let Some(runs) = doc.get("runs").and_then(Value::as_mapping) {
            emit_github_composite_action(wf_name, runs, source, &li, &mut arena, &mut doc_children, &mut job_nodes);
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
                    let (b_slice, b_span) =
                        li.find_slice(source, builder, j_span.start_byte as usize);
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
                            let (_, n_span) =
                                li.find_slice(source, dep_id, j_span.start_byte as usize);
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

        wrap_workflow_or_extend(
            wf_name,
            source,
            &li,
            &mut arena,
            job_nodes,
            &mut doc_children,
        );
    }

    let range = arena.push_children(&doc_children);
    let root = arena.alloc(li.full_span(), NodePayload::Document { children: range });
    arena.set_parents(range, root);
    arena.root = Some(root);
    (arena, root)
}

fn build_optional_block(
    arena: &mut UastArena,
    span: ce_uast::TextSpan,
    body_stmts: &[NodeId],
) -> Option<NodeId> {
    if body_stmts.is_empty() {
        return None;
    }
    let stmts = arena.push_children(body_stmts);
    let blk = arena.alloc(
        span,
        NodePayload::BlockStatement {
            statements: stmts,
            has_comment: false,
        },
    );
    arena.set_parents(stmts, blk);
    Some(blk)
}

fn wrap_workflow_or_extend(
    wf_name: Option<&str>,
    source: &str,
    li: &LineIndex,
    arena: &mut UastArena,
    job_nodes: Vec<NodeId>,
    doc_children: &mut Vec<NodeId>,
) {
    if job_nodes.is_empty() && wf_name.is_none() {
        return;
    }
    if let Some(wf) = wf_name
        && !job_nodes.is_empty()
    {
        let (mut wf_slice, wf_span) = li.find_slice(source, wf, 0);
        if wf_slice.is_empty() {
            wf_slice = arena.intern_str(wf);
        }
        let wf_ann = make_tag_ann(arena, wf_span, "ci:workflow", &[]);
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

// ---------------------------------------------------------------------------
// Argo Workflows (`Workflow` / `CronWorkflow` / `WorkflowTemplate`)
// Shared with `crate::kubernetes` when Argo manifests live inside `k8s/` or `argocd/`.
// ---------------------------------------------------------------------------

pub(crate) fn is_argo_workflow_doc(doc: &Value) -> bool {
    let api_ver = doc.get("apiVersion").and_then(Value::as_str).unwrap_or("");
    let kind = doc.get("kind").and_then(Value::as_str).unwrap_or("");
    api_ver.starts_with("argoproj.io/")
        && matches!(
            kind,
            "Workflow" | "CronWorkflow" | "WorkflowTemplate" | "ClusterWorkflowTemplate"
        )
}

pub(crate) fn emit_argo_workflow_tasks(
    doc: &Value,
    source: &str,
    li: &LineIndex,
    arena: &mut UastArena,
    doc_children: &mut Vec<NodeId>,
    job_nodes: &mut Vec<NodeId>,
) {
    let templates = yaml_path(doc, &["spec", "templates"])
        .or_else(|| yaml_path(doc, &["spec", "workflowSpec", "templates"]))
        .and_then(Value::as_sequence);
    let Some(templates) = templates else {
        return;
    };

    let mut template_images: FxHashMap<&str, &str> = FxHashMap::default();
    for tpl in templates {
        let Some(tname) = tpl.get("name").and_then(Value::as_str) else {
            continue;
        };
        if let Some(img) = yaml_path(tpl, &["container", "image"])
            .or_else(|| yaml_path(tpl, &["script", "image"]))
            .and_then(Value::as_str)
        {
            template_images.insert(tname, img);
        }
    }

    let mut search_offset = 0usize;
    for tpl in templates {
        // 1. DAG tasks (`dag.tasks[]`)
        if let Some(tasks) = yaml_path(tpl, &["dag", "tasks"]).and_then(Value::as_sequence) {
            for task in tasks {
                let Some(tname) = task.get("name").and_then(Value::as_str) else {
                    continue;
                };
                let tpl_ref = task
                    .get("template")
                    .and_then(Value::as_str)
                    .or_else(|| yaml_path(task, &["templateRef", "template"]).and_then(Value::as_str))
                    .unwrap_or("");
                let image = template_images.get(tpl_ref).copied().unwrap_or(tpl_ref);
                let (mut t_slice, t_span) = li.find_slice(source, tname, search_offset);
                if t_slice.is_empty() {
                    t_slice = arena.intern_str(tname);
                }
                search_offset = (t_span.end_byte as usize).min(source.len());

                let mut anns = vec![make_tag_ann(
                    arena,
                    t_span,
                    "ci:job",
                    &["argo_workflow_task", image],
                )];
                if !image.is_empty() {
                    anns.push(make_tag_ann(arena, t_span, "ci:uses", &[image]));
                }
                if let Some(deps) = task.get("dependencies").and_then(Value::as_sequence) {
                    for dep in deps {
                        if let Some(d) = dep.as_str()
                            && !d.is_empty()
                        {
                            anns.push(make_tag_ann(arena, t_span, "ci:needs", &[d]));
                        }
                    }
                }
                if let Some(depends_expr) = task.get("depends").and_then(Value::as_str) {
                    for dep in parse_argo_depends_expr(depends_expr) {
                        anns.push(make_tag_ann(arena, t_span, "ci:needs", &[dep]));
                    }
                }

                let annotations = arena.push_children(&anns);
                let fid = arena.alloc(
                    t_span,
                    NodePayload::FunctionDeclaration {
                        kind: FunctionSyntaxKind::Function,
                        name: t_slice,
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

        // 2. Step groups (`steps: [[stepA, stepB], [stepC]]`)
        if let Some(step_groups) = tpl.get("steps").and_then(Value::as_sequence) {
            let mut prev_group: Vec<String> = Vec::new();
            for group in step_groups {
                let items: Vec<&Value> = if let Some(seq) = group.as_sequence() {
                    seq.iter().collect()
                } else if group.is_mapping() {
                    vec![group]
                } else {
                    continue;
                };
                let mut cur_group = Vec::new();
                for step in items {
                    let Some(sname) = step.get("name").and_then(Value::as_str) else {
                        continue;
                    };
                    let tpl_ref = step.get("template").and_then(Value::as_str).unwrap_or("");
                    let image = template_images.get(tpl_ref).copied().unwrap_or(tpl_ref);
                    let (mut s_slice, s_span) = li.find_slice(source, sname, search_offset);
                    if s_slice.is_empty() {
                        s_slice = arena.intern_str(sname);
                    }
                    search_offset = (s_span.end_byte as usize).min(source.len());
                    let mut anns = vec![make_tag_ann(
                        arena,
                        s_span,
                        "ci:job",
                        &["argo_workflow_task", image],
                    )];
                    if !image.is_empty() {
                        anns.push(make_tag_ann(arena, s_span, "ci:uses", &[image]));
                    }
                    for prev in &prev_group {
                        anns.push(make_tag_ann(arena, s_span, "ci:needs", &[prev]));
                    }
                    let annotations = arena.push_children(&anns);
                    let fid = arena.alloc(
                        s_span,
                        NodePayload::FunctionDeclaration {
                            kind: FunctionSyntaxKind::Function,
                            name: s_slice,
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
                    cur_group.push(sname.to_owned());
                }
                if !cur_group.is_empty() {
                    prev_group = cur_group;
                }
            }
        }
    }

    // Also emit ImportDeclaration for container images discovered on templates.
    for &img in template_images.values() {
        let (i_slice, i_span) = li.find_slice(source, img, 0);
        if !i_slice.is_empty() {
            doc_children.push(arena.alloc(
                i_span,
                NodePayload::ImportDeclaration {
                    source: i_slice,
                    alias: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::NONE,
                    is_reexport: false,
                    is_wildcard: false,
                    specifiers: NodeRange::EMPTY,
                },
            ));
        }
    }
}

fn parse_argo_depends_expr(expr: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for raw in expr.split(|c: char| {
        c.is_whitespace() || matches!(c, '&' | '|' | '!' | '(' | ')' | ',')
    }) {
        let base = raw.split('.').next().unwrap_or("").trim();
        if !base.is_empty() && !out.contains(&base) {
            out.push(base);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Bitbucket Pipelines (`bitbucket-pipelines.yml/yaml`)
// ---------------------------------------------------------------------------

fn bitbucket_image_str(val: Option<&Value>) -> &str {
    match val {
        Some(Value::String(s)) => s.as_str(),
        Some(Value::Mapping(m)) => m
            .get(Value::String("name".to_owned()))
            .and_then(Value::as_str)
            .unwrap_or(""),
        _ => "",
    }
}

fn emit_bitbucket_pipelines(
    doc: &Value,
    pipelines: &serde_yaml::Mapping,
    source: &str,
    li: &LineIndex,
    arena: &mut UastArena,
    doc_children: &mut Vec<NodeId>,
    job_nodes: &mut Vec<NodeId>,
) {
    let default_image = bitbucket_image_str(doc.get("image"));
    let mut search_offset = 0usize;

    for (section_key, section_val) in pipelines {
        let Some(section_name) = section_key.as_str() else {
            continue;
        };
        if let Some(seq) = section_val.as_sequence() {
            emit_bitbucket_step_seq(
                section_name,
                seq,
                default_image,
                source,
                li,
                &mut search_offset,
                arena,
                doc_children,
                job_nodes,
            );
        } else if let Some(branch_map) = section_val.as_mapping() {
            for (branch_key, branch_val) in branch_map {
                let Some(branch_name) = branch_key.as_str() else {
                    continue;
                };
                if let Some(seq) = branch_val.as_sequence() {
                    let prefix = format!("{section_name}:{branch_name}");
                    emit_bitbucket_step_seq(
                        &prefix,
                        seq,
                        default_image,
                        source,
                        li,
                        &mut search_offset,
                        arena,
                        doc_children,
                        job_nodes,
                    );
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_bitbucket_step_seq(
    prefix: &str,
    seq: &[Value],
    default_image: &str,
    source: &str,
    li: &LineIndex,
    search_offset: &mut usize,
    arena: &mut UastArena,
    doc_children: &mut Vec<NodeId>,
    job_nodes: &mut Vec<NodeId>,
) {
    let mut prev_steps: Vec<String> = Vec::new();
    let mut step_idx = 0usize;

    for item in seq {
        if let Some(step) = item.get("step") {
            step_idx += 1;
            let name = emit_single_bitbucket_step(
                prefix,
                step_idx,
                step,
                default_image,
                &prev_steps,
                source,
                li,
                search_offset,
                arena,
                doc_children,
                job_nodes,
            );
            prev_steps = vec![name];
        } else if let Some(par_items) = item.get("parallel").and_then(Value::as_sequence) {
            let mut par_names = Vec::new();
            for pitem in par_items {
                if let Some(step) = pitem.get("step") {
                    step_idx += 1;
                    let name = emit_single_bitbucket_step(
                        prefix,
                        step_idx,
                        step,
                        default_image,
                        &prev_steps,
                        source,
                        li,
                        search_offset,
                        arena,
                        doc_children,
                        job_nodes,
                    );
                    par_names.push(name);
                }
            }
            if !par_names.is_empty() {
                prev_steps = par_names;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_single_bitbucket_step(
    prefix: &str,
    step_idx: usize,
    step: &Value,
    default_image: &str,
    prev_steps: &[String],
    source: &str,
    li: &LineIndex,
    search_offset: &mut usize,
    arena: &mut UastArena,
    doc_children: &mut Vec<NodeId>,
    job_nodes: &mut Vec<NodeId>,
) -> String {
    let step_name = step
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{prefix}_step_{step_idx}"));
    let step_image = {
        let own = bitbucket_image_str(step.get("image"));
        if own.is_empty() { default_image } else { own }
    };
    let (mut s_slice, s_span) = li.find_slice(source, &step_name, *search_offset);
    if s_slice.is_empty() {
        s_slice = arena.intern_str(&step_name);
    }
    *search_offset = (s_span.end_byte as usize).min(source.len());

    let mut anns = vec![make_tag_ann(
        arena,
        s_span,
        "ci:job",
        &["bitbucket_step", step_image],
    )];
    if !step_image.is_empty() {
        anns.push(make_tag_ann(arena, s_span, "ci:uses", &[step_image]));
    }
    for prev in prev_steps {
        anns.push(make_tag_ann(arena, s_span, "ci:needs", &[prev]));
    }

    let mut body_stmts = Vec::new();
    if let Some(script) = step.get("script").and_then(Value::as_sequence) {
        for entry in script {
            if let Some(cmd_line) = entry.as_str()
                && let Some(cmd) = extract_first_command(cmd_line)
            {
                let (c_slice, c_span) = li.find_slice(source, cmd, s_span.start_byte as usize);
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
            } else if let Some(pipe_name) = entry.get("pipe").and_then(Value::as_str) {
                let (p_slice, p_span) = li.find_slice(source, pipe_name, s_span.start_byte as usize);
                anns.push(make_tag_ann(arena, p_span, "ci:uses", &[pipe_name]));
                doc_children.push(arena.alloc(
                    p_span,
                    NodePayload::ImportDeclaration {
                        source: p_slice,
                        alias: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::NONE,
                        is_reexport: false,
                        is_wildcard: false,
                        specifiers: NodeRange::EMPTY,
                    },
                ));
            }
        }
    }

    let body_id = build_optional_block(arena, s_span, &body_stmts);
    let annotations = arena.push_children(&anns);
    let fid = arena.alloc(
        s_span,
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Function,
            name: s_slice,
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
    step_name
}

// ---------------------------------------------------------------------------
// GitHub Composite / Reusable Actions (`action.yml` / `action.yaml`)
// ---------------------------------------------------------------------------

fn emit_github_composite_action(
    wf_name: Option<&str>,
    runs: &serde_yaml::Mapping,
    source: &str,
    li: &LineIndex,
    arena: &mut UastArena,
    doc_children: &mut Vec<NodeId>,
    job_nodes: &mut Vec<NodeId>,
) {
    let using = runs
        .get(Value::String("using".to_owned()))
        .and_then(Value::as_str)
        .unwrap_or("");
    if using.is_empty() && runs.get(Value::String("steps".to_owned())).is_none() {
        return;
    }

    if let Some(steps) = runs
        .get(Value::String("steps".to_owned()))
        .and_then(Value::as_sequence)
    {
        let mut prev_step: Option<String> = None;
        let mut search_offset = 0usize;
        for (idx, step) in steps.iter().enumerate() {
            let label = step
                .get("id")
                .or_else(|| step.get("name"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("step_{}", idx + 1));
            let (mut s_slice, s_span) = li.find_slice(source, &label, search_offset);
            if s_slice.is_empty() {
                s_slice = arena.intern_str(&label);
            }
            search_offset = (s_span.end_byte as usize).min(source.len());

            let mut anns = vec![make_tag_ann(
                arena,
                s_span,
                "ci:job",
                &["github_action_step", using],
            )];
            if let Some(ref prev) = prev_step {
                anns.push(make_tag_ann(arena, s_span, "ci:needs", &[prev]));
            }
            if let Some(uses) = step.get("uses").and_then(Value::as_str) {
                let (u_slice, u_span) = li.find_slice(source, uses, s_span.start_byte as usize);
                anns.push(make_tag_ann(arena, u_span, "ci:uses", &[uses]));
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
            let mut body_stmts = Vec::new();
            if let Some(run) = step.get("run").and_then(Value::as_str)
                && let Some(cmd) = extract_first_command(run)
            {
                let (c_slice, c_span) = li.find_slice(source, cmd, s_span.start_byte as usize);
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
            let body_id = build_optional_block(arena, s_span, &body_stmts);
            let annotations = arena.push_children(&anns);
            let fid = arena.alloc(
                s_span,
                NodePayload::FunctionDeclaration {
                    kind: FunctionSyntaxKind::Function,
                    name: s_slice,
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
            prev_step = Some(label);
        }
    } else {
        // Non-composite JS / Docker GitHub Action (`using: node20` or `using: docker`)
        let label = wf_name.filter(|s| !s.is_empty()).unwrap_or("action");
        let (mut s_slice, s_span) = li.find_slice(source, label, 0);
        if s_slice.is_empty() {
            s_slice = arena.intern_str(label);
        }
        let mut anns = vec![make_tag_ann(
            arena,
            s_span,
            "ci:job",
            &["github_action_step", using],
        )];
        if let Some(entry) = runs
            .get(Value::String("main".to_owned()))
            .or_else(|| runs.get(Value::String("image".to_owned())))
            .and_then(Value::as_str)
        {
            let (e_slice, e_span) = li.find_slice(source, entry, 0);
            anns.push(make_tag_ann(arena, e_span, "ci:uses", &[entry]));
            doc_children.push(arena.alloc(
                e_span,
                NodePayload::ImportDeclaration {
                    source: e_slice,
                    alias: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::NONE,
                    is_reexport: false,
                    is_wildcard: false,
                    specifiers: NodeRange::EMPTY,
                },
            ));
        }
        let annotations = arena.push_children(&anns);
        let fid = arena.alloc(
            s_span,
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Function,
                name: s_slice,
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

// ---------------------------------------------------------------------------
// Jenkinsfile parser (Declarative + Scripted Groovy pipeline DSL)
// ---------------------------------------------------------------------------

struct JenkinsStage {
    name: String,
    line: u32,
    agent: String,
    needs: Vec<String>,
    uses: Vec<String>,
    commands: Vec<(String, u32)>,
    has_child_stages: bool,
}

enum JenkinsBrace {
    Stage(usize),
    Parallel {
        entry_prev: Vec<String>,
        completed: Vec<String>,
    },
    Agent,
    Other,
}

fn emit_jenkinsfile_uast(
    source: &str,
    li: &LineIndex,
    arena: &mut UastArena,
    doc_children: &mut Vec<NodeId>,
) {
    let mut stages: Vec<JenkinsStage> = Vec::new();
    let mut stack: Vec<JenkinsBrace> = Vec::new();
    let mut prev_stages: Vec<String> = Vec::new();
    let mut global_agent = String::new();

    let mut in_block_comment = false;

    for (idx, raw_line) in source.lines().enumerate() {
        let line_no = (idx + 1) as u32;
        let line = strip_groovy_comments(raw_line, &mut in_block_comment);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        // Detect `agent any` / `agent { label '...' }` / `image '...'` inside agent block
        if let Some(rest) = trimmed.strip_prefix("agent")
            && rest.chars().next().is_some_and(|c| c.is_whitespace() || c == '{')
        {
            let rest_t = rest.trim();
            if rest_t.starts_with("any") {
                set_jenkins_agent(&stack, &mut stages, &mut global_agent, "any");
            } else if let Some(lbl) = extract_first_quoted(rest_t) {
                set_jenkins_agent(&stack, &mut stages, &mut global_agent, &lbl);
            }
        } else if stack.iter().any(|b| matches!(b, JenkinsBrace::Agent))
            && (trimmed.starts_with("image") || trimmed.starts_with("label"))
            && let Some(val) = extract_first_quoted(trimmed)
        {
            set_jenkins_agent(&stack, &mut stages, &mut global_agent, &val);
        }

        // Detect `stage('Name')` or `stage("Name")`
        let mut opened_stage_idx: Option<usize> = None;
        if let Some(sname) = parse_jenkins_stage_name(trimmed) {
            // If nested inside an enclosing stage, mark parent stage as container.
            if let Some(parent_idx) = stack.iter().rev().find_map(|b| match b {
                JenkinsBrace::Stage(i) => Some(*i),
                _ => None,
            }) {
                stages[parent_idx].has_child_stages = true;
            }
            let needs = stack
                .iter()
                .rev()
                .find_map(|b| match b {
                    JenkinsBrace::Parallel { entry_prev, .. } => Some(entry_prev.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| prev_stages.clone());
            let sidx = stages.len();
            stages.push(JenkinsStage {
                name: sname,
                line: line_no,
                agent: String::new(),
                needs,
                uses: Vec::new(),
                commands: Vec::new(),
                has_child_stages: false,
            });
            opened_stage_idx = Some(sidx);
        }

        // Inside an active stage, capture `sh`/`bat`/`powershell` commands and `build job: ...`
        if let Some(active_idx) = opened_stage_idx.or_else(|| {
            stack.iter().rev().find_map(|b| match b {
                JenkinsBrace::Stage(i) => Some(*i),
                _ => None,
            })
        }) {
            if let Some(cmd) = parse_jenkins_shell_cmd(trimmed) {
                stages[active_idx].commands.push((cmd, line_no));
            }
            if let Some(job_ref) = parse_jenkins_build_job(trimmed) {
                stages[active_idx].uses.push(job_ref);
            }
        }

        // Update brace stack for `{` and `}` outside quoted strings on this line.
        let opens_parallel = trimmed.starts_with("parallel")
            && trimmed
                .strip_prefix("parallel")
                .is_some_and(|r| r.trim_start().starts_with('{') || r.trim_start().starts_with('('));
        let opens_agent = trimmed.starts_with("agent") && trimmed.contains('{');
        let mut used_special_open = false;

        for ch in iter_unquoted_chars(trimmed) {
            if ch == '{' {
                let kind = if !used_special_open {
                    used_special_open = true;
                    if let Some(sidx) = opened_stage_idx {
                        JenkinsBrace::Stage(sidx)
                    } else if opens_parallel {
                        JenkinsBrace::Parallel {
                            entry_prev: prev_stages.clone(),
                            completed: Vec::new(),
                        }
                    } else if opens_agent {
                        JenkinsBrace::Agent
                    } else {
                        JenkinsBrace::Other
                    }
                } else {
                    JenkinsBrace::Other
                };
                stack.push(kind);
            } else if ch == '}'
                && let Some(popped) = stack.pop()
            {
                match popped {
                    JenkinsBrace::Stage(sidx) => {
                        if !stages[sidx].has_child_stages {
                            let sname = stages[sidx].name.clone();
                            let in_parallel = stack
                                .iter_mut()
                                .rev()
                                .find_map(|b| match b {
                                    JenkinsBrace::Parallel { completed, .. } => Some(completed),
                                    _ => None,
                                });
                            if let Some(completed) = in_parallel {
                                completed.push(sname);
                            } else {
                                prev_stages = vec![sname];
                            }
                        }
                    }
                    JenkinsBrace::Parallel { completed, .. } => {
                        if !completed.is_empty() {
                            prev_stages = completed;
                        }
                    }
                    JenkinsBrace::Agent | JenkinsBrace::Other => {}
                }
            }
        }
    }

    for st in stages {
        if st.has_child_stages {
            continue;
        }
        let span = li.span_for_line(st.line.max(1));
        let (start, end) = li.line_range(st.line.max(1));
        let name_slice = if let Some(rel) = source.get(start..end).and_then(|l| l.find(&st.name)) {
            SourceSlice::new(start + rel, start + rel + st.name.len())
        } else {
            arena.intern_str(&st.name)
        };
        let agent = if st.agent.is_empty() {
            global_agent.as_str()
        } else {
            st.agent.as_str()
        };
        let mut anns = vec![make_tag_ann(
            arena,
            span,
            "ci:job",
            &["jenkins_stage", agent],
        )];
        for need in &st.needs {
            anns.push(make_tag_ann(arena, span, "ci:needs", &[need]));
        }
        for u in &st.uses {
            anns.push(make_tag_ann(arena, span, "ci:uses", &[u]));
            let u_slice = arena.intern_str(u);
            doc_children.push(arena.alloc(
                span,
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
        let mut body_stmts = Vec::new();
        for (cmd, cline) in &st.commands {
            let cspan = li.span_for_line((*cline).max(1));
            let cslice = arena.intern_str(cmd);
            body_stmts.push(arena.alloc(
                cspan,
                NodePayload::CallExpression {
                    kind: CallSyntaxKind::Function,
                    semantics: CallValueSemantics::None,
                    callee: None,
                    receiver: SourceSlice::EMPTY,
                    method: cslice,
                    arguments: NodeRange::EMPTY,
                },
            ));
        }
        let body_id = build_optional_block(arena, span, &body_stmts);
        let annotations = arena.push_children(&anns);
        let fid = arena.alloc(
            span,
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Function,
                name: name_slice,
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
        doc_children.push(fid);
    }
}

fn set_jenkins_agent(
    stack: &[JenkinsBrace],
    stages: &mut [JenkinsStage],
    global_agent: &mut String,
    val: &str,
) {
    if let Some(sidx) = stack.iter().rev().find_map(|b| match b {
        JenkinsBrace::Stage(i) => Some(*i),
        _ => None,
    }) {
        if stages[sidx].agent.is_empty() {
            stages[sidx].agent = val.to_owned();
        }
    } else if global_agent.is_empty() {
        *global_agent = val.to_owned();
    }
}

fn strip_groovy_comments(line: &str, in_block_comment: &mut bool) -> String {
    let mut out = String::with_capacity(line.len());
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let mut quote: Option<u8> = None;

    while i < bytes.len() {
        if *in_block_comment {
            if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                *in_block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' && i + 1 < bytes.len() {
                if let Some(c1) = line[i..].chars().next() {
                    out.push(c1);
                    i += c1.len_utf8();
                }
                if i < bytes.len()
                    && let Some(c2) = line[i..].chars().next()
                {
                    out.push(c2);
                    i += c2.len_utf8();
                }
                continue;
            }
            if b == q {
                quote = None;
            }
            if let Some(c) = line[i..].chars().next() {
                out.push(c);
                i += c.len_utf8();
            } else {
                break;
            }
            continue;
        }
        if b == b'\'' || b == b'"' {
            quote = Some(b);
            out.push(b as char);
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() {
            if bytes[i + 1] == b'/' {
                break;
            }
            if bytes[i + 1] == b'*' {
                *in_block_comment = true;
                i += 2;
                continue;
            }
        }
        if let Some(c) = line[i..].chars().next() {
            out.push(c);
            i += c.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn iter_unquoted_chars(line: &str) -> Vec<char> {
    let mut out = Vec::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in line.chars() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        if ch == '\'' || ch == '"' {
            quote = Some(ch);
            continue;
        }
        out.push(ch);
    }
    out
}

fn extract_first_quoted(s: &str) -> Option<String> {
    for (idx, ch) in s.char_indices() {
        if ch == '\'' || ch == '"' {
            let rest = &s[idx + 1..];
            // Handle triple quotes `'''...'''` or `"""..."""`
            let (inner_start, triple) = if rest.starts_with(&format!("{ch}{ch}")) {
                (&rest[2..], true)
            } else {
                (rest, false)
            };
            if triple {
                let delim = format!("{ch}{ch}{ch}");
                let val = inner_start.split(&delim).next().unwrap_or(inner_start).trim();
                return (!val.is_empty()).then(|| val.to_owned());
            }
            let mut buf = String::new();
            let mut escaped = false;
            for c in inner_start.chars() {
                if escaped {
                    buf.push(c);
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == ch {
                    return (!buf.is_empty()).then_some(buf);
                } else {
                    buf.push(c);
                }
            }
            return None;
        }
    }
    None
}

fn parse_jenkins_stage_name(trimmed: &str) -> Option<String> {
    let rest = trimmed.strip_prefix("stage")?;
    let rest = rest.trim_start();
    if !rest.starts_with('(') {
        return None;
    }
    extract_first_quoted(rest)
}

fn parse_jenkins_shell_cmd(trimmed: &str) -> Option<String> {
    for kw in ["sh", "bat", "powershell", "pwsh"] {
        if let Some(rest) = trimmed.strip_prefix(kw)
            && rest
                .chars()
                .next()
                .is_some_and(|c| c.is_whitespace() || c == '(')
        {
            let body = extract_first_quoted(rest)?;
            let cmd = extract_first_command(&body)?;
            return Some(cmd.to_owned());
        }
    }
    None
}

fn parse_jenkins_build_job(trimmed: &str) -> Option<String> {
    let rest = trimmed.strip_prefix("build")?;
    if !rest
        .chars()
        .next()
        .is_some_and(|c| c.is_whitespace() || c == '(')
    {
        return None;
    }
    let after_job = rest.split_once("job:").map(|(_, r)| r).unwrap_or(rest);
    extract_first_quoted(after_job)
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
        let (arena, root) = build_ci_uast(yaml, "cloudbuild.yaml");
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

    fn collect_jobs_and_needs(arena: &UastArena, root: NodeId, src: &str) -> (Vec<String>, Vec<(String, String)>) {
        let mut jobs = Vec::new();
        let mut needs = Vec::new();
        arena.walk_preorder_pruning(root, |id| {
            let Some(node) = arena.get(id) else {
                return false;
            };
            if let NodePayload::FunctionDeclaration { name, annotations, .. } = &node.payload {
                let jname = arena.slice_trimmed(*name, src).to_owned();
                jobs.push(jname.clone());
                for &aid in arena.children_of(*annotations) {
                    if let Some(an) = arena.get(aid)
                        && let NodePayload::Annotation { name: aname, arguments } = &an.payload
                        && arena.slice_trimmed(*aname, src) == "ci:needs"
                        && let Some(&arg_id) = arena.children_of(*arguments).first()
                        && let Some(arg_node) = arena.get(arg_id)
                        && let NodePayload::LiteralExpression { value, .. } = &arg_node.payload
                    {
                        needs.push((jname.clone(), arena.slice_trimmed(*value, src).to_owned()));
                    }
                }
            }
            true
        });
        (jobs, needs)
    }

    #[test]
    fn jenkinsfile_emits_sequential_and_parallel_stages_with_deps() {
        assert!(is_ci_path("Jenkinsfile"));
        assert!(is_ci_path("ci/Jenkinsfile.release"));
        assert!(is_ci_path("pipelines/deploy.jenkinsfile"));

        let jf = r#"
pipeline {
    agent { docker { image 'maven:3.9' } }
    stages {
        stage('Build') {
            steps {
                sh 'mvn package -DskipTests'
            }
        }
        stage('Verify') {
            parallel {
                stage('Unit Tests') {
                    steps { sh 'mvn test' }
                }
                stage('Lint') {
                    steps { sh 'mvn checkstyle:check' }
                }
            }
        }
        stage('Deploy') {
            steps {
                sh './deploy.sh'
                build job: 'smoke-tests'
            }
        }
    }
}
"#;
        let (arena, root) = build_ci_uast(jf, "Jenkinsfile");
        let (jobs, needs) = collect_jobs_and_needs(&arena, root, jf);
        assert_eq!(jobs, vec!["Build", "Unit Tests", "Lint", "Deploy"]);
        assert!(needs.contains(&("Unit Tests".to_owned(), "Build".to_owned())));
        assert!(needs.contains(&("Lint".to_owned(), "Build".to_owned())));
        assert!(needs.contains(&("Deploy".to_owned(), "Unit Tests".to_owned())));
        assert!(needs.contains(&("Deploy".to_owned(), "Lint".to_owned())));
    }

    #[test]
    fn bitbucket_pipelines_emits_steps_and_parallel_deps() {
        assert!(is_ci_path("bitbucket-pipelines.yml"));
        let yaml = r#"
image: node:20
pipelines:
  default:
    - step:
        name: Install
        script:
          - npm ci
    - parallel:
        - step:
            name: Test
            script:
              - npm test
        - step:
            name: Lint
            script:
              - npm run lint
    - step:
        name: Deploy
        script:
          - pipe: atlassian/aws-ecs-deploy:1.0.0
"#;
        let (arena, root) = build_ci_uast(yaml, "bitbucket-pipelines.yml");
        let (jobs, needs) = collect_jobs_and_needs(&arena, root, yaml);
        assert_eq!(jobs, vec!["Install", "Test", "Lint", "Deploy"]);
        assert!(needs.contains(&("Test".to_owned(), "Install".to_owned())));
        assert!(needs.contains(&("Lint".to_owned(), "Install".to_owned())));
        assert!(needs.contains(&("Deploy".to_owned(), "Test".to_owned())));
        assert!(needs.contains(&("Deploy".to_owned(), "Lint".to_owned())));
    }

    #[test]
    fn github_composite_action_emits_steps_and_uses() {
        assert!(is_ci_path(".github/actions/setup/action.yml"));
        let yaml = r#"
name: Setup Rust
runs:
  using: composite
  steps:
    - id: checkout
      uses: actions/checkout@v4
    - id: build
      run: cargo build --release
"#;
        let (arena, root) = build_ci_uast(yaml, ".github/actions/setup/action.yml");
        let (jobs, needs) = collect_jobs_and_needs(&arena, root, yaml);
        assert_eq!(jobs, vec!["checkout", "build"]);
        assert!(needs.contains(&("build".to_owned(), "checkout".to_owned())));
    }

    #[test]
    fn argo_workflow_dag_emits_tasks_and_dependencies() {
        assert!(is_ci_path("workflows/etl-pipeline.yaml"));
        let yaml = r#"
apiVersion: argoproj.io/v1alpha1
kind: Workflow
metadata:
  name: etl-daily
spec:
  templates:
    - name: main
      dag:
        tasks:
          - name: extract
            template: run-extract
          - name: transform
            template: run-transform
            dependencies: [extract]
          - name: load
            template: run-load
            depends: "transform.Succeeded"
    - name: run-extract
      container:
        image: acme/etl:v1
"#;
        let (arena, root) = build_ci_uast(yaml, "workflows/etl-pipeline.yaml");
        let (jobs, needs) = collect_jobs_and_needs(&arena, root, yaml);
        assert_eq!(jobs, vec!["extract", "transform", "load"]);
        assert!(needs.contains(&("transform".to_owned(), "extract".to_owned())));
        assert!(needs.contains(&("load".to_owned(), "transform".to_owned())));
    }
}
