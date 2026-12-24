//! Pure UAST parser for reverse-proxy, load-balancer, and API-gateway configurations:
//! Nginx (`nginx.conf`, `**/nginx/**/*.conf`, `**/conf.d/*.conf`, `**/sites-{available,enabled}/*`),
//! HAProxy (`haproxy.cfg`, `*haproxy*.cfg/conf`),
//! Envoy (`envoy.yaml/yml`, `envoy-*.yaml/yml`, `**/envoy/**/*.yaml/yml`),
//! and Traefik (`traefik.yml/yaml/toml`, `traefik-*.yml/yaml/toml`, `**/traefik/**/*`).

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId};
use ce_uast::{
    FunctionSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange, SourceSlice,
    SyntaxModifiers, TypeSyntaxKind, UastArena,
};
use rustc_hash::FxHashMap;
use serde_yaml::Value;

use crate::uast_util::{LineIndex, make_tag_ann, yaml_path};

pub const ID: ParserId = ParserId("reverse_proxy");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProxyKind {
    Nginx,
    HaProxy,
    Envoy,
    Traefik,
}

impl ProxyKind {
    #[inline]
    const fn as_str(self) -> &'static str {
        match self {
            Self::Nginx => "nginx",
            Self::HaProxy => "haproxy",
            Self::Envoy => "envoy",
            Self::Traefik => "traefik",
        }
    }
}

/// Pure-Rust UAST parser for Nginx, HAProxy, Envoy, and Traefik reverse-proxy configs.
#[derive(Debug, Default, Clone, Copy)]
pub struct ReverseProxyParser;

impl FileParser for ReverseProxyParser {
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
            "nginx.conf",
            "haproxy.cfg",
            "envoy.yaml",
            "envoy.yml",
            "traefik.yml",
            "traefik.yaml",
            "traefik.toml",
        ]
    }

    #[inline]
    fn has_path_matcher(&self) -> Option<bool> {
        Some(true)
    }

    fn matches_path(&self, rel_path: &str) -> bool {
        detect_proxy_kind(rel_path).is_some()
    }

    #[inline]
    fn extraction_policy(
        &self,
        _ctx: &ce_parser_sdk::ExtractionContext<'_>,
    ) -> ce_parser_sdk::ExtractionPolicy {
        ce_parser_sdk::ExtractionPolicy::INFRA_DECLARATIVE
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let kind = detect_proxy_kind(ctx.file_path).unwrap_or(ProxyKind::Nginx);
        Ok(build_reverse_proxy_uast(ctx.source, ctx.file_path, kind))
    }
}

fn contains_ascii_ci(haystack: &str, needle_lower: &[u8]) -> bool {
    let hb = haystack.as_bytes();
    hb.len() >= needle_lower.len()
        && hb
            .windows(needle_lower.len())
            .any(|w| w.eq_ignore_ascii_case(needle_lower))
}

#[inline]
fn ends_with_ascii_ci(s: &str, suffix_lower: &[u8]) -> bool {
    let sb = s.as_bytes();
    sb.len() >= suffix_lower.len()
        && sb[sb.len() - suffix_lower.len()..].eq_ignore_ascii_case(suffix_lower)
}

fn detect_proxy_kind(rel_path: &str) -> Option<ProxyKind> {
    // Fast zero-alloc reject for unrelated source/asset extensions unless under sites-{available,enabled}.
    let fname_raw = rel_path.rsplit(['/', '\\']).next().unwrap_or(rel_path);
    let has_proxy_ext = ends_with_ascii_ci(fname_raw, b".conf")
        || ends_with_ascii_ci(fname_raw, b".cfg")
        || ends_with_ascii_ci(fname_raw, b".nginx")
        || ends_with_ascii_ci(fname_raw, b".yaml")
        || ends_with_ascii_ci(fname_raw, b".yml")
        || ends_with_ascii_ci(fname_raw, b".toml");
    if !has_proxy_ext
        && !contains_ascii_ci(rel_path, b"sites-available")
        && !contains_ascii_ci(rel_path, b"sites-enabled")
    {
        return None;
    }
    let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
    let fname = lower.rsplit('/').next().unwrap_or(&lower);
    let is_yaml = fname.ends_with(".yaml") || fname.ends_with(".yml");
    let is_toml = fname.ends_with(".toml");

    // 1. Exact filenames first.
    match fname {
        "nginx.conf" => return Some(ProxyKind::Nginx),
        "haproxy.cfg" => return Some(ProxyKind::HaProxy),
        "envoy.yaml" | "envoy.yml" => return Some(ProxyKind::Envoy),
        "traefik.yml" | "traefik.yaml" | "traefik.toml" => return Some(ProxyKind::Traefik),
        _ => {}
    }

    // 2. HAProxy
    if (fname.contains("haproxy")
        || lower.contains("/haproxy/")
        || lower.starts_with("haproxy/"))
        && (fname.ends_with(".cfg") || fname.ends_with(".conf"))
    {
        return Some(ProxyKind::HaProxy);
    }

    // 3. Nginx
    if fname.ends_with(".nginx") {
        return Some(ProxyKind::Nginx);
    }
    let in_nginx_dir = lower.contains("/nginx/")
        || lower.starts_with("nginx/")
        || lower.contains("/conf.d/")
        || lower.starts_with("conf.d/");
    let in_sites_dir = lower.contains("/sites-available/")
        || lower.starts_with("sites-available/")
        || lower.contains("/sites-enabled/")
        || lower.starts_with("sites-enabled/");
    if in_nginx_dir && fname.ends_with(".conf") {
        return Some(ProxyKind::Nginx);
    }
    if in_sites_dir {
        let ext = fname.rsplit_once('.').map(|(_, e)| e);
        let skip = matches!(
            ext,
            Some("md" | "txt" | "bak" | "sh" | "yml" | "yaml" | "json" | "toml" | "py" | "js" | "ts")
        );
        if !skip && !fname.is_empty() && !fname.starts_with('.') {
            return Some(ProxyKind::Nginx);
        }
    }

    // 4. Envoy & Traefik (skip K8s manifests like `k8s/traefik-deployment.yaml`).
    let in_k8s_dir = lower.split('/').any(|seg| {
        matches!(
            seg,
            "k8s" | "kubernetes" | "helm" | "charts" | "manifests" | "kustomize"
        )
    });
    if is_yaml
        && !in_k8s_dir
        && (fname.starts_with("envoy-")
            || fname.starts_with("envoy.")
            || lower.contains("/envoy/")
            || lower.starts_with("envoy/"))
    {
        return Some(ProxyKind::Envoy);
    }
    if (is_yaml || is_toml)
        && (!in_k8s_dir || is_toml)
        && (fname.starts_with("traefik-")
            || fname.starts_with("traefik.")
            || lower.contains("/traefik/")
            || lower.starts_with("traefik/"))
    {
        return Some(ProxyKind::Traefik);
    }

    None
}

// ---------------------------------------------------------------------------
// Intermediate proxy model (canonicalized across Nginx / HAProxy / Envoy / Traefik)
// ---------------------------------------------------------------------------

struct ProxyUpstream {
    name: String,
    servers: Vec<String>,
    line: u32,
}

#[derive(Debug)]
struct ProxyRoute {
    path: String,
    host: String,
    target: String,
    protocol: &'static str,
    line: u32,
}

struct ProxyIngress {
    name: String,
    host: String,
    port: String,
    routes: Vec<ProxyRoute>,
    direct_servers: Vec<String>,
    line: u32,
}

#[derive(Default)]
struct ProxyModel {
    upstreams: Vec<ProxyUpstream>,
    ingresses: Vec<ProxyIngress>,
}

fn build_reverse_proxy_uast(source: &str, rel_path: &str, kind: ProxyKind) -> (UastArena, NodeId) {
    let li = LineIndex::new(source);
    let mut arena = UastArena::with_capacity(64);
    let mut model = ProxyModel::default();

    match kind {
        ProxyKind::Nginx => parse_nginx(source, &mut model),
        ProxyKind::HaProxy => parse_haproxy(source, &mut model),
        ProxyKind::Envoy => parse_envoy(source, &mut model),
        ProxyKind::Traefik => parse_traefik(source, rel_path, &mut model),
    }

    let kind_str = kind.as_str();
    let mut doc_children = Vec::new();

    for up in &model.upstreams {
        let span = li.span_for_line(up.line.max(1));
        let name_slice = slice_or_intern(&mut arena, &li, source, up.line, &up.name);
        let mut anns = vec![make_tag_ann(&mut arena, span, "proxy:upstream", &[kind_str])];
        let mut members = Vec::new();
        for srv in &up.servers {
            anns.push(make_tag_ann(&mut arena, span, "proxy:server", &[srv]));
            let srv_slice = arena.intern_str(srv);
            members.push(arena.alloc(
                span,
                NodePayload::MemberDeclaration {
                    kind: MemberSyntaxKind::Field,
                    name: srv_slice,
                    modifiers: SyntaxModifiers::PUBLIC,
                    type_ref: None,
                    initializer: None,
                    annotations: NodeRange::EMPTY,
                },
            ));
        }
        let annotations = arena.push_children(&anns);
        let mem_range = arena.push_children(&members);
        let tid = arena.alloc(
            span,
            NodePayload::TypeDeclaration {
                kind: TypeSyntaxKind::Struct,
                name: name_slice,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations,
                base_types: NodeRange::EMPTY,
                members: mem_range,
            },
        );
        arena.set_parents(annotations, tid);
        arena.set_parents(mem_range, tid);
        doc_children.push(tid);
    }

    for ing in &model.ingresses {
        let span = li.span_for_line(ing.line.max(1));
        let name_slice = slice_or_intern(&mut arena, &li, source, ing.line, &ing.name);
        let mut anns = vec![make_tag_ann(
            &mut arena,
            span,
            "proxy:ingress",
            &[kind_str, &ing.host, &ing.port],
        )];
        for srv in &ing.direct_servers {
            anns.push(make_tag_ann(&mut arena, span, "proxy:server", &[srv]));
        }

        let mut route_nodes = Vec::new();
        for rt in &ing.routes {
            let rspan = li.span_for_line(rt.line.max(1));
            let rlabel = if rt.path.is_empty() { "/" } else { &rt.path };
            let rslice = arena.intern_str(rlabel);
            let mut ranns = vec![make_tag_ann(
                &mut arena,
                rspan,
                "proxy:route",
                &[kind_str, rlabel, &rt.target, rt.protocol],
            )];
            let host = if !rt.host.is_empty() {
                &rt.host
            } else {
                &ing.host
            };
            if !host.is_empty() {
                ranns.push(make_tag_ann(&mut arena, rspan, "proxy:host", &[host]));
            }
            let r_annotations = arena.push_children(&ranns);
            let fid = arena.alloc(
                rspan,
                NodePayload::FunctionDeclaration {
                    kind: FunctionSyntaxKind::Function,
                    name: rslice,
                    receiver_type: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations: r_annotations,
                    parameters: NodeRange::EMPTY,
                    return_type: None,
                    body: None,
                },
            );
            arena.set_parents(r_annotations, fid);
            route_nodes.push(fid);
        }

        let annotations = arena.push_children(&anns);
        let mem_range = arena.push_children(&route_nodes);
        let tid = arena.alloc(
            span,
            NodePayload::TypeDeclaration {
                kind: TypeSyntaxKind::Struct,
                name: name_slice,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations,
                base_types: NodeRange::EMPTY,
                members: mem_range,
            },
        );
        arena.set_parents(annotations, tid);
        arena.set_parents(mem_range, tid);
        doc_children.push(tid);
    }

    let range = arena.push_children(&doc_children);
    let root = arena.alloc(li.full_span(), NodePayload::Document { children: range });
    arena.set_parents(range, root);
    arena.root = Some(root);
    (arena, root)
}

fn slice_or_intern(
    arena: &mut UastArena,
    li: &LineIndex,
    source: &str,
    line_1based: u32,
    text: &str,
) -> SourceSlice {
    if text.is_empty() {
        return SourceSlice::EMPTY;
    }
    let (start, end) = li.line_range(line_1based.max(1));
    if let Some(rel) = source.get(start..end).and_then(|l| l.find(text)) {
        SourceSlice::new(start + rel, start + rel + text.len())
    } else {
        arena.intern_str(text)
    }
}

// ---------------------------------------------------------------------------
// 1. Nginx parser (brace-aware directive tokenizer)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum NginxTok {
    Word(String, u32),
    LBrace(u32),
    RBrace,
    Semi,
}

fn tokenize_nginx(source: &str) -> Vec<NginxTok> {
    let mut toks = Vec::new();
    let bytes = source.as_bytes();
    let mut i = 0usize;
    let mut line: u32 = 1;

    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b'\n' => {
                line += 1;
                i += 1;
            }
            b' ' | b'\t' | b'\r' => {
                i += 1;
            }
            b'#' => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'{' => {
                toks.push(NginxTok::LBrace(line));
                i += 1;
            }
            b'}' => {
                toks.push(NginxTok::RBrace);
                i += 1;
            }
            b';' => {
                toks.push(NginxTok::Semi);
                i += 1;
            }
            b'"' | b'\'' => {
                let quote = b;
                let start_line = line;
                i += 1;
                let mut buf = String::new();
                while i < bytes.len() && bytes[i] != quote {
                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        i += 1;
                    }
                    if bytes[i] == b'\n' {
                        line += 1;
                    }
                    if let Some(ch) = source[i..].chars().next() {
                        buf.push(ch);
                        i += ch.len_utf8();
                    } else {
                        break;
                    }
                }
                if i < bytes.len() && bytes[i] == quote {
                    i += 1;
                }
                toks.push(NginxTok::Word(buf, start_line));
            }
            _ => {
                let start = i;
                let start_line = line;
                while i < bytes.len()
                    && !matches!(
                        bytes[i],
                        b' ' | b'\t' | b'\r' | b'\n' | b'{' | b'}' | b';' | b'#'
                    )
                {
                    i += 1;
                }
                toks.push(NginxTok::Word(source[start..i].to_owned(), start_line));
            }
        }
    }
    toks
}

#[derive(Debug)]
enum NginxScope {
    Root,
    Upstream {
        name: String,
        servers: Vec<String>,
        line: u32,
    },
    Server {
        hosts: Vec<String>,
        port: String,
        routes: Vec<ProxyRoute>,
        line: u32,
    },
    Location {
        path: String,
        target: String,
        protocol: &'static str,
        is_ws: bool,
        line: u32,
    },
    Other,
}

fn parse_nginx(source: &str, model: &mut ProxyModel) {
    let toks = tokenize_nginx(source);
    let mut stack: Vec<NginxScope> = vec![NginxScope::Root];
    let mut cur_words: Vec<(String, u32)> = Vec::new();
    let mut server_counter = 0usize;
    let mut standalone_routes: Vec<ProxyRoute> = Vec::new();

    for tok in toks {
        match tok {
            NginxTok::Word(w, line) => cur_words.push((w, line)),
            NginxTok::Semi => {
                if !cur_words.is_empty() {
                    handle_nginx_stmt(&cur_words, &mut stack);
                    cur_words.clear();
                }
            }
            NginxTok::LBrace(line) => {
                let kw = cur_words
                    .first()
                    .map(|(w, _)| w.as_str())
                    .unwrap_or("");
                let kw_line = cur_words.first().map(|(_, l)| *l).unwrap_or(line);
                let next_scope = match kw {
                    "upstream" => {
                        let name = cur_words
                            .get(1)
                            .map(|(w, _)| w.clone())
                            .unwrap_or_default();
                        NginxScope::Upstream {
                            name,
                            servers: Vec::new(),
                            line: kw_line,
                        }
                    }
                    "server" => NginxScope::Server {
                        hosts: Vec::new(),
                        port: String::new(),
                        routes: Vec::new(),
                        line: kw_line,
                    },
                    "location" => {
                        let path = extract_nginx_location_path(&cur_words);
                        NginxScope::Location {
                            path,
                            target: String::new(),
                            protocol: "http",
                            is_ws: false,
                            line: kw_line,
                        }
                    }
                    _ => NginxScope::Other,
                };
                stack.push(next_scope);
                cur_words.clear();
            }
            NginxTok::RBrace => {
                if !cur_words.is_empty() {
                    handle_nginx_stmt(&cur_words, &mut stack);
                    cur_words.clear();
                }
                if stack.len() <= 1 {
                    continue;
                }
                let Some(popped) = stack.pop() else {
                    continue;
                };
                match popped {
                    NginxScope::Upstream {
                        name,
                        servers,
                        line,
                    } if !name.is_empty() => {
                        model.upstreams.push(ProxyUpstream {
                            name,
                            servers,
                            line,
                        });
                    }
                    NginxScope::Location {
                        path,
                        target,
                        protocol,
                        is_ws,
                        line,
                    } if !target.is_empty() => {
                        let final_proto = if is_ws && protocol == "http" {
                            "ws"
                        } else {
                            protocol
                        };
                        let route = ProxyRoute {
                            path,
                            host: String::new(),
                            target,
                            protocol: final_proto,
                            line,
                        };
                        // Attach to nearest enclosing Server, or collect as standalone (conf.d snippet).
                        let mut attached = false;
                        for scope in stack.iter_mut().rev() {
                            if let NginxScope::Server { routes, .. } = scope {
                                routes.push(route.clone_route());
                                attached = true;
                                break;
                            }
                        }
                        if !attached {
                            standalone_routes.push(route);
                        }
                    }
                    NginxScope::Server {
                        hosts,
                        port,
                        routes,
                        line,
                    } => {
                        server_counter += 1;
                        let primary_host = hosts
                            .iter()
                            .find(|h| *h != "_" && *h != "*")
                            .cloned()
                            .unwrap_or_default();
                        let name = if !primary_host.is_empty() {
                            primary_host.clone()
                        } else if !port.is_empty() {
                            format!("nginx:{port}")
                        } else {
                            format!("nginx_server_{server_counter}")
                        };
                        if !routes.is_empty() || !primary_host.is_empty() || !port.is_empty() {
                            model.ingresses.push(ProxyIngress {
                                name,
                                host: primary_host,
                                port,
                                routes,
                                direct_servers: Vec::new(),
                                line,
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    if !standalone_routes.is_empty() {
        let line = standalone_routes.first().map(|r| r.line).unwrap_or(1);
        model.ingresses.push(ProxyIngress {
            name: "nginx_locations".to_owned(),
            host: String::new(),
            port: String::new(),
            routes: standalone_routes,
            direct_servers: Vec::new(),
            line,
        });
    }
}

impl ProxyRoute {
    fn clone_route(&self) -> Self {
        Self {
            path: self.path.clone(),
            host: self.host.clone(),
            target: self.target.clone(),
            protocol: self.protocol,
            line: self.line,
        }
    }
}

fn extract_nginx_location_path(words: &[(String, u32)]) -> String {
    // location [= | ~ | ~* | ^~] /path
    match words.get(1).map(|(w, _)| w.as_str()) {
        Some("=" | "~" | "~*" | "^~") => words
            .get(2)
            .map(|(w, _)| w.clone())
            .unwrap_or_else(|| "/".to_owned()),
        Some(p) => p.to_owned(),
        None => "/".to_owned(),
    }
}

fn handle_nginx_stmt(words: &[(String, u32)], stack: &mut [NginxScope]) {
    let Some((kw, _)) = words.first() else {
        return;
    };
    let kw_lower = kw.to_ascii_lowercase();

    match stack.last_mut() {
        Some(NginxScope::Upstream { servers, .. }) if kw_lower == "server" => {
            if let Some((addr, _)) = words.get(1)
                && !addr.is_empty()
                && !addr.starts_with("unix:")
            {
                servers.push(addr.clone());
            }
        }
        Some(NginxScope::Server { hosts, port, .. }) => match kw_lower.as_str() {
            "server_name" => {
                for (h, _) in words.iter().skip(1) {
                    if !h.is_empty() {
                        hosts.push(h.clone());
                    }
                }
            }
            "listen" if port.is_empty() => {
                if let Some((p, _)) = words.get(1) {
                    *port = p.clone();
                }
            }
            _ => {}
        },
        Some(NginxScope::Location {
            target,
            protocol,
            is_ws,
            ..
        }) => match kw_lower.as_str() {
            "proxy_pass" => {
                if let Some((t, _)) = words.get(1) {
                    *target = t.clone();
                    *protocol = if t.starts_with("grpc://") || t.starts_with("grpcs://") {
                        "grpc"
                    } else {
                        "http"
                    };
                }
            }
            "grpc_pass" => {
                if let Some((t, _)) = words.get(1) {
                    *target = t.clone();
                    *protocol = "grpc";
                }
            }
            "fastcgi_pass" | "uwsgi_pass" | "scgi_pass" => {
                if let Some((t, _)) = words.get(1) {
                    *target = t.clone();
                    *protocol = "http";
                }
            }
            "proxy_set_header"
                if words
                    .get(1)
                    .is_some_and(|(h, _)| h.eq_ignore_ascii_case("upgrade")) =>
            {
                *is_ws = true;
            }
            _ => {}
        },
        _ => {
            // Nested `if` inside `location` containing `proxy_pass` / `grpc_pass`:
            if matches!(kw_lower.as_str(), "proxy_pass" | "grpc_pass") {
                for scope in stack.iter_mut().rev() {
                    if let NginxScope::Location {
                        target, protocol, ..
                    } = scope
                        && target.is_empty()
                        && let Some((t, _)) = words.get(1)
                    {
                        *target = t.clone();
                        *protocol = if kw_lower == "grpc_pass" {
                            "grpc"
                        } else {
                            "http"
                        };
                        break;
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 2. HAProxy parser
// ---------------------------------------------------------------------------

enum HaSection {
    None,
    Frontend(ProxyIngress, FxHashMap<String, String>, FxHashMap<String, String>),
    Backend(ProxyUpstream),
    Listen(ProxyIngress),
}

fn parse_haproxy(source: &str, model: &mut ProxyModel) {
    let mut section = HaSection::None;

    let flush = |sec: HaSection, model: &mut ProxyModel| match sec {
        HaSection::Frontend(ing, _, _) => model.ingresses.push(ing),
        HaSection::Backend(up) => model.upstreams.push(up),
        HaSection::Listen(ing) => model.ingresses.push(ing),
        HaSection::None => {}
    };

    for (idx, raw_line) in source.lines().enumerate() {
        let line_no = (idx + 1) as u32;
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let Some(&head) = tokens.first() else {
            continue;
        };
        let head_low = head.to_ascii_lowercase();

        match head_low.as_str() {
            "global" | "defaults" | "userlist" | "resolvers" | "peers" | "mailers" => {
                let prev = std::mem::replace(&mut section, HaSection::None);
                flush(prev, model);
            }
            "frontend" => {
                let prev = std::mem::replace(&mut section, HaSection::None);
                flush(prev, model);
                let name = tokens.get(1).copied().unwrap_or("frontend").to_owned();
                section = HaSection::Frontend(
                    ProxyIngress {
                        name,
                        host: String::new(),
                        port: String::new(),
                        routes: Vec::new(),
                        direct_servers: Vec::new(),
                        line: line_no,
                    },
                    FxHashMap::default(),
                    FxHashMap::default(),
                );
            }
            "backend" => {
                let prev = std::mem::replace(&mut section, HaSection::None);
                flush(prev, model);
                let name = tokens.get(1).copied().unwrap_or("backend").to_owned();
                section = HaSection::Backend(ProxyUpstream {
                    name,
                    servers: Vec::new(),
                    line: line_no,
                });
            }
            "listen" => {
                let prev = std::mem::replace(&mut section, HaSection::None);
                flush(prev, model);
                let name = tokens.get(1).copied().unwrap_or("listen").to_owned();
                section = HaSection::Listen(ProxyIngress {
                    name,
                    host: String::new(),
                    port: String::new(),
                    routes: Vec::new(),
                    direct_servers: Vec::new(),
                    line: line_no,
                });
            }
            _ => match &mut section {
                HaSection::Frontend(ing, acl_paths, acl_hosts) => match head_low.as_str() {
                    "bind" if ing.port.is_empty() => {
                        if let Some(&b) = tokens.get(1) {
                            ing.port = b.to_owned();
                        }
                    }
                    "acl" => {
                        // acl <name> path_beg [-i] /api/orders
                        // acl <name> hdr(host) [-i] api.example.com
                        if let (Some(&acl_name), Some(&criterion)) = (tokens.get(1), tokens.get(2))
                        {
                            let crit_low = criterion.to_ascii_lowercase();
                            let arg = tokens
                                .iter()
                                .skip(3)
                                .find(|t| !t.starts_with('-'))
                                .copied();
                            if let Some(val) = arg {
                                if crit_low.starts_with("path") || crit_low.starts_with("url") {
                                    acl_paths.insert(acl_name.to_owned(), val.to_owned());
                                } else if crit_low.contains("host") {
                                    acl_hosts.insert(acl_name.to_owned(), val.to_owned());
                                }
                            }
                        }
                    }
                    "use_backend" => {
                        if let Some(&bname) = tokens.get(1) {
                            let mut route_path = "/".to_owned();
                            let mut route_host = String::new();
                            if let Some(if_pos) =
                                tokens.iter().position(|t| t.eq_ignore_ascii_case("if"))
                            {
                                for &cond in tokens.iter().skip(if_pos + 1) {
                                    if let Some(p) = acl_paths.get(cond) {
                                        route_path = p.clone();
                                    }
                                    if let Some(h) = acl_hosts.get(cond) {
                                        route_host = h.clone();
                                    }
                                }
                            }
                            ing.routes.push(ProxyRoute {
                                path: route_path,
                                host: route_host,
                                target: bname.to_owned(),
                                protocol: "http",
                                line: line_no,
                            });
                        }
                    }
                    "default_backend" => {
                        if let Some(&bname) = tokens.get(1) {
                            ing.routes.push(ProxyRoute {
                                path: "/".to_owned(),
                                host: String::new(),
                                target: bname.to_owned(),
                                protocol: "http",
                                line: line_no,
                            });
                        }
                    }
                    _ => {}
                },
                HaSection::Backend(up) => {
                    if head_low == "server"
                        && let Some(&addr) = tokens.get(2)
                    {
                        up.servers.push(addr.to_owned());
                    }
                }
                HaSection::Listen(ing) => match head_low.as_str() {
                    "bind" if ing.port.is_empty() => {
                        if let Some(&b) = tokens.get(1) {
                            ing.port = b.to_owned();
                        }
                    }
                    "server" => {
                        if let Some(&addr) = tokens.get(2) {
                            ing.direct_servers.push(addr.to_owned());
                        }
                    }
                    _ => {}
                },
                HaSection::None => {}
            },
        }
    }

    flush(section, model);
}

// ---------------------------------------------------------------------------
// 3. Envoy parser (YAML)
// ---------------------------------------------------------------------------

fn parse_envoy(source: &str, model: &mut ProxyModel) {
    let Ok(doc) = serde_yaml::from_str::<Value>(source) else {
        return;
    };
    let li = LineIndex::new(source);
    let root = doc.get("static_resources").unwrap_or(&doc);
    if root.get("listeners").is_none() && root.get("clusters").is_none() {
        return;
    }

    // Clusters -> upstreams
    if let Some(clusters) = root.get("clusters").and_then(Value::as_sequence) {
        for cluster in clusters {
            let Some(name) = cluster.get("name").and_then(Value::as_str) else {
                continue;
            };
            let (_, span) = li.find_slice(source, name, 0);
            let mut servers = Vec::new();
            if let Some(endpoints) =
                yaml_path(cluster, &["load_assignment", "endpoints"]).and_then(Value::as_sequence)
            {
                for ep in endpoints {
                    if let Some(lbs) = ep.get("lb_endpoints").and_then(Value::as_sequence) {
                        for lb in lbs {
                            if let Some(sock) =
                                yaml_path(lb, &["endpoint", "address", "socket_address"])
                            {
                                push_envoy_socket(sock, &mut servers);
                            }
                        }
                    }
                }
            }
            if let Some(hosts) = cluster.get("hosts").and_then(Value::as_sequence) {
                for h in hosts {
                    if let Some(sock) = h.get("socket_address") {
                        push_envoy_socket(sock, &mut servers);
                    }
                }
            }
            model.upstreams.push(ProxyUpstream {
                name: name.to_owned(),
                servers,
                line: span.start_line + 1,
            });
        }
    }

    // Listeners -> ingresses + routes
    if let Some(listeners) = root.get("listeners").and_then(Value::as_sequence) {
        for (idx, listener) in listeners.iter().enumerate() {
            let lname = listener
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("envoy_listener_{}", idx + 1));
            let (_, lspan) = li.find_slice(source, &lname, 0);
            let port = yaml_path(listener, &["address", "socket_address", "port_value"])
                .and_then(|v| {
                    v.as_u64()
                        .map(|n| n.to_string())
                        .or_else(|| v.as_str().map(str::to_owned))
                })
                .unwrap_or_default();

            let mut routes = Vec::new();
            let mut first_host = String::new();

            if let Some(chains) = listener.get("filter_chains").and_then(Value::as_sequence) {
                for chain in chains {
                    let Some(filters) = chain.get("filters").and_then(Value::as_sequence) else {
                        continue;
                    };
                    for filter in filters {
                        let cfg = filter
                            .get("typed_config")
                            .or_else(|| filter.get("config"));
                        let Some(cfg) = cfg else { continue };
                        let cfg_type = cfg.get("@type").and_then(Value::as_str).unwrap_or("");

                        // HTTP connection manager virtual_hosts
                        if let Some(vhosts) =
                            yaml_path(cfg, &["route_config", "virtual_hosts"])
                                .and_then(Value::as_sequence)
                        {
                            for vh in vhosts {
                                let host = vh
                                    .get("domains")
                                    .and_then(Value::as_sequence)
                                    .and_then(|ds| {
                                        ds.iter()
                                            .filter_map(Value::as_str)
                                            .find(|d| *d != "*")
                                    })
                                    .unwrap_or("")
                                    .to_owned();
                                if first_host.is_empty() && !host.is_empty() {
                                    first_host = host.clone();
                                }
                                let Some(vroutes) = vh.get("routes").and_then(Value::as_sequence)
                                else {
                                    continue;
                                };
                                for r in vroutes {
                                    let m = r.get("match");
                                    let path = m
                                        .and_then(|mv| {
                                            mv.get("prefix")
                                                .or_else(|| mv.get("path"))
                                                .or_else(|| yaml_path(mv, &["safe_regex", "regex"]))
                                                .and_then(Value::as_str)
                                        })
                                        .unwrap_or("/")
                                        .to_owned();
                                    let is_grpc = m.and_then(|mv| mv.get("grpc")).is_some()
                                        || cfg_type.contains("grpc");
                                    let protocol = if is_grpc { "grpc" } else { "http" };
                                    let (_, rspan) =
                                        li.find_slice(source, &path, lspan.start_byte as usize);
                                    if let Some(cluster) =
                                        yaml_path(r, &["route", "cluster"]).and_then(Value::as_str)
                                    {
                                        routes.push(ProxyRoute {
                                            path: path.clone(),
                                            host: host.clone(),
                                            target: cluster.to_owned(),
                                            protocol,
                                            line: rspan.start_line + 1,
                                        });
                                    } else if let Some(wcs) =
                                        yaml_path(r, &["route", "weighted_clusters", "clusters"])
                                            .and_then(Value::as_sequence)
                                    {
                                        for wc in wcs {
                                            if let Some(cname) =
                                                wc.get("name").and_then(Value::as_str)
                                            {
                                                routes.push(ProxyRoute {
                                                    path: path.clone(),
                                                    host: host.clone(),
                                                    target: cname.to_owned(),
                                                    protocol,
                                                    line: rspan.start_line + 1,
                                                });
                                            }
                                        }
                                    }
                                }
                            }
                        } else if let Some(cluster) = cfg.get("cluster").and_then(Value::as_str) {
                            // TCP proxy filter
                            routes.push(ProxyRoute {
                                path: "/".to_owned(),
                                host: String::new(),
                                target: cluster.to_owned(),
                                protocol: "tcp",
                                line: lspan.start_line + 1,
                            });
                        }
                    }
                }
            }

            if !routes.is_empty() || !port.is_empty() {
                model.ingresses.push(ProxyIngress {
                    name: lname,
                    host: first_host,
                    port,
                    routes,
                    direct_servers: Vec::new(),
                    line: lspan.start_line + 1,
                });
            }
        }
    }
}

fn push_envoy_socket(sock: &Value, out: &mut Vec<String>) {
    let Some(addr) = sock.get("address").and_then(Value::as_str) else {
        return;
    };
    let port = sock.get("port_value").and_then(|v| {
        v.as_u64()
            .map(|n| n.to_string())
            .or_else(|| v.as_str().map(str::to_owned))
    });
    if let Some(p) = port {
        out.push(format!("{addr}:{p}"));
    } else {
        out.push(addr.to_owned());
    }
}

// ---------------------------------------------------------------------------
// 4. Traefik parser (YAML & TOML)
// ---------------------------------------------------------------------------

fn parse_traefik(source: &str, rel_path: &str, model: &mut ProxyModel) {
    let doc: Value = if rel_path.to_ascii_lowercase().ends_with(".toml") {
        let Ok(tv) = toml::from_str::<toml::Value>(source) else {
            return;
        };
        let Ok(yv) = serde_yaml::to_value(tv) else {
            return;
        };
        yv
    } else {
        let Ok(yv) = serde_yaml::from_str::<Value>(source) else {
            return;
        };
        yv
    };

    let li = LineIndex::new(source);

    // HTTP services -> upstreams
    if let Some(services) = yaml_path(&doc, &["http", "services"]).and_then(Value::as_mapping) {
        for (sname_val, sval) in services {
            let Some(sname) = sname_val.as_str() else {
                continue;
            };
            let (_, span) = li.find_slice(source, sname, 0);
            let mut servers = Vec::new();
            if let Some(srvs) =
                yaml_path(sval, &["loadBalancer", "servers"]).and_then(Value::as_sequence)
            {
                for srv in srvs {
                    if let Some(u) = srv
                        .get("url")
                        .or_else(|| srv.get("address"))
                        .and_then(Value::as_str)
                    {
                        servers.push(u.to_owned());
                    }
                }
            }
            model.upstreams.push(ProxyUpstream {
                name: sname.to_owned(),
                servers,
                line: span.start_line + 1,
            });
        }
    }

    // HTTP routers -> ingresses
    if let Some(routers) = yaml_path(&doc, &["http", "routers"]).and_then(Value::as_mapping) {
        for (rname_val, rval) in routers {
            let Some(rname) = rname_val.as_str() else {
                continue;
            };
            let (_, span) = li.find_slice(source, rname, 0);
            let rule = rval.get("rule").and_then(Value::as_str).unwrap_or("");
            let service = rval.get("service").and_then(Value::as_str).unwrap_or("");
            let host = extract_traefik_rule_arg(rule, "Host").unwrap_or_default();
            let path = extract_traefik_rule_arg(rule, "PathPrefix")
                .or_else(|| extract_traefik_rule_arg(rule, "Path"))
                .unwrap_or_else(|| "/".to_owned());
            let port = rval
                .get("entryPoints")
                .and_then(Value::as_sequence)
                .and_then(|eps| eps.first())
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();

            let mut routes = Vec::new();
            if !service.is_empty() {
                routes.push(ProxyRoute {
                    path,
                    host: host.clone(),
                    target: service.to_owned(),
                    protocol: "http",
                    line: span.start_line + 1,
                });
            }
            model.ingresses.push(ProxyIngress {
                name: rname.to_owned(),
                host,
                port,
                routes,
                direct_servers: Vec::new(),
                line: span.start_line + 1,
            });
        }
    }

    // TCP services & routers
    if let Some(services) = yaml_path(&doc, &["tcp", "services"]).and_then(Value::as_mapping) {
        for (sname_val, sval) in services {
            let Some(sname) = sname_val.as_str() else {
                continue;
            };
            let (_, span) = li.find_slice(source, sname, 0);
            let mut servers = Vec::new();
            if let Some(srvs) =
                yaml_path(sval, &["loadBalancer", "servers"]).and_then(Value::as_sequence)
            {
                for srv in srvs {
                    if let Some(addr) = srv.get("address").and_then(Value::as_str) {
                        servers.push(addr.to_owned());
                    }
                }
            }
            model.upstreams.push(ProxyUpstream {
                name: sname.to_owned(),
                servers,
                line: span.start_line + 1,
            });
        }
    }
    if let Some(routers) = yaml_path(&doc, &["tcp", "routers"]).and_then(Value::as_mapping) {
        for (rname_val, rval) in routers {
            let Some(rname) = rname_val.as_str() else {
                continue;
            };
            let (_, span) = li.find_slice(source, rname, 0);
            let rule = rval.get("rule").and_then(Value::as_str).unwrap_or("");
            let service = rval.get("service").and_then(Value::as_str).unwrap_or("");
            let host = extract_traefik_rule_arg(rule, "HostSNI").unwrap_or_default();
            let routes = if service.is_empty() {
                Vec::new()
            } else {
                vec![ProxyRoute {
                    path: "/".to_owned(),
                    host: host.clone(),
                    target: service.to_owned(),
                    protocol: "tcp",
                    line: span.start_line + 1,
                }]
            };
            model.ingresses.push(ProxyIngress {
                name: rname.to_owned(),
                host,
                port: String::new(),
                routes,
                direct_servers: Vec::new(),
                line: span.start_line + 1,
            });
        }
    }
}

fn extract_traefik_rule_arg(rule: &str, matcher: &str) -> Option<String> {
    let needle = format!("{matcher}(");
    let pos = rule.find(&needle)?;
    let rest = &rule[pos + needle.len()..];
    let close = rest.find(')')?;
    let inner = rest[..close].trim();
    let first = inner.split(',').next()?.trim();
    let unquoted = first.trim_matches(|c| matches!(c, '`' | '\'' | '"'));
    if unquoted.is_empty() {
        None
    } else {
        Some(unquoted.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect_tags(arena: &UastArena, root: NodeId, src: &str, tag: &str) -> Vec<Vec<String>> {
        let mut out = Vec::new();
        arena.walk_preorder_pruning(root, |id| {
            let Some(node) = arena.get(id) else {
                return false;
            };
            if let NodePayload::Annotation { name, arguments } = &node.payload
                && arena.slice_trimmed(*name, src) == tag
            {
                let args: Vec<String> = arena
                    .children_of(*arguments)
                    .iter()
                    .filter_map(|&aid| {
                        if let NodePayload::LiteralExpression { value, .. } =
                            &arena.get(aid)?.payload
                        {
                            Some(arena.slice_trimmed(*value, src).to_owned())
                        } else {
                            None
                        }
                    })
                    .collect();
                out.push(args);
            }
            true
        });
        out
    }

    #[test]
    fn nginx_extracts_upstreams_servers_and_grpc_http_locations() {
        let conf = r#"
upstream orders_api {
    server orders-svc:8080;
    server orders-svc-2:8080 backup;
}

server {
    listen 443 ssl;
    server_name api.acme.com;

    location /api/orders {
        proxy_pass http://orders_api;
    }

    location /acme.BillingService/ {
        grpc_pass grpc://billing-svc:9090;
    }
}
"#;
        assert!(ReverseProxyParser.matches_path("deploy/nginx/nginx.conf"));
        assert!(ReverseProxyParser.matches_path("etc/nginx/conf.d/default.conf"));
        assert!(ReverseProxyParser.matches_path("etc/nginx/sites-enabled/app"));

        let (arena, root) = build_reverse_proxy_uast(conf, "nginx.conf", ProxyKind::Nginx);
        let servers = collect_tags(&arena, root, conf, "proxy:server");
        assert!(servers.iter().any(|a| a == &["orders-svc:8080"]));
        let routes = collect_tags(&arena, root, conf, "proxy:route");
        assert!(routes
            .iter()
            .any(|a| a == &["nginx", "/api/orders", "http://orders_api", "http"]));
        assert!(routes
            .iter()
            .any(|a| a == &["nginx", "/acme.BillingService/", "grpc://billing-svc:9090", "grpc"]));
    }

    #[test]
    fn haproxy_extracts_frontends_acls_and_backends() {
        let cfg = r#"
frontend http_front
    bind *:80
    acl is_payments path_beg /api/payments
    use_backend payments_be if is_payments
    default_backend web_be

backend payments_be
    server pay1 payments-svc:8081 check

backend web_be
    server web1 web-svc:3000 check
"#;
        assert!(ReverseProxyParser.matches_path("infra/haproxy.cfg"));
        let (arena, root) = build_reverse_proxy_uast(cfg, "haproxy.cfg", ProxyKind::HaProxy);
        let routes = collect_tags(&arena, root, cfg, "proxy:route");
        assert!(routes
            .iter()
            .any(|a| a == &["haproxy", "/api/payments", "payments_be", "http"]));
        assert!(routes
            .iter()
            .any(|a| a == &["haproxy", "/", "web_be", "http"]));
        let servers = collect_tags(&arena, root, cfg, "proxy:server");
        assert!(servers.iter().any(|a| a == &["payments-svc:8081"]));
    }

    #[test]
    fn envoy_extracts_listeners_virtual_hosts_and_clusters() {
        let yaml = r#"
static_resources:
  listeners:
    - name: listener_http
      address:
        socket_address:
          address: 0.0.0.0
          port_value: 8080
      filter_chains:
        - filters:
            - name: envoy.filters.network.http_connection_manager
              typed_config:
                route_config:
                  virtual_hosts:
                    - name: backend
                      domains: ["api.example.com"]
                      routes:
                        - match:
                            prefix: "/v1/catalog"
                          route:
                            cluster: catalog_cluster
  clusters:
    - name: catalog_cluster
      load_assignment:
        endpoints:
          - lb_endpoints:
              - endpoint:
                  address:
                    socket_address:
                      address: catalog-svc
                      port_value: 5000
"#;
        assert!(ReverseProxyParser.matches_path("gateway/envoy.yaml"));
        let (arena, root) = build_reverse_proxy_uast(yaml, "envoy.yaml", ProxyKind::Envoy);
        let routes = collect_tags(&arena, root, yaml, "proxy:route");
        assert!(routes
            .iter()
            .any(|a| a == &["envoy", "/v1/catalog", "catalog_cluster", "http"]));
        let servers = collect_tags(&arena, root, yaml, "proxy:server");
        assert!(servers.iter().any(|a| a == &["catalog-svc:5000"]));
    }

    #[test]
    fn traefik_parses_both_yaml_and_toml_routers_and_services() {
        let toml_src = r#"
[http.routers.orders]
  rule = "Host(`api.shop.io`) && PathPrefix(`/orders`)"
  service = "orders-svc"
  entryPoints = ["websecure"]

[http.services.orders-svc.loadBalancer]
  [[http.services.orders-svc.loadBalancer.servers]]
    url = "http://orders-backend:8080"
"#;
        assert!(ReverseProxyParser.matches_path("proxy/traefik.toml"));
        assert!(!ReverseProxyParser.matches_path("k8s/traefik-deployment.yaml"));
        let (arena, root) =
            build_reverse_proxy_uast(toml_src, "proxy/traefik.toml", ProxyKind::Traefik);
        let routes = collect_tags(&arena, root, toml_src, "proxy:route");
        assert!(routes
            .iter()
            .any(|a| a == &["traefik", "/orders", "orders-svc", "http"]));
        let servers = collect_tags(&arena, root, toml_src, "proxy:server");
        assert!(servers
            .iter()
            .any(|a| a == &["http://orders-backend:8080"]));
    }
}
