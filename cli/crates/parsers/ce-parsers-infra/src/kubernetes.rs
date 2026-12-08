//! Pure-Rust UAST parser for Kubernetes manifests, Helm charts (`Chart.yaml`, `templates/*.yaml`),
//! and Kustomize (`kustomization.yaml`).
//!
//! Emits native [`ce_uast::UastArena`] trees (`NamespaceDeclaration`, `TypeDeclaration` per K8s
//! resource, `ImportDeclaration` for container images / chart dependencies / kustomize resources,
//! `MemberDeclaration` for ports & ingress hosts) and graph nodes (`CloudResource`, `Ingress`, `Job`).

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{
    extract_file_node, ids, ExtractedEdge, ExtractedNode, LanguageParser, ParseContext,
    ParseResult, ParsedFile, UnresolvedRef,
};
use ce_uast::{
    MemberSyntaxKind, NodeId, NodePayload, NodeRange, SourceSlice, SyntaxModifiers, TypeSyntaxKind,
    UastArena,
};
use serde::Deserialize;
use serde_yaml::Value;

use crate::uast_util::{yaml_path, LineIndex};

/// Pure-Rust UAST parser for Kubernetes, Helm, and Kustomize YAML files.
#[derive(Debug, Default, Clone, Copy)]
pub struct KubernetesParser;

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

fn is_k8s_path(rel_path: &str) -> bool {
    let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
    let fname = lower.rsplit('/').next().unwrap_or(&lower);
    if matches!(fname, "chart.yaml" | "chart.yml" | "kustomization.yaml" | "kustomization.yml") {
        return true;
    }
    if !(fname.ends_with(".yaml") || fname.ends_with(".yml")) {
        return false;
    }
    // Avoid stealing CI / OpenAPI / Compose files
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

/// Replaces Helm `{{ ... }}` template expressions with safe YAML string placeholders
/// so `serde_yaml` can parse Helm templates structurally.
fn sanitize_helm_yaml(source: &str) -> String {
    if !source.contains("{{") {
        return source.to_owned();
    }
    let mut out = String::with_capacity(source.len());
    for line in source.lines() {
        let trimmed = line.trim();
        // Drop pure template lines (`{{- if ... }}`, `{{- $ctx := ... }}`, `{{- include ... }}`, `{{- end }}`)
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
            // `serde_yaml::Deserializer` can re-yield errors indefinitely on malformed YAML
            // if iteration continues after a parse error, so stop immediately on `Err`.
            Err(_) => break,
        }
    }
    docs
}

fn collect_container_images<'a>(doc: &'a Value, out: &mut Vec<&'a str>) {
    let specs = [
        yaml_path(doc, &["spec", "template", "spec", "containers"]),
        yaml_path(doc, &["spec", "template", "spec", "initContainers"]),
        yaml_path(doc, &["spec", "jobTemplate", "spec", "template", "spec", "containers"]),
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
            doc_children.push(arena.alloc(
                span,
                NodePayload::TypeDeclaration {
                    kind: TypeSyntaxKind::Struct,
                    name: name_slice,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations: NodeRange::EMPTY,
                    base_types: NodeRange::EMPTY,
                    members: NodeRange::EMPTY,
                },
            ));
            if let Some(deps) = doc.get("dependencies").and_then(Value::as_sequence) {
                for dep in deps {
                    if let Some(dn) = dep.get("name").and_then(Value::as_str) {
                        let (d_slice, d_span) = li.find_slice(source, dn, 0);
                        doc_children.push(arena.alloc(
                            d_span,
                            NodePayload::ImportDeclaration {
                                source: d_slice,
                                alias: SourceSlice::EMPTY,
                                modifiers: ce_parsers_shared::ce_uast::SyntaxModifiers::NONE,
                                is_reexport: false,
                                is_wildcard: false,
                                specifiers: NodeRange::EMPTY,
                            },
                        ));
                    }
                }
            }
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
                            modifiers: ce_parsers_shared::ce_uast::SyntaxModifiers::NONE,
                            is_reexport: false,
                            is_wildcard: false,
                            specifiers: NodeRange::EMPTY,
                        },
                    ));
                }
            }
        }

        // Standard K8s resource
        let Some(kind) = doc.get("kind").and_then(Value::as_str) else { continue };
        let res_name = yaml_path(doc, &["metadata", "name"])
            .and_then(Value::as_str)
            .unwrap_or(kind);
        let (name_slice, res_span) = li.find_slice(source, res_name, 0);
        let hint = res_span.start_byte as usize;

        let mut members = Vec::new();
        let mut images = Vec::new();
        collect_container_images(doc, &mut images);
        for img in images {
            let (i_slice, i_span) = li.find_slice(source, img, hint);
            doc_children.push(arena.alloc(
                i_span,
                NodePayload::ImportDeclaration {
                    source: i_slice,
                    alias: SourceSlice::EMPTY,
                    modifiers: ce_parsers_shared::ce_uast::SyntaxModifiers::NONE,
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

        let mem_range = arena.push_children(&members);
        let res_node = arena.alloc(
            res_span,
            NodePayload::TypeDeclaration {
                kind: TypeSyntaxKind::Struct,
                name: name_slice,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations: NodeRange::EMPTY,
                base_types: NodeRange::EMPTY,
                members: mem_range,
            },
        );

        if let Some(ns) = yaml_path(doc, &["metadata", "namespace"]).and_then(Value::as_str) {
            let (ns_slice, ns_span) = li.find_slice(source, ns, hint);
            let ns_kids = arena.push_children(&[res_node]);
            doc_children.push(arena.alloc(
                ns_span,
                NodePayload::NamespaceDeclaration {
                    name: ns_slice,
                    modifiers: ce_parsers_shared::ce_uast::SyntaxModifiers::NONE,
                    is_file_scoped: false,
                    children: ns_kids,
                },
            ));
        } else {
            doc_children.push(res_node);
        }
    }

    let range = arena.push_children(&doc_children);
    let root = arena.alloc(li.full_span(), NodePayload::Document { children: range });
    (arena, root)
}

impl LanguageParser for KubernetesParser {
    #[inline]
    fn name(&self) -> &'static str {
        "kubernetes"
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &[]
    }

    #[inline]
    fn filenames(&self) -> &'static [&'static str] {
        &["Chart.yaml", "Chart.yml", "kustomization.yaml", "kustomization.yml"]
    }

    #[inline]
    fn has_path_matcher(&self) -> bool {
        true
    }

    fn matches_path(&self, rel_path: &str) -> bool {
        is_k8s_path(rel_path)
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> Option<(UastArena, NodeId)> {
        Some(build_k8s_uast(ctx.source))
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let file_id = ctx.file_id();
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let docs = parse_yaml_docs(ctx.source);
        for doc in &docs {
            // Helm Chart.yaml
            if let Some(chart_name) = doc.get("name").and_then(Value::as_str)
                && doc.get("apiVersion").is_some()
                && doc.get("kind").is_none()
            {
                let cid = ids::symbol_id(ctx.file_path, NodeKind::CloudResource, chart_name);
                pf.add_node(
                    ExtractedNode::new(&cid, NodeKind::CloudResource, chart_name)
                        .with_file_path(ctx.file_path)
                        .with_language("kubernetes")
                        .with_prop("resource_type", "helm_chart"),
                );
                pf.add_edge(ExtractedEdge::new(&file_id, &cid, RelationshipKind::Contains));
                if let Some(deps) = doc.get("dependencies").and_then(Value::as_sequence) {
                    for dep in deps {
                        if let Some(dn) = dep.get("name").and_then(Value::as_str) {
                            pf.add_unresolved(UnresolvedRef::new(&cid, dn, RelationshipKind::DependsOn));
                        }
                    }
                }
                continue;
            }

            // Kustomize
            if let Some(resources) = doc.get("resources").and_then(Value::as_sequence) {
                for r in resources {
                    if let Some(rs) = r.as_str() {
                        pf.add_unresolved(UnresolvedRef::new(&file_id, rs, RelationshipKind::DependsOn));
                    }
                }
            }

            let Some(kind) = doc.get("kind").and_then(Value::as_str) else { continue };
            let res_name = yaml_path(doc, &["metadata", "name"])
                .and_then(Value::as_str)
                .unwrap_or(kind);
            let ns = yaml_path(doc, &["metadata", "namespace"]).and_then(Value::as_str);

            let node_kind = match kind {
                "Ingress" | "HTTPRoute" | "VirtualService" => NodeKind::Ingress,
                "CronJob" | "Job" => NodeKind::Job,
                _ => NodeKind::CloudResource,
            };
            let res_id = ids::symbol_id(ctx.file_path, node_kind, &format!("{kind}:{res_name}"));
            let mut node = ExtractedNode::new(&res_id, node_kind, res_name)
                .with_file_path(ctx.file_path)
                .with_language("kubernetes")
                .with_prop("k8s_kind", kind);
            if let Some(ns_val) = ns {
                node = node.with_prop("namespace", ns_val);
            }

            let mut images = Vec::new();
            collect_container_images(doc, &mut images);
            if !images.is_empty() {
                node = node.with_prop("images", serde_json::json!(images));
            }
            let mut hosts = Vec::new();
            collect_ingress_hosts(doc, &mut hosts);
            if !hosts.is_empty() {
                node = node.with_prop("hosts", serde_json::json!(hosts));
            }

            pf.add_node(node);
            pf.add_edge(ExtractedEdge::new(&file_id, &res_id, RelationshipKind::Contains));

            for img in images {
                pf.add_unresolved(UnresolvedRef::new(&res_id, img, RelationshipKind::Deploys));
            }
            let mut backend_svcs = Vec::new();
            collect_ingress_backend_services(doc, &mut backend_svcs);
            for svc in backend_svcs {
                pf.add_unresolved(UnresolvedRef::new(&res_id, svc, RelationshipKind::Exposes));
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
    fn k8s_multidoc_emits_uast_and_graph() {
        let src = r#"apiVersion: apps/v1
kind: Deployment
metadata:
  name: orders-api
  namespace: prod
spec:
  template:
    spec:
      containers:
        - name: api
          image: ghcr.io/acme/orders:1.2.3
---
apiVersion: networking.k8s.io/v1
kind: Ingress
metadata:
  name: orders-ingress
spec:
  rules:
    - host: api.acme.io
      http:
        paths:
          - path: /
            backend:
              service:
                name: orders-api
"#;
        let ctx = ParseContext::new("k8s/orders.yaml", src);
        let parser = KubernetesParser;
        assert!(parser.matches_path("k8s/orders.yaml"));

        let (arena, root) = parser.parse_to_uast(&ctx).expect("K8s UAST");
        assert_eq!(arena.get(root).expect("root").syntax_kind(), SyntaxKind::Document);
        assert!(arena.nodes.iter().any(|n| matches!(
            n.payload,
            NodePayload::NamespaceDeclaration { name, .. } if name.as_str(src) == "prod"
        )));

        let pf = parser.parse(&ctx).expect("K8s parse");
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::CloudResource && n.name == "orders-api"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Ingress && n.name == "orders-ingress"));
        assert!(pf.unresolved_refs.iter().any(|r| r.target_name == "orders-api" && r.kind == RelationshipKind::Exposes));
    }

    #[test]
    fn helm_template_with_dict_does_not_hang() {
        let src = r#"{{- $ctx := dict "name" "orders" "port" 8080 }}
{{- if .Values.enabled }}
apiVersion: apps/v1
kind: Deployment
metadata:
  name: {{ include "chart.fullname" . }}
spec:
  replicas: {{ .Values.replicaCount }}
  template:
    spec:
      containers:
        - name: app
          image: ghcr.io/acme/app:latest
{{- end }}
"#;
        let ctx = ParseContext::new("charts/app/templates/deployment.yaml", src);
        let parser = KubernetesParser;
        let pf = parser.parse(&ctx).expect("Helm YAML must terminate without hanging");
        assert!(!pf.nodes.is_empty());
    }
}
