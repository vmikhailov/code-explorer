//! Pure-Rust UAST parser for `Dockerfile` (`Dockerfile*`, `*.dockerfile`, `Containerfile*`)
//! and Docker Compose (`docker-compose*.yml/yaml`, `compose*.yml/yaml`).
//!
//! Emits native [`ce_uast::UastArena`] trees (`ImportDeclaration` for base images and `depends_on`,
//! `TypeDeclaration` for build stages and compose services, `FunctionDeclaration` for
//! `ENTRYPOINT`/`CMD`, `MemberDeclaration` for `ENV`/`ARG`/`EXPOSE`/ports, `CallExpression` for
//! `RUN`/`COPY --from`) and graph nodes (`CloudResource`, `EntryPoint`, `ExternalService`, `DependsOn`).

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{
    extract_file_node, ids, ExtractedEdge, ExtractedNode, LanguageParser, ParseContext,
    ParseResult, ParsedFile, UnresolvedRef,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, MemberSyntaxKind, NodeId, NodePayload,
    NodeRange, SourceSlice, SyntaxModifiers, TypeSyntaxKind, UastArena,
};
use serde_yaml::Value;

use crate::uast_util::LineIndex;

/// Pure-Rust UAST parser for Dockerfiles and Docker Compose manifests.
#[derive(Debug, Default, Clone, Copy)]
pub struct DockerParser;

fn is_compose_filename(lower_name: &str) -> bool {
    (lower_name.starts_with("docker-compose") || lower_name.starts_with("compose"))
        && (lower_name.ends_with(".yml") || lower_name.ends_with(".yaml"))
}

fn is_dockerfile_name(lower_name: &str) -> bool {
    lower_name == "dockerfile"
        || lower_name.starts_with("dockerfile.")
        || lower_name.ends_with(".dockerfile")
        || lower_name == "containerfile"
        || lower_name.starts_with("containerfile.")
        || lower_name.ends_with(".containerfile")
}

/// Joins backslash-continued lines in a Dockerfile into `(start_line_1based, logical_line)`.
fn logical_docker_lines(source: &str) -> Vec<(u32, String)> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let mut start_line: u32 = 1;
    let mut in_cont = false;

    for (idx, raw) in source.lines().enumerate() {
        let line_no = (idx + 1) as u32;
        let trimmed = raw.trim();
        if !in_cont {
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            start_line = line_no;
            buf.clear();
        }
        if let Some(stripped) = trimmed.strip_suffix('\\') {
            buf.push_str(stripped.trim_end());
            buf.push(' ');
            in_cont = true;
        } else {
            buf.push_str(trimmed);
            out.push((start_line, std::mem::take(&mut buf)));
            in_cont = false;
        }
    }
    if in_cont && !buf.trim().is_empty() {
        out.push((start_line, buf));
    }
    out
}

fn build_dockerfile_uast(source: &str) -> (UastArena, NodeId) {
    let li = LineIndex::new(source);
    let mut arena = UastArena::with_capacity(64);
    let mut doc_children = Vec::new();

    for (line_no, logical) in logical_docker_lines(source) {
        let span = li.span_for_line(line_no);
        let mut parts = logical.split_whitespace();
        let Some(instr) = parts.next() else { continue };
        let rest: Vec<&str> = parts.collect();
        let upper = instr.to_ascii_uppercase();

        match upper.as_str() {
            "FROM" => {
                // Skip optional --platform=...
                let mut iter = rest.iter().copied().filter(|t| !t.starts_with("--"));
                if let Some(image) = iter.next() {
                    let img_slice = li.slice_in_line(source, line_no, image);
                    let mut alias_slice = SourceSlice::EMPTY;
                    if let (Some(as_kw), Some(stage)) = (iter.next(), iter.next())
                        && as_kw.eq_ignore_ascii_case("AS")
                    {
                        alias_slice = li.slice_in_line(source, line_no, stage);
                        let stage_id = arena.alloc(
                            span,
                            NodePayload::TypeDeclaration {
                                kind: TypeSyntaxKind::Struct,
                                name: alias_slice,
                                modifiers: SyntaxModifiers::NONE,
                                annotations: NodeRange::EMPTY,
                                base_types: NodeRange::EMPTY,
                                members: NodeRange::EMPTY,
                            },
                        );
                        doc_children.push(stage_id);
                    }
                    let imp_id = arena.alloc(
                        span,
                        NodePayload::ImportDeclaration {
                            source: img_slice,
                            alias: alias_slice,
                            modifiers: ce_parsers_shared::ce_uast::SyntaxModifiers::NONE,
                            is_reexport: false,
                            is_wildcard: false,
                            specifiers: NodeRange::EMPTY,
                        },
                    );
                    doc_children.push(imp_id);
                }
            }
            "EXPOSE" | "ENV" | "ARG" => {
                if let Some(first) = rest.first() {
                    let key = first.split('=').next().unwrap_or(first);
                    let key_slice = li.slice_in_line(source, line_no, key);
                    let mem_id = arena.alloc(
                        span,
                        NodePayload::MemberDeclaration {
                            kind: if upper == "EXPOSE" {
                                MemberSyntaxKind::Property
                            } else {
                                MemberSyntaxKind::Constant
                            },
                            name: key_slice,
                            modifiers: SyntaxModifiers::PUBLIC,
                            type_ref: None,
                            initializer: None,
                            annotations: NodeRange::EMPTY,
                        },
                    );
                    doc_children.push(mem_id);
                }
            }
            "ENTRYPOINT" | "CMD" => {
                let name_slice = li.slice_in_line(source, line_no, instr);
                let fn_id = arena.alloc(
                    span,
                    NodePayload::FunctionDeclaration {
                        kind: FunctionSyntaxKind::Function,
                        name: name_slice,
                        receiver_type: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::PUBLIC,
                        annotations: NodeRange::EMPTY,
                        parameters: NodeRange::EMPTY,
                        return_type: None,
                        body: None,
                    },
                );
                doc_children.push(fn_id);
            }
            "COPY" | "ADD" => {
                for tok in &rest {
                    if let Some(stage) = tok.strip_prefix("--from=") {
                        let st_slice = li.slice_in_line(source, line_no, stage);
                        let imp_id = arena.alloc(
                            span,
                            NodePayload::ImportDeclaration {
                                source: st_slice,
                                alias: SourceSlice::EMPTY,
                                modifiers: ce_parsers_shared::ce_uast::SyntaxModifiers::NONE,
                                is_reexport: false,
                                is_wildcard: false,
                                specifiers: NodeRange::EMPTY,
                            },
                        );
                        doc_children.push(imp_id);
                    }
                }
            }
            "RUN" => {
                if let Some(cmd) = rest.first() {
                    let cmd_slice = li.slice_in_line(source, line_no, cmd);
                    let call_id = arena.alloc(
                        span,
                        NodePayload::CallExpression {
                            kind: CallSyntaxKind::Function,
                            semantics: CallValueSemantics::None,
                            callee: None,
                            receiver: SourceSlice::EMPTY,
                            method: cmd_slice,
                            arguments: NodeRange::EMPTY,
                        },
                    );
                    doc_children.push(call_id);
                }
            }
            _ => {}
        }
    }

    let range = arena.push_children(&doc_children);
    let root = arena.alloc(li.full_span(), NodePayload::Document { children: range });
    (arena, root)
}

fn build_compose_uast(source: &str) -> (UastArena, NodeId) {
    let li = LineIndex::new(source);
    let mut arena = UastArena::with_capacity(64);
    let mut doc_children = Vec::new();

    if let Ok(doc) = serde_yaml::from_str::<Value>(source)
        && let Some(services) = doc.get("services").and_then(Value::as_mapping)
    {
        for (svc_key, svc_val) in services {
            let Some(svc_name) = svc_key.as_str() else { continue };
            let (name_slice, svc_span) = li.find_slice(source, svc_name, 0);
            let hint = svc_span.start_byte as usize;
            let mut members = Vec::new();

            if let Some(img) = svc_val.get("image").and_then(Value::as_str) {
                let (img_slice, img_span) = li.find_slice(source, img, hint);
                let imp = arena.alloc(
                    img_span,
                    NodePayload::ImportDeclaration {
                        source: img_slice,
                        alias: SourceSlice::EMPTY,
                        modifiers: ce_parsers_shared::ce_uast::SyntaxModifiers::NONE,
                        is_reexport: false,
                        is_wildcard: false,
                        specifiers: NodeRange::EMPTY,
                    },
                );
                doc_children.push(imp);
            }

            if let Some(ports) = svc_val.get("ports").and_then(Value::as_sequence) {
                for p in ports {
                    if let Some(ps) = p.as_str() {
                        let (ps_slice, ps_span) = li.find_slice(source, ps, hint);
                        members.push(arena.alloc(
                            ps_span,
                            NodePayload::MemberDeclaration {
                                kind: MemberSyntaxKind::Property,
                                name: ps_slice,
                                modifiers: SyntaxModifiers::PUBLIC,
                                type_ref: None,
                                initializer: None,
                                annotations: NodeRange::EMPTY,
                            },
                        ));
                    }
                }
            }

            if let Some(deps) = svc_val.get("depends_on") {
                let dep_names: Vec<&str> = match deps {
                    Value::Sequence(seq) => seq.iter().filter_map(Value::as_str).collect(),
                    Value::Mapping(map) => map.keys().filter_map(Value::as_str).collect(),
                    _ => Vec::new(),
                };
                for d in dep_names {
                    let (d_slice, d_span) = li.find_slice(source, d, hint);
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

            let mem_range = arena.push_children(&members);
            let svc_node = arena.alloc(
                svc_span,
                NodePayload::TypeDeclaration {
                    kind: TypeSyntaxKind::Struct,
                    name: name_slice,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations: NodeRange::EMPTY,
                    base_types: NodeRange::EMPTY,
                    members: mem_range,
                },
            );
            doc_children.push(svc_node);
        }
    }

    let range = arena.push_children(&doc_children);
    let root = arena.alloc(li.full_span(), NodePayload::Document { children: range });
    (arena, root)
}

impl LanguageParser for DockerParser {
    #[inline]
    fn name(&self) -> &'static str {
        "docker"
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["dockerfile", "containerfile"]
    }

    #[inline]
    fn filenames(&self) -> &'static [&'static str] {
        &[
            "Dockerfile",
            "Containerfile",
            "docker-compose.yml",
            "docker-compose.yaml",
            "compose.yml",
            "compose.yaml",
        ]
    }

    #[inline]
    fn has_path_matcher(&self) -> bool {
        true
    }

    fn matches_path(&self, rel_path: &str) -> bool {
        let fname = rel_path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(rel_path)
            .to_ascii_lowercase();
        is_dockerfile_name(&fname) || is_compose_filename(&fname)
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> Option<(UastArena, NodeId)> {
        let fname = ctx.file_name().to_ascii_lowercase();
        if is_compose_filename(&fname) {
            Some(build_compose_uast(ctx.source))
        } else {
            Some(build_dockerfile_uast(ctx.source))
        }
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let fname = ctx.file_name().to_ascii_lowercase();
        let file_id = ctx.file_id();
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        if is_compose_filename(&fname) {
            parse_compose_graph(ctx, &file_id, &mut pf);
        } else {
            parse_dockerfile_graph(ctx, &file_id, &mut pf);
        }
        Ok(pf)
    }
}

fn parse_dockerfile_graph(ctx: &ParseContext<'_>, file_id: &str, pf: &mut ParsedFile) {
    let mut stage_ids: Vec<(String, String)> = Vec::new();
    let mut current_stage_id: Option<String> = None;
    let mut exposed_ports: Vec<String> = Vec::new();

    for (line_no, logical) in logical_docker_lines(ctx.source) {
        let mut parts = logical.split_whitespace();
        let Some(instr) = parts.next() else { continue };
        let rest: Vec<&str> = parts.collect();
        let upper = instr.to_ascii_uppercase();

        match upper.as_str() {
            "FROM" => {
                let mut iter = rest.iter().copied().filter(|t| !t.starts_with("--"));
                if let Some(image) = iter.next() {
                    let stage_name = match (iter.next(), iter.next()) {
                        (Some(as_kw), Some(st)) if as_kw.eq_ignore_ascii_case("AS") => st.to_owned(),
                        _ => format!("stage_{}", stage_ids.len() + 1),
                    };
                    let res_id = ids::symbol_id(
                        ctx.file_path,
                        NodeKind::Container,
                        &stage_name,
                    );
                    pf.add_node(
                        ExtractedNode::new(&res_id, NodeKind::Container, &stage_name)
                            .with_file_path(ctx.file_path)
                            .with_language("docker")
                            .with_prop("resource_type", "docker_stage")
                            .with_prop("base_image", image)
                            .with_prop("start_line", line_no),
                    );
                    pf.add_edge(ExtractedEdge::new(file_id, &res_id, RelationshipKind::Contains));
                    // Link to earlier stage or external base image
                    if let Some((_, prev_id)) = stage_ids.iter().find(|(n, _)| n == image) {
                        pf.add_edge(ExtractedEdge::new(&res_id, prev_id, RelationshipKind::DependsOn));
                    } else {
                        pf.add_unresolved(
                            UnresolvedRef::new(&res_id, image, RelationshipKind::DependsOn)
                                .with_line(line_no),
                        );
                    }
                    stage_ids.push((stage_name, res_id.clone()));
                    current_stage_id = Some(res_id);
                }
            }
            "EXPOSE" => {
                for p in &rest {
                    exposed_ports.push((*p).to_owned());
                }
            }
            "COPY" => {
                if let Some(cur) = &current_stage_id {
                    for tok in &rest {
                        if let Some(from_stage) = tok.strip_prefix("--from=")
                            && let Some((_, src_id)) = stage_ids.iter().find(|(n, _)| n == from_stage)
                        {
                            pf.add_edge(ExtractedEdge::new(cur, src_id, RelationshipKind::DependsOn));
                        }
                    }
                }
            }
            "ENTRYPOINT" | "CMD" => {
                let cmd_text = rest.join(" ");
                let ep_id = format!("{file_id}:ep:{}:{}", upper.to_ascii_lowercase(), line_no);
                pf.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::EntryPoint, &cmd_text)
                        .with_file_path(ctx.file_path)
                        .with_language("docker")
                        .with_prop("instruction", upper)
                        .with_prop("start_line", line_no),
                );
                let owner = current_stage_id.as_deref().unwrap_or(file_id);
                pf.add_edge(ExtractedEdge::new(owner, &ep_id, RelationshipKind::HasEntrypoint));
            }
            _ => {}
        }
    }

    if !exposed_ports.is_empty()
        && let Some(last_id) = current_stage_id
        && let Some(node) = pf.nodes.iter_mut().find(|n| n.id == last_id)
    {
        node.properties
            .push(("exposed_ports".into(), serde_json::json!(exposed_ports)));
    }
}

fn parse_compose_graph(ctx: &ParseContext<'_>, file_id: &str, pf: &mut ParsedFile) {
    let Ok(doc) = serde_yaml::from_str::<Value>(ctx.source) else { return };
    let Some(services) = doc.get("services").and_then(Value::as_mapping) else { return };

    let mut svc_ids: Vec<(String, String)> = Vec::new();
    for (svc_key, svc_val) in services {
        let Some(svc_name) = svc_key.as_str() else { continue };
        let res_id = ids::symbol_id(ctx.file_path, NodeKind::Container, svc_name);
        let mut node = ExtractedNode::new(&res_id, NodeKind::Container, svc_name)
            .with_file_path(ctx.file_path)
            .with_language("docker")
            .with_prop("resource_type", "compose_service");
        if let Some(img) = svc_val.get("image").and_then(Value::as_str) {
            node = node.with_prop("image", img);
        }
        if let Some(ports) = svc_val.get("ports").and_then(Value::as_sequence) {
            let port_strs: Vec<&str> = ports.iter().filter_map(Value::as_str).collect();
            if !port_strs.is_empty() {
                node = node.with_prop("ports", serde_json::json!(port_strs));
            }
        }
        pf.add_node(node);
        pf.add_edge(ExtractedEdge::new(file_id, &res_id, RelationshipKind::Contains));
        svc_ids.push((svc_name.to_owned(), res_id));
    }

    for (svc_key, svc_val) in services {
        let Some(svc_name) = svc_key.as_str() else { continue };
        let Some((_, from_id)) = svc_ids.iter().find(|(n, _)| n == svc_name) else { continue };
        if let Some(deps) = svc_val.get("depends_on") {
            let dep_names: Vec<&str> = match deps {
                Value::Sequence(seq) => seq.iter().filter_map(Value::as_str).collect(),
                Value::Mapping(map) => map.keys().filter_map(Value::as_str).collect(),
                _ => Vec::new(),
            };
            for dep in dep_names {
                if let Some((_, to_id)) = svc_ids.iter().find(|(n, _)| n == dep) {
                    pf.add_edge(ExtractedEdge::new(from_id, to_id, RelationshipKind::DependsOn));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ce_uast::SyntaxKind;

    #[test]
    fn dockerfile_multistage_emits_uast_and_graph() {
        let src = r#"FROM rust:1.85 AS builder
WORKDIR /app
RUN cargo build --release

FROM debian:bookworm-slim AS runtime
COPY --from=builder /app/target/release/ce /usr/local/bin/ce
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/ce", "serve"]
"#;
        let ctx = ParseContext::new("Dockerfile.prod", src);
        let parser = DockerParser;
        assert!(parser.matches_path("deploy/Dockerfile.prod"));

        let (arena, root) = parser.parse_to_uast(&ctx).expect("Dockerfile UAST");
        assert_eq!(arena.get(root).expect("root").syntax_kind(), SyntaxKind::Document);
        let stages: Vec<&str> = arena
            .nodes
            .iter()
            .filter_map(|n| match n.payload {
                NodePayload::TypeDeclaration { name, .. } => Some(name.as_str(src)),
                _ => None,
            })
            .collect();
        assert_eq!(stages, vec!["builder", "runtime"]);

        let pf = parser.parse(&ctx).expect("parse ok");
        assert_eq!(
            pf.nodes.iter().filter(|n| n.kind == NodeKind::Container).count(),
            2
        );
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::EntryPoint));
        assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::DependsOn));
    }

    #[test]
    fn compose_emits_uast_and_service_deps() {
        let src = r#"services:
  api:
    image: myorg/api:latest
    ports:
      - "8080:8080"
    depends_on:
      - postgres
  postgres:
    image: postgres:16
"#;
        let ctx = ParseContext::new("docker-compose.yml", src);
        let parser = DockerParser;
        let (arena, _root) = parser.parse_to_uast(&ctx).expect("Compose UAST");
        assert!(arena.nodes.iter().any(|n| matches!(
            n.payload,
            NodePayload::TypeDeclaration { name, .. } if name.as_str(src) == "api"
        )));
        let pf = parser.parse(&ctx).expect("parse ok");
        assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::DependsOn));
    }
}
