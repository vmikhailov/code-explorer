//! Pure UAST parser for `Dockerfile` (`Dockerfile*`, `*.dockerfile`, `Containerfile*`)
//! and Docker Compose (`docker-compose*.yml/yaml`, `compose*.yml/yaml`).

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, MemberSyntaxKind, NodeId, NodePayload,
    NodeRange, SourceSlice, SyntaxModifiers, TypeSyntaxKind, UastArena,
};
use serde_yaml::Value;

use crate::uast_util::{LineIndex, make_tag_ann};

pub const ID: ParserId = ParserId("docker");

/// Pure-Rust UAST parser for Dockerfiles and Docker Compose manifests.
#[derive(Debug, Default, Clone, Copy)]
pub struct DockerParser;

impl FileParser for DockerParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["dockerfile", "containerfile"]
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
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
    fn has_path_matcher(&self) -> Option<bool> {
        Some(true)
    }

    fn matches_path(&self, rel_path: &str) -> bool {
        let fname = rel_path.rsplit(['/', '\\']).next().unwrap_or(rel_path);
        is_dockerfile_name_ci(fname) || is_compose_filename_ci(fname)
    }

    #[inline]
    fn extraction_policy(
        &self,
        _ctx: &ce_parser_sdk::ExtractionContext<'_>,
    ) -> ce_parser_sdk::ExtractionPolicy {
        ce_parser_sdk::ExtractionPolicy::INFRA_DECLARATIVE
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let fname = ctx.file_name().to_ascii_lowercase();
        if is_compose_filename(&fname) {
            Ok(build_compose_uast(ctx.source))
        } else {
            Ok(build_dockerfile_uast(ctx.source))
        }
    }
}

fn is_compose_filename(lower_name: &str) -> bool {
    (lower_name.starts_with("docker-compose") || lower_name.starts_with("compose"))
        && (lower_name.ends_with(".yml") || lower_name.ends_with(".yaml"))
}

#[inline]
fn starts_with_ci(s: &str, prefix_lower: &[u8]) -> bool {
    s.len() >= prefix_lower.len() && s.as_bytes()[..prefix_lower.len()].eq_ignore_ascii_case(prefix_lower)
}

#[inline]
fn ends_with_ci(s: &str, suffix_lower: &[u8]) -> bool {
    s.len() >= suffix_lower.len()
        && s.as_bytes()[s.len() - suffix_lower.len()..].eq_ignore_ascii_case(suffix_lower)
}

#[inline]
fn is_compose_filename_ci(fname: &str) -> bool {
    (starts_with_ci(fname, b"docker-compose") || starts_with_ci(fname, b"compose"))
        && (ends_with_ci(fname, b".yml") || ends_with_ci(fname, b".yaml"))
}

#[inline]
fn is_dockerfile_name_ci(fname: &str) -> bool {
    fname.eq_ignore_ascii_case("dockerfile")
        || starts_with_ci(fname, b"dockerfile.")
        || ends_with_ci(fname, b".dockerfile")
        || fname.eq_ignore_ascii_case("containerfile")
        || starts_with_ci(fname, b"containerfile.")
        || ends_with_ci(fname, b".containerfile")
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
    let mut stage_idx: usize = 0;

    // Group stage members per FROM block so semantics hooks know stage ownership cleanly.
    struct PendingStage {
        span: ce_uast::TextSpan,
        name_slice: SourceSlice,
        base_image: String,
        members: Vec<NodeId>,
        anns: Vec<NodeId>,
    }

    let mut current_stage: Option<PendingStage> = None;

    let flush_stage =
        |arena: &mut UastArena, cur: &mut Option<PendingStage>, out: &mut Vec<NodeId>| {
            if let Some(mut st) = cur.take() {
                let stage_ann = make_tag_ann(arena, st.span, "docker:stage", &[&st.base_image]);
                st.anns.insert(0, stage_ann);
                let annotations = arena.push_children(&st.anns);
                let members = arena.push_children(&st.members);
                let tid = arena.alloc(
                    st.span,
                    NodePayload::TypeDeclaration {
                        kind: TypeSyntaxKind::Struct,
                        name: st.name_slice,
                        modifiers: SyntaxModifiers::PUBLIC,
                        annotations,
                        base_types: NodeRange::EMPTY,
                        members,
                    },
                );
                arena.set_parents(annotations, tid);
                arena.set_parents(members, tid);
                out.push(tid);
            }
        };

    for (line_no, logical) in logical_docker_lines(source) {
        let span = li.span_for_line(line_no);
        let mut parts = logical.split_whitespace();
        let Some(instr) = parts.next() else {
            continue;
        };
        let rest: Vec<&str> = parts.collect();
        let upper = instr.to_ascii_uppercase();

        match upper.as_str() {
            "FROM" => {
                flush_stage(&mut arena, &mut current_stage, &mut doc_children);
                let mut iter = rest.iter().copied().filter(|t| !t.starts_with("--"));
                if let Some(image) = iter.next() {
                    stage_idx += 1;
                    let img_slice = li.slice_in_line(source, line_no, image);
                    let mut alias_slice = SourceSlice::EMPTY;
                    let name_slice = if let (Some(as_kw), Some(stage)) = (iter.next(), iter.next())
                        && as_kw.eq_ignore_ascii_case("AS")
                    {
                        alias_slice = li.slice_in_line(source, line_no, stage);
                        alias_slice
                    } else {
                        arena.intern_str(&format!("stage_{stage_idx}"))
                    };
                    let imp_id = arena.alloc(
                        span,
                        NodePayload::ImportDeclaration {
                            source: img_slice,
                            alias: alias_slice,
                            modifiers: SyntaxModifiers::NONE,
                            is_reexport: false,
                            is_wildcard: false,
                            specifiers: NodeRange::EMPTY,
                        },
                    );
                    doc_children.push(imp_id);
                    current_stage = Some(PendingStage {
                        span,
                        name_slice,
                        base_image: image.to_owned(),
                        members: Vec::new(),
                        anns: Vec::new(),
                    });
                }
            }
            "EXPOSE" => {
                for &port in &rest {
                    let key_slice = li.slice_in_line(source, line_no, port);
                    let ann = make_tag_ann(&mut arena, span, "docker:expose", &[port]);
                    let annotations = arena.push_children(&[ann]);
                    let mem_id = arena.alloc(
                        span,
                        NodePayload::MemberDeclaration {
                            kind: MemberSyntaxKind::Property,
                            name: key_slice,
                            modifiers: SyntaxModifiers::PUBLIC,
                            type_ref: None,
                            initializer: None,
                            annotations,
                        },
                    );
                    arena.set_parents(annotations, mem_id);
                    if let Some(ref mut st) = current_stage {
                        st.members.push(mem_id);
                    } else {
                        doc_children.push(mem_id);
                    }
                }
            }
            "ENV" | "ARG" => {
                if let Some(first) = rest.first() {
                    let key = first.split('=').next().unwrap_or(first);
                    let key_slice = li.slice_in_line(source, line_no, key);
                    let mem_id = arena.alloc(
                        span,
                        NodePayload::MemberDeclaration {
                            kind: MemberSyntaxKind::Constant,
                            name: key_slice,
                            modifiers: SyntaxModifiers::PUBLIC,
                            type_ref: None,
                            initializer: None,
                            annotations: NodeRange::EMPTY,
                        },
                    );
                    if let Some(ref mut st) = current_stage {
                        st.members.push(mem_id);
                    } else {
                        doc_children.push(mem_id);
                    }
                }
            }
            "ENTRYPOINT" | "CMD" => {
                let name_slice = li.slice_in_line(source, line_no, instr);
                let cmd_text = rest.join(" ");
                let ann = make_tag_ann(&mut arena, span, "docker:entrypoint", &[&upper, &cmd_text]);
                let annotations = arena.push_children(&[ann]);
                let fn_id = arena.alloc(
                    span,
                    NodePayload::FunctionDeclaration {
                        kind: FunctionSyntaxKind::Function,
                        name: name_slice,
                        receiver_type: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::PUBLIC,
                        annotations,
                        parameters: NodeRange::EMPTY,
                        return_type: None,
                        body: None,
                    },
                );
                arena.set_parents(annotations, fn_id);
                if let Some(ref mut st) = current_stage {
                    st.members.push(fn_id);
                } else {
                    doc_children.push(fn_id);
                }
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
                                modifiers: SyntaxModifiers::NONE,
                                is_reexport: false,
                                is_wildcard: false,
                                specifiers: NodeRange::EMPTY,
                            },
                        );
                        doc_children.push(imp_id);
                        if let Some(ref mut st) = current_stage {
                            st.anns
                                .push(make_tag_ann(&mut arena, span, "docker:copy_from", &[stage]));
                        }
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
                    if let Some(ref mut st) = current_stage {
                        st.members.push(call_id);
                    } else {
                        doc_children.push(call_id);
                    }
                }
            }
            _ => {}
        }
    }

    flush_stage(&mut arena, &mut current_stage, &mut doc_children);

    let range = arena.push_children(&doc_children);
    let root = arena.alloc(li.full_span(), NodePayload::Document { children: range });
    arena.set_parents(range, root);
    arena.root = Some(root);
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
            let Some(svc_name) = svc_key.as_str() else {
                continue;
            };
            let (name_slice, svc_span) = li.find_slice(source, svc_name, 0);
            let hint = svc_span.start_byte as usize;
            let mut members = Vec::new();
            let mut anns = Vec::new();

            let image_str = svc_val.get("image").and_then(Value::as_str).unwrap_or("");
            anns.push(make_tag_ann(
                &mut arena,
                svc_span,
                "docker:compose_service",
                &[image_str],
            ));

            if let Some(build_val) = svc_val.get("build") {
                let (build_ctx, dockerfile) = match build_val {
                    Value::String(s) => (s.as_str(), ""),
                    Value::Mapping(map) => (
                        map.get(Value::String("context".into()))
                            .and_then(Value::as_str)
                            .unwrap_or(""),
                        map.get(Value::String("dockerfile".into()))
                            .and_then(Value::as_str)
                            .unwrap_or(""),
                    ),
                    _ => ("", ""),
                };
                if !build_ctx.is_empty() || !dockerfile.is_empty() {
                    anns.push(make_tag_ann(
                        &mut arena,
                        svc_span,
                        "docker:build",
                        &[build_ctx, dockerfile],
                    ));
                }
            }

            if !image_str.is_empty() {
                let (img_slice, img_span) = li.find_slice(source, image_str, hint);
                doc_children.push(arena.alloc(
                    img_span,
                    NodePayload::ImportDeclaration {
                        source: img_slice,
                        alias: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::NONE,
                        is_reexport: false,
                        is_wildcard: false,
                        specifiers: NodeRange::EMPTY,
                    },
                ));
            }

            if let Some(ports) = svc_val.get("ports").and_then(Value::as_sequence) {
                for p in ports {
                    if let Some(ps) = p.as_str() {
                        let (ps_slice, ps_span) = li.find_slice(source, ps, hint);
                        let p_ann = make_tag_ann(&mut arena, ps_span, "docker:port", &[ps]);
                        let p_anns = arena.push_children(&[p_ann]);
                        let mid = arena.alloc(
                            ps_span,
                            NodePayload::MemberDeclaration {
                                kind: MemberSyntaxKind::Property,
                                name: ps_slice,
                                modifiers: SyntaxModifiers::PUBLIC,
                                type_ref: None,
                                initializer: None,
                                annotations: p_anns,
                            },
                        );
                        arena.set_parents(p_anns, mid);
                        members.push(mid);
                    }
                }
            }

            if let Some(env_val) = svc_val.get("environment") {
                let mut seen_hosts: Vec<String> = Vec::new();
                let mut record_env_url = |val_str: &str| {
                    let v = val_str.trim().trim_matches(|c| c == '"' || c == '\'');
                    let Some(scheme_pos) = v.find("://") else {
                        return;
                    };
                    let scheme = &v[..scheme_pos];
                    if !matches!(
                        scheme.to_ascii_lowercase().as_str(),
                        "http" | "https" | "grpc" | "grpcs" | "ws" | "wss"
                    ) {
                        return;
                    }
                    let after_scheme = &v[scheme_pos + 3..];
                    let authority = after_scheme
                        .split(['/', '?', '#'])
                        .next()
                        .unwrap_or("");
                    let host_port = authority.rsplit('@').next().unwrap_or(authority);
                    let host = host_port
                        .split(':')
                        .next()
                        .unwrap_or("")
                        .trim()
                        .to_ascii_lowercase();
                    if host.is_empty()
                        || host == "localhost"
                        || host == "127.0.0.1"
                        || host == "0.0.0.0"
                        || host.contains('$')
                        || host.contains('{')
                        || host.contains('%')
                    {
                        return;
                    }
                    if !seen_hosts.contains(&host) {
                        seen_hosts.push(host);
                    }
                };
                match env_val {
                    Value::Sequence(seq) => {
                        for item in seq {
                            if let Some(s) = item.as_str()
                                && let Some((_, val)) = s.split_once('=')
                            {
                                record_env_url(val);
                            }
                        }
                    }
                    Value::Mapping(map) => {
                        for (_, v) in map {
                            if let Some(s) = v.as_str() {
                                record_env_url(s);
                            }
                        }
                    }
                    _ => {}
                }
                for host in &seen_hosts {
                    anns.push(make_tag_ann(&mut arena, svc_span, "docker:env_host", &[host]));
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
                    anns.push(make_tag_ann(&mut arena, d_span, "docker:depends_on", &[d]));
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

            let annotations = arena.push_children(&anns);
            let mem_range = arena.push_children(&members);
            let svc_node = arena.alloc(
                svc_span,
                NodePayload::TypeDeclaration {
                    kind: TypeSyntaxKind::Struct,
                    name: name_slice,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations,
                    base_types: NodeRange::EMPTY,
                    members: mem_range,
                },
            );
            arena.set_parents(annotations, svc_node);
            arena.set_parents(mem_range, svc_node);
            doc_children.push(svc_node);
        }
    }

    let range = arena.push_children(&doc_children);
    let root = arena.alloc(li.full_span(), NodePayload::Document { children: range });
    arena.set_parents(range, root);
    arena.root = Some(root);
    (arena, root)
}
