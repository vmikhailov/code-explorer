//! Pure UAST parser for Kubernetes manifests, Helm charts (`Chart.yaml`, `templates/*.yaml`),
//! and Kustomize (`kustomization.yaml`).

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId};
use ce_uast::{
    MemberSyntaxKind, NodeId, NodePayload, NodeRange, SourceSlice, SyntaxModifiers, TypeSyntaxKind,
    UastArena,
};
use serde::Deserialize;
use serde_yaml::Value;

use crate::uast_util::{LineIndex, make_tag_ann, yaml_path};

pub const ID: ParserId = ParserId("kubernetes");

const K8S_PATH_SEGMENTS: &[&str] = &[
    "k8s",
    "kubernetes",
    "manifests",
    "helm",
    "charts",
    "deploy",
    "deployments",
    "kustomize",
    "argocd",
    "flux",
];

/// Pure-Rust UAST parser for Kubernetes, Helm, and Kustomize YAML files.
#[derive(Debug, Default, Clone, Copy)]
pub struct KubernetesParser;

impl FileParser for KubernetesParser {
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
            "Chart.yaml",
            "Chart.yml",
            "kustomization.yaml",
            "kustomization.yml",
        ]
    }

    fn matches_path(&self, rel_path: &str) -> bool {
        is_k8s_path(rel_path)
    }

    #[inline]
    fn extraction_policy(
        &self,
        _ctx: &ce_parser_sdk::ExtractionContext<'_>,
    ) -> ce_parser_sdk::ExtractionPolicy {
        ce_parser_sdk::ExtractionPolicy::INFRA_DECLARATIVE
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(build_k8s_uast(ctx.source))
    }
}

fn is_k8s_path(rel_path: &str) -> bool {
    let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
    let fname = lower.rsplit('/').next().unwrap_or(&lower);
    if matches!(
        fname,
        "chart.yaml" | "chart.yml" | "kustomization.yaml" | "kustomization.yml"
    ) {
        return true;
    }
    if !(fname.ends_with(".yaml") || fname.ends_with(".yml")) {
        return false;
    }
    if lower.contains(".github/workflows/")
        || fname.starts_with("docker-compose")
        || fname.starts_with("compose")
        || fname.contains("openapi")
        || fname.contains("swagger")
        || fname.contains("asyncapi")
    {
        return false;
    }
    lower.split('/').any(|seg| K8S_PATH_SEGMENTS.contains(&seg))
}

fn sanitize_helm_yaml(source: &str) -> String {
    if !source.contains("{{") {
        return source.to_owned();
    }
    let mut out = String::with_capacity(source.len());
    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("{{") && trimmed.ends_with("}}") {
            out.push('\n');
            continue;
        }
        let mut rest = line;
        while let Some(open) = rest.find("{{") {
            out.push_str(&rest[..open]);
            if let Some(close) = rest[open + 2..].find("}}") {
                out.push_str("helm_expr");
                rest = &rest[open + 2 + close + 2..];
            } else {
                out.push_str(&rest[open..]);
                rest = "";
                break;
            }
        }
        out.push_str(rest);
        out.push('\n');
    }
    out
}

fn parse_yaml_docs(source: &str) -> Vec<Value> {
    let sanitized = sanitize_helm_yaml(source);
    let mut docs = Vec::new();
    for doc in serde_yaml::Deserializer::from_str(&sanitized).take(256) {
        match Value::deserialize(doc) {
            Ok(val) if !val.is_null() => docs.push(val),
            Ok(_) => {}
            Err(_) => break,
        }
    }
    docs
}

fn collect_container_images<'a>(doc: &'a Value, out: &mut Vec<&'a str>) {
    let specs = [
        yaml_path(doc, &["spec", "template", "spec", "containers"]),
        yaml_path(doc, &["spec", "template", "spec", "initContainers"]),
        yaml_path(
            doc,
            &["spec", "jobTemplate", "spec", "template", "spec", "containers"],
        ),
        yaml_path(doc, &["spec", "containers"]),
    ];
    for containers in specs.into_iter().flatten() {
        if let Some(seq) = containers.as_sequence() {
            for c in seq {
                if let Some(img) = c.get("image").and_then(Value::as_str)
                    && !img.is_empty()
                    && img != "helm_expr"
                {
                    out.push(img);
                }
            }
        }
    }
}

fn collect_ingress_hosts<'a>(doc: &'a Value, out: &mut Vec<&'a str>) {
    if let Some(rules) = yaml_path(doc, &["spec", "rules"]).and_then(Value::as_sequence) {
        for r in rules {
            if let Some(host) = r.get("host").and_then(Value::as_str) {
                out.push(host);
            }
        }
    }
}

fn collect_ingress_backend_services<'a>(doc: &'a Value, out: &mut Vec<&'a str>) {
    if let Some(rules) = yaml_path(doc, &["spec", "rules"]).and_then(Value::as_sequence) {
        for r in rules {
            if let Some(paths) = yaml_path(r, &["http", "paths"]).and_then(Value::as_sequence) {
                for p in paths {
                    if let Some(svc) = yaml_path(p, &["backend", "service", "name"])
                        .or_else(|| yaml_path(p, &["backend", "serviceName"]))
                        .and_then(Value::as_str)
                    {
                        out.push(svc);
                    }
                }
            }
        }
    }
}

fn build_k8s_uast(source: &str) -> (UastArena, NodeId) {
    let li = LineIndex::new(source);
    let mut arena = UastArena::with_capacity(64);
    let mut doc_children = Vec::new();
    let docs = parse_yaml_docs(source);

    for doc in &docs {
        // Helm Chart.yaml
        if let Some(chart_name) = doc.get("name").and_then(Value::as_str)
            && doc.get("apiVersion").is_some()
            && doc.get("kind").is_none()
        {
            let (name_slice, span) = li.find_slice(source, chart_name, 0);
            let mut anns = vec![make_tag_ann(&mut arena, span, "k8s:helm_chart", &[])];
            if let Some(deps) = doc.get("dependencies").and_then(Value::as_sequence) {
                for dep in deps {
                    if let Some(dn) = dep.get("name").and_then(Value::as_str) {
                        let (d_slice, d_span) = li.find_slice(source, dn, 0);
                        anns.push(make_tag_ann(&mut arena, d_span, "k8s:chart_dep", &[dn]));
                        doc_children.push(arena.alloc(
                            d_span,
                            NodePayload::ImportDeclaration {
                                source: d_slice,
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
            let annotations = arena.push_children(&anns);
            let tid = arena.alloc(
                span,
                NodePayload::TypeDeclaration {
                    kind: TypeSyntaxKind::Struct,
                    name: name_slice,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations,
                    base_types: NodeRange::EMPTY,
                    members: NodeRange::EMPTY,
                },
            );
            arena.set_parents(annotations, tid);
            doc_children.push(tid);
            continue;
        }

        // Kustomize resources
        if let Some(resources) = doc.get("resources").and_then(Value::as_sequence) {
            for r in resources {
                if let Some(rs) = r.as_str() {
                    let (r_slice, r_span) = li.find_slice(source, rs, 0);
                    doc_children.push(arena.alloc(
                        r_span,
                        NodePayload::ImportDeclaration {
                            source: r_slice,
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

        // Standard K8s resource
        let Some(kind) = doc.get("kind").and_then(Value::as_str) else {
            continue;
        };
        let res_name = yaml_path(doc, &["metadata", "name"])
            .and_then(Value::as_str)
            .unwrap_or(kind);
        let ns = yaml_path(doc, &["metadata", "namespace"]).and_then(Value::as_str);
        let (mut name_slice, res_span) = li.find_slice(source, res_name, 0);
        if name_slice.is_empty() {
            name_slice = arena.intern_str(res_name);
        }
        let hint = res_span.start_byte as usize;

        let mut anns = vec![make_tag_ann(
            &mut arena,
            res_span,
            "k8s:resource",
            &[kind, ns.unwrap_or("")],
        )];
        let mut members = Vec::new();

        let mut images = Vec::new();
        collect_container_images(doc, &mut images);
        for img in images {
            let (i_slice, i_span) = li.find_slice(source, img, hint);
            anns.push(make_tag_ann(&mut arena, i_span, "k8s:image", &[img]));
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

        let mut hosts = Vec::new();
        collect_ingress_hosts(doc, &mut hosts);
        for host in hosts {
            let (h_slice, h_span) = li.find_slice(source, host, hint);
            anns.push(make_tag_ann(&mut arena, h_span, "k8s:host", &[host]));
            members.push(arena.alloc(
                h_span,
                NodePayload::MemberDeclaration {
                    kind: MemberSyntaxKind::Property,
                    name: h_slice,
                    modifiers: SyntaxModifiers::PUBLIC,
                    type_ref: None,
                    initializer: None,
                    annotations: NodeRange::EMPTY,
                },
            ));
        }

        let mut backends = Vec::new();
        collect_ingress_backend_services(doc, &mut backends);
        for svc in backends {
            anns.push(make_tag_ann(&mut arena, res_span, "k8s:backend", &[svc]));
        }

        let annotations = arena.push_children(&anns);
        let mem_range = arena.push_children(&members);
        let res_node = arena.alloc(
            res_span,
            NodePayload::TypeDeclaration {
                kind: TypeSyntaxKind::Struct,
                name: name_slice,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations,
                base_types: NodeRange::EMPTY,
                members: mem_range,
            },
        );
        arena.set_parents(annotations, res_node);
        arena.set_parents(mem_range, res_node);

        if let Some(ns_str) = ns {
            let (ns_slice, ns_span) = li.find_slice(source, ns_str, hint);
            let ns_kids = arena.push_children(&[res_node]);
            let ns_id = arena.alloc(
                ns_span,
                NodePayload::NamespaceDeclaration {
                    name: ns_slice,
                    modifiers: SyntaxModifiers::NONE,
                    is_file_scoped: false,
                    children: ns_kids,
                },
            );
            arena.set_parents(ns_kids, ns_id);
            doc_children.push(ns_id);
        } else {
            doc_children.push(res_node);
        }
    }

    let range = arena.push_children(&doc_children);
    let root = arena.alloc(li.full_span(), NodePayload::Document { children: range });
    arena.set_parents(range, root);
    arena.root = Some(root);
    (arena, root)
}
