//! Typed bridge from `ce-semantics` Layer 4 hooks, config extractors, and declarative
//! `ExtensionRegistry` rules into strongly-typed [`ce_ontology::GraphNode`] / [`ce_ontology::NodeData`]
//! records consumed by `ce-indexing`.
//!
//! Keeps all legacy `ExtractedNode` property-bag decoding and language/framework heuristics
//! inside `ce-semantics` so `ce-indexing` remains 100% strongly typed and language-agnostic.

use ce_ontology::{
    ArtifactRole, BrokerKind, CacheEngineKind, CacheProps, CallEdgeProps, CallLiteralProps,
    CallLiteralRole, CloudProps, ContainerProps, CounterProps, CqrsMessageRole, DataSensitivity,
    DatabaseCategoryKind, DatabaseEngineKind, DatabaseProps, DbSchemaProps, DocumentProps,
    DomainProps, EdgeData, EndpointProps, EndpointProtocol, EndpointVerb, EntryPointProps,
    ExternalServiceProps, FileProps, FunctionKind, FunctionProps, GraphNode, JobProps,
    LiteralKind, MemberKind, MemberProps, MessageProps, NodeData, NodeKind, PackageProps,
    ParameterNature, PipelineProps, PolicyProps, ProjectLayer, ProjectProps, QueryProps,
    RelationshipKind, ServiceCallEdgeProps, TableProps, TargetRefKind, TopicProps,
    TransactionProps, TypeKind, TypeProps, UsesDbEdgeProps, Visibility,
};
use ce_parser_sdk::ParserId;
use ce_uast::{NodeId, NodePayload, UastArena};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::ir::{ExtractedEdge, ExtractedNode, ParsedFile};
use crate::semantics::{ExtensionRegistry, FileSemantics, SemanticContext};
use crate::{LanguageSemantics, SemanticFileContext, UastExtractOutput};

/// Strongly-typed Layer 4 edge referencing source and target node IDs.
#[derive(Debug, Clone)]
pub struct TypedLayer4Edge {
    pub from_id: String,
    pub to_id: String,
    pub kind: RelationshipKind,
    pub data: EdgeData,
}

/// Strongly-typed cross-file unresolved reference emitted by a Layer 4 hook or config parser.
#[derive(Debug, Clone)]
pub struct TypedUnresolvedRef {
    pub from_id: String,
    pub target_name: String,
    pub receiver: Option<String>,
    pub kind: RelationshipKind,
    pub line: Option<u32>,
}

/// Pure, strongly-typed Layer 4 delta produced by `ce-semantics` hooks, config parsers,
/// or declarative `ExtensionRegistry` rules.
#[derive(Debug, Default)]
pub struct TypedLayer4Delta {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<TypedLayer4Edge>,
    pub unresolved_refs: Vec<TypedUnresolvedRef>,
    pub file_directive: Option<String>,
}

impl TypedLayer4Delta {
    pub fn extend(&mut self, other: Self) {
        self.nodes.extend(other.nodes);
        self.edges.extend(other.edges);
        self.unresolved_refs.extend(other.unresolved_refs);
        if self.file_directive.is_none() {
            self.file_directive = other.file_directive;
        }
    }
}

/// Returns `true` for parser IDs whose UAST hooks inspect [`UastArena`] or [`FileSemantics`].
pub fn is_live_uast_hook_parser(id: ParserId) -> bool {
    matches!(
        id.as_str(),
        "razor"
            | "xaml"
            | "bicep"
            | "fsharp"
            | "vbnet"
            | "docker"
            | "kubernetes"
            | "terraform"
            | "cloudformation"
            | "ansible"
            | "ci_pipeline"
            | "openapi"
            | "nix"
            | "rego"
            | "starlark"
            | "proto"
            | "graphql"
            | "thrift"
            | "prisma"
            | "shell"
            | "make"
            | "vue"
            | "svelte"
            | "astro"
            | "sfc"
            | "jsp"
            | "android_xml"
            | "android"
            | "jvm_views"
            | "java"
            | "groovy"
            | "scala"
            | "clojure"
            | "kotlin"
            | "php"
            | "typescript"
            | "javascript"
            | "python"
            | "csharp"
            | "go"
            | "rust"
            | "ruby"
            | "c"
            | "cpp"
            | "cmake"
            | "swift"
            | "objc"
            | "dart"
            | "elixir"
            | "erlang"
            | "haskell"
            | "lua"
            | "ocaml"
            | "perl"
            | "zig"
            | "abap"
            | "cobol"
            | "coldfusion"
            | "avro"
            | "jupyter"
            | "properties"
            | "reverse_proxy"
            | "pulumi"
            | "serverless"
            | "jinja"
            | "blade"
            | "twig"
            | "erb"
            | "gotemplate"
            | "js_template"
            | "r"
            | "julia"
            | "apex"
            | "delphi"
            | "solidity"
            | "move"
            | "json"
            | "xml"
            | "yaml"
            | "toml"
    )
}

/// Evaluates declarative `ExtensionRegistry` rules (call rules, decorators, `EntitySetRule`,
/// `BaseTypeRule`, `MethodConventionRule`, `SqlSinkRule`) over pre-extracted [`FileSemantics`]
/// with zero `UastArena` re-walk.
pub fn apply_extension_registry_typed(
    reg: &ExtensionRegistry,
    file_sem: &FileSemantics<'_>,
    ctx: &SemanticContext<'_>,
    language: &str,
) -> TypedLayer4Delta {
    let mut pf = ParsedFile::new(ctx.file_path, language);
    reg.apply(file_sem, ctx, &mut pf);
    convert_parsed_file_delta(pf, 0, 0, 0)
}

/// Extracts a leading module directive (`BuildProperty { key: "directive", value }`,
/// e.g. `"use server"` or `"use client"`) from a file's [`UastArena`].
pub fn extract_file_directive(arena: &UastArena, root: NodeId, source: &str) -> Option<String> {
    let doc = arena.get(root)?;
    let NodePayload::Document { children } = &doc.payload else {
        return None;
    };
    for &cid in arena.children_of(*children) {
        let Some(cn) = arena.get(cid) else {
            continue;
        };
        match &cn.payload {
            NodePayload::BuildProperty { key, value }
                if arena.slice_trimmed(*key, source) == "directive" =>
            {
                let v = arena.slice_trimmed(*value, source);
                if !v.is_empty() {
                    return Some(v.to_owned());
                }
            }
            NodePayload::SyntaxList { items, .. } => {
                for &sid in arena.children_of(*items) {
                    if let Some(sn) = arena.get(sid)
                        && let NodePayload::BuildProperty { key, value } = &sn.payload
                        && arena.slice_trimmed(*key, source) == "directive"
                    {
                        let v = arena.slice_trimmed(*value, source);
                        if !v.is_empty() {
                            return Some(v.to_owned());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    None
}

/// Runs a language's bounded UAST-only hook (`LanguageSemantics::apply_uast_semantics`)
/// directly over a live [`UastArena`] with pre-extracted [`FileSemantics`] and `imports`,
/// returning only the newly added Layer 4+ semantic delta.
pub fn apply_uast_hook_typed<'a>(
    sem: &dyn LanguageSemantics,
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    file_sem: FileSemantics<'a>,
    imports: Vec<String>,
) -> TypedLayer4Delta {
    let lang = sem.parser_id().as_str();
    let is_test = ctx.is_test_project || ctx.is_test_file;
    let file_directive = extract_file_directive(arena, root, ctx.source);
    let mut pf = ParsedFile::new(ctx.file_path, lang);
    let mut file_node = crate::extract_file_node_from_ctx(ctx, lang);
    if let Some(ref dir) = file_directive {
        file_node.set_prop("directive", dir.as_str());
    }
    pf.add_node(file_node);
    let mut out = UastExtractOutput {
        parsed: pf,
        imports,
        semantics: file_sem,
        is_test,
        file_namespace: None,
        first_top_level_stmt_line: None,
    };
    seed_uast_structural_stubs(arena, root, ctx, lang, &mut out);
    let base_nodes = out.parsed.nodes.len();
    let base_edges = out.parsed.edges.len();
    let base_urefs = out.parsed.unresolved_refs.len();
    sem.apply_uast_semantics(arena, root, ctx, &mut out);
    enrich_endpoint_payload_types(arena, root, ctx.source, &mut out.parsed);
    if !out.is_test && !out.semantics.calls.is_empty() {
        apply_uast_fluent_call_chains(arena, root, ctx, &mut out);
    }
    let mut delta = convert_parsed_file_delta(out.parsed, base_nodes, base_edges, base_urefs);
    if delta.file_directive.is_none() {
        delta.file_directive = file_directive;
    }
    delta
}

/// Pre-seeds lightweight read-only L3 `Type`/`Function` header stubs and `file_namespace`
/// into `out.parsed.nodes` before `base_nodes` is recorded so language UAST hooks
/// (e.g. `func main()`, `fn main()`, COBOL `PROGRAM-ID`, Rego `package`, ColdFusion methods)
/// behave identically under both `parse_file_via_uast` and `apply_uast_hook_typed`.
///
/// Because `base_nodes = out.parsed.nodes.len()` is captured right after this function returns,
/// none of these stubs are emitted into `TypedLayer4Delta`.
fn seed_uast_structural_stubs<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    lang: &str,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let mut method_ids_by_name_line: FxHashMap<(&str, u32), (&str, bool, bool)> =
        FxHashMap::default();
    let mut type_ids_by_name: FxHashMap<&str, &str> = FxHashMap::default();
    for m in &out.semantics.methods {
        if !m.method_name.is_empty() && !m.method_id.is_empty() {
            method_ids_by_name_line
                .entry((m.method_name, m.line))
                .or_insert((m.method_id.as_str(), !m.owner_type_name.is_empty(), m.is_test));
        }
        if !m.owner_type_name.is_empty() && !m.owner_id.is_empty() {
            type_ids_by_name
                .entry(m.owner_type_name.as_str())
                .or_insert(m.owner_id.as_str());
        }
    }
    for bt in &out.semantics.base_types {
        if !bt.type_name.is_empty() && !bt.type_id.is_empty() {
            type_ids_by_name
                .entry(bt.type_name)
                .or_insert(bt.type_id.as_str());
        }
    }

    let seen_stub_ids: FxHashSet<String> =
        out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    struct StubSeedState<'b> {
        arena: &'b UastArena,
        src: &'b str,
        file_path: &'b str,
        lang: &'b str,
        file_is_test: bool,
        method_ids_by_name_line: FxHashMap<(&'b str, u32), (&'b str, bool, bool)>,
        type_ids_by_name: FxHashMap<&'b str, &'b str>,
        seen_stub_ids: FxHashSet<String>,
        name_counts: FxHashMap<(NodeKind, String), u32>,
        new_stubs: Vec<ExtractedNode>,
        first_ns: Option<String>,
    }

    impl StubSeedState<'_> {
        fn walk(&mut self, node_id: NodeId, in_type: bool) {
            let Some(node) = self.arena.get(node_id) else {
                return;
            };
            let (sl, el) = node.span.line_range_1based();
            let mut next_in_type = in_type;
            match &node.payload {
                NodePayload::NamespaceDeclaration { name, .. } => {
                    let ns = name.as_trimmed(self.src);
                    if self.first_ns.is_none() && !ns.is_empty() {
                        self.first_ns = Some(ns.to_owned());
                    }
                }
                NodePayload::TypeDeclaration {
                    name, modifiers, ..
                } => {
                    let tname = name.as_trimmed(self.src);
                    if !tname.is_empty() {
                        let count = self
                            .name_counts
                            .entry((NodeKind::Type, tname.to_owned()))
                            .or_insert(0);
                        *count += 1;
                        let tid = if let Some(&existing) = self.type_ids_by_name.get(tname) {
                            existing.to_owned()
                        } else {
                            let base = crate::ids::type_id(self.file_path, tname);
                            if *count == 1 {
                                base
                            } else {
                                format!("{base}#{count}")
                            }
                        };
                        if self.seen_stub_ids.insert(tid.clone()) {
                            self.new_stubs.push(
                                ExtractedNode::new(&tid, NodeKind::Type, tname)
                                    .with_path(self.file_path)
                                    .with_file_path(self.file_path)
                                    .with_language(self.lang)
                                    .with_line_range(sl, el)
                                    .with_prop("is_test", self.file_is_test)
                                    .with_prop(
                                        "is_static",
                                        modifiers.contains(ce_uast::SyntaxModifiers::STATIC),
                                    ),
                            );
                        }
                        next_in_type = true;
                    }
                }
                NodePayload::ImplDeclaration { .. } => {
                    next_in_type = true;
                }
                NodePayload::FunctionDeclaration {
                    name,
                    receiver_type,
                    modifiers,
                    ..
                } => {
                    let fname = name.as_trimmed(self.src);
                    if !fname.is_empty() {
                        let has_recv = !receiver_type.as_trimmed(self.src).is_empty();
                        let count = self
                            .name_counts
                            .entry((NodeKind::Function, fname.to_owned()))
                            .or_insert(0);
                        *count += 1;
                        let (fid, is_method, is_test_fn) =
                            if let Some(&(existing, m_flag, t_flag)) =
                                self.method_ids_by_name_line.get(&(fname, sl))
                            {
                                (existing.to_owned(), m_flag || in_type || has_recv, t_flag)
                            } else {
                                let base = crate::ids::function_id(self.file_path, fname);
                                let id = if *count == 1 {
                                    base
                                } else {
                                    format!("{base}#{count}")
                                };
                                (id, in_type || has_recv, self.file_is_test)
                            };
                        if self.seen_stub_ids.insert(fid.clone()) {
                            self.new_stubs.push(
                                ExtractedNode::new(&fid, NodeKind::Function, fname)
                                    .with_path(self.file_path)
                                    .with_file_path(self.file_path)
                                    .with_language(self.lang)
                                    .with_line_range(sl, el)
                                    .with_prop("is_method", is_method)
                                    .with_prop("is_test", is_test_fn)
                                    .with_prop(
                                        "is_static",
                                        modifiers.contains(ce_uast::SyntaxModifiers::STATIC),
                                    ),
                            );
                        }
                    }
                }
                _ => {}
            }

            let mut kids = Vec::new();
            self.arena.visit_direct_children(node_id, |c| kids.push(c));
            for c in kids {
                self.walk(c, next_in_type);
            }
        }
    }

    let mut state = StubSeedState {
        arena,
        src,
        file_path: ctx.file_path,
        lang,
        file_is_test: out.is_test,
        method_ids_by_name_line,
        type_ids_by_name,
        seen_stub_ids,
        name_counts: FxHashMap::default(),
        new_stubs: Vec::new(),
        first_ns: None,
    };
    state.walk(root, false);

    if out.file_namespace.is_none() {
        out.file_namespace = state.first_ns;
    }
    for stub in state.new_stubs {
        out.parsed.add_node(stub);
    }
}

fn strip_uast_wrapper_type(raw: &str) -> Option<String> {
    let mut t = raw.trim().trim_start_matches("->").trim();
    if t.is_empty() {
        return None;
    }
    for _ in 0..4 {
        let mut unwrapped = None;
        for (open, close) in [('<', '>'), ('[', ']')] {
            if let Some(oi) = t.find(open)
                && let Some(ci) = t.rfind(close)
                && ci > oi
            {
                let outer = t[..oi].trim().rsplit(['.', ':']).next().unwrap_or("");
                if matches!(
                    outer,
                    "Task"
                        | "ValueTask"
                        | "ActionResult"
                        | "IActionResult"
                        | "Promise"
                        | "Observable"
                        | "ResponseEntity"
                        | "List"
                        | "list"
                        | "Optional"
                        | "Option"
                        | "Result"
                        | "Annotated"
                ) {
                    let inner = t[oi + 1..ci].trim();
                    let first = inner.split(',').next().unwrap_or(inner).trim();
                    unwrapped = Some(first);
                    break;
                }
            }
        }
        if let Some(next) = unwrapped {
            t = next;
        } else {
            break;
        }
    }
    let clean = t
        .trim_end_matches('?')
        .trim_end_matches("[]")
        .split(['<', '['])
        .next()
        .unwrap_or(t)
        .rsplit(['.', ':'])
        .next()
        .unwrap_or(t)
        .trim();
    let low = clean.to_ascii_lowercase();
    if clean.is_empty()
        || matches!(
            low.as_str(),
            "self"
                | "cls"
                | "string"
                | "str"
                | "int"
                | "float"
                | "bool"
                | "boolean"
                | "number"
                | "bytes"
                | "any"
                | "unknown"
                | "void"
                | "none"
                | "undefined"
                | "()"
                | "object"
                | "dict"
                | "list"
                | "tuple"
                | "set"
                | "i32"
                | "i64"
                | "u32"
                | "u64"
                | "f32"
                | "f64"
                | "task"
                | "valuetask"
                | "promise"
                | "actionresult"
                | "iactionresult"
                | "cancellationtoken"
                | "httpcontext"
                | "httprequest"
                | "httpresponse"
                | "request"
                | "response"
                | "req"
                | "res"
                | "nextfunction"
                | "context"
        )
    {
        return None;
    }
    Some(clean.to_owned())
}

struct FnPayloadInfo {
    name: String,
    start_line: u32,
    min_ann_line: u32,
    request_type: Option<String>,
    response_type: Option<String>,
}

fn collect_uast_fn_payloads(arena: &UastArena, root: NodeId, src: &str) -> Vec<FnPayloadInfo> {
    let mut fns: Vec<FnPayloadInfo> = Vec::new();
    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::FunctionDeclaration {
            name,
            annotations,
            parameters,
            return_type,
            ..
        } = &node.payload
        {
            let fn_name = name.as_trimmed(src);
            if !fn_name.is_empty() {
                let (fn_sl, _) = node.span.line_range_1based();
                let mut min_ann = fn_sl;
                for &aid in arena.children_of(*annotations) {
                    if let Some(an) = arena.get(aid) {
                        let (asl, _) = an.span.line_range_1based();
                        if asl < min_ann {
                            min_ann = asl;
                        }
                    }
                }
                let mut preferred_req: Option<String> = None;
                let mut fallback_req: Option<String> = None;
                for &pid in arena.children_of(*parameters) {
                    if let Some(pn) = arena.get(pid)
                        && let NodePayload::ParameterDeclaration {
                            annotations: p_anns,
                            type_ref: Some(tr),
                            ..
                        } = &pn.payload
                        && let Some(tr_node) = arena.get(*tr)
                        && let Some(ty) =
                            strip_uast_wrapper_type(tr_node.span.slice().as_trimmed(src))
                    {
                        let is_body = arena.children_of(*p_anns).iter().any(|&aid| {
                            arena.get(aid).is_some_and(|an| {
                                let at = an.span.slice().as_trimmed(src);
                                at.contains("Body")
                                    || at.contains("FromBody")
                                    || at.contains("Payload")
                            })
                        });
                        if is_body && preferred_req.is_none() {
                            preferred_req = Some(ty);
                        } else if fallback_req.is_none() {
                            fallback_req = Some(ty);
                        }
                    }
                }
                let response_type = return_type
                    .and_then(|tr| arena.get(tr))
                    .and_then(|trn| strip_uast_wrapper_type(trn.span.slice().as_trimmed(src)));
                fns.push(FnPayloadInfo {
                    name: fn_name.to_owned(),
                    start_line: fn_sl,
                    min_ann_line: min_ann,
                    request_type: preferred_req.or(fallback_req),
                    response_type,
                });
            }
        }
        true
    });
    fns
}

fn match_fn_payload<'a>(
    fns: &'a [FnPayloadInfo],
    handler: Option<&str>,
    ep_line: Option<u32>,
) -> Option<&'a FnPayloadInfo> {
    handler
        .and_then(|h| fns.iter().find(|f| f.name == h))
        .or_else(|| {
            ep_line.and_then(|el| {
                fns.iter()
                    .filter(|f| el >= f.min_ann_line && el <= f.start_line.saturating_add(1))
                    .min_by_key(|f| f.start_line.abs_diff(el))
                    .or_else(|| {
                        fns.iter()
                            .filter(|f| f.start_line >= el && f.start_line <= el.saturating_add(4))
                            .min_by_key(|f| f.start_line - el)
                    })
            })
        })
}

pub(crate) fn enrich_endpoint_payload_types(
    arena: &UastArena,
    root: NodeId,
    src: &str,
    pf: &mut ParsedFile,
) {
    if !pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint) {
        return;
    }

    let fns = collect_uast_fn_payloads(arena, root, src);
    if fns.is_empty() {
        return;
    }

    for node in &mut pf.nodes {
        if node.kind != NodeKind::Endpoint {
            continue;
        }
        let needs_req = node.prop("request_type").is_none();
        let needs_resp = node.prop("response_type").is_none();
        if !needs_req && !needs_resp {
            continue;
        }
        let handler = node.prop("handler").and_then(|v| v.as_str()).map(str::to_owned);
        let ep_line = node
            .prop("start_line")
            .or_else(|| node.prop("line"))
            .and_then(|v| v.as_u64())
            .map(|n| n as u32);
        if let Some(info) = match_fn_payload(&fns, handler.as_deref(), ep_line) {
            if needs_req && let Some(ref rq) = info.request_type {
                node.set_prop("request_type", rq.as_str());
            }
            if needs_resp && let Some(ref rs) = info.response_type {
                node.set_prop("response_type", rs.as_str());
            }
        }
    }
}

/// Enriches `request_type` and `response_type` on all `Endpoint` nodes in a merged
/// [`TypedLayer4Delta`] (covering both `ExtensionRegistry` and UAST hook endpoints).
pub fn enrich_delta_endpoint_payload_types(
    arena: &UastArena,
    root: NodeId,
    src: &str,
    delta: &mut TypedLayer4Delta,
) {
    let has_unenriched = delta.nodes.iter().any(|n| {
        matches!(
            &n.data,
            NodeData::Endpoint(ep) if ep.request_type.is_none() || ep.response_type.is_none()
        )
    });
    if !has_unenriched {
        return;
    }

    let fns = collect_uast_fn_payloads(arena, root, src);
    if fns.is_empty() {
        return;
    }

    // Derive optional handler short names from `fn -[:Exposes]-> ep` or `ep -[:ImplementedBy]-> fn` edges.
    let mut handler_by_ep: FxHashMap<String, String> = FxHashMap::default();
    for edge in &delta.edges {
        let candidate = match edge.kind {
            RelationshipKind::Exposes => Some((&edge.to_id, &edge.from_id)),
            RelationshipKind::ImplementedBy => Some((&edge.from_id, &edge.to_id)),
            _ => None,
        };
        if let Some((ep_id, fn_id)) = candidate
            && let Some((_, tail)) = fn_id.rsplit_once(":Function:")
        {
            let clean = tail
                .split('#')
                .next()
                .unwrap_or(tail)
                .rsplit('.')
                .next()
                .unwrap_or(tail);
            if !clean.is_empty() {
                handler_by_ep
                    .entry(ep_id.clone())
                    .or_insert_with(|| clean.to_owned());
            }
        }
    }

    for node in &mut delta.nodes {
        let NodeData::Endpoint(ep) = &mut node.data else {
            continue;
        };
        let needs_req = ep.request_type.is_none();
        let needs_resp = ep.response_type.is_none();
        if !needs_req && !needs_resp {
            continue;
        }
        let handler = handler_by_ep.get(&node.id).map(String::as_str);
        let ep_line = (ep.line > 0).then_some(ep.line);
        if let Some(info) = match_fn_payload(&fns, handler, ep_line) {
            if needs_req && let Some(ref rq) = info.request_type {
                ep.request_type = Some(rq.clone());
            }
            if needs_resp && let Some(ref rs) = info.response_type {
                ep.response_type = Some(rs.clone());
            }
        }
    }
}

fn strip_await_prefix(raw: &str) -> &str {
    let mut s = raw.trim();
    while let Some(rest) = s.strip_prefix("await ") {
        s = rest.trim_start();
    }
    s
}

fn is_plain_ident(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn expand_var_prefix(expr: &str, active_vars: &FxHashMap<String, String>) -> String {
    let trimmed = strip_await_prefix(expr);
    let head = trimmed
        .split(['.', '(', '<'])
        .next()
        .unwrap_or("")
        .trim();
    if !head.is_empty()
        && let Some(bound) = active_vars.get(head)
    {
        if trimmed == head {
            return bound.clone();
        }
        if let Some(rest) = trimmed.strip_prefix(head)
            && rest.starts_with('.')
        {
            return format!("{bound}{rest}");
        }
    }
    trimmed.to_owned()
}

fn apply_uast_fluent_call_chains(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'_>,
    out: &mut UastExtractOutput<'_>,
) {
    let src = ctx.source;
    // (start_line, end_line, end_col_1based, var_name, rhs)
    let mut raw_bindings: Vec<(u32, u32, u32, String, String)> = Vec::new();
    let mut generic_callees_by_line: FxHashMap<u32, Vec<String>> = FxHashMap::default();
    let mut fn_spans: Vec<(u32, u32)> = Vec::new();

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let (sl, el) = node.span.line_range_1based();
        let ec = node.span.end_col.saturating_add(1);
        match &node.payload {
            NodePayload::FunctionDeclaration { .. } => {
                fn_spans.push((sl, el));
            }
            NodePayload::VariableDeclaration {
                name,
                initializer: Some(init_id),
                ..
            } => {
                let vname = name.as_trimmed(src);
                if is_plain_ident(vname)
                    && let Some(init_node) = arena.get(*init_id)
                {
                    let rhs = strip_await_prefix(init_node.span.slice().as_trimmed(src));
                    if rhs.contains('.') && !rhs.is_empty() && rhs.len() <= 400 {
                        raw_bindings.push((sl, el, ec, vname.to_owned(), rhs.to_owned()));
                    }
                }
            }
            NodePayload::AssignmentExpression {
                left: Some(l_id),
                right: Some(r_id),
                ..
            } => {
                if let (Some(l_node), Some(r_node)) = (arena.get(*l_id), arena.get(*r_id)) {
                    let vname = l_node.span.slice().as_trimmed(src);
                    let rhs = strip_await_prefix(r_node.span.slice().as_trimmed(src));
                    if is_plain_ident(vname)
                        && rhs.contains('.')
                        && !rhs.is_empty()
                        && rhs.len() <= 400
                    {
                        raw_bindings.push((sl, el, ec, vname.to_owned(), rhs.to_owned()));
                    }
                }
            }
            NodePayload::CallExpression { callee, method, .. } => {
                let meth_raw = method.as_trimmed(src);
                let callee_raw = callee
                    .and_then(|cid| arena.get(cid))
                    .map(|cn| cn.span.slice().as_trimmed(src))
                    .unwrap_or(meth_raw);
                if callee_raw.contains('<') && callee_raw.contains('>') {
                    generic_callees_by_line
                        .entry(sl)
                        .or_default()
                        .push(callee_raw.to_owned());
                } else if meth_raw.contains('<') && meth_raw.contains('>') {
                    generic_callees_by_line
                        .entry(sl)
                        .or_default()
                        .push(meth_raw.to_owned());
                }
            }
            _ => {}
        }
        true
    });

    if raw_bindings.is_empty() && generic_callees_by_line.is_empty() {
        return;
    }

    fn_spans.sort_unstable_by_key(|&(sl, el)| (sl, std::cmp::Reverse(el)));
    raw_bindings.sort_unstable_by_key(|(sl, el, ec, _, _)| (*sl, *el, *ec));

    // Sweep-line enclosing function lookup: O(F + Q) amortized when queries are sorted by line.
    struct FnSpanSweeper<'b> {
        spans: &'b [(u32, u32)],
        next: usize,
        active: Vec<(u32, u32)>,
    }
    impl<'b> FnSpanSweeper<'b> {
        fn new(spans: &'b [(u32, u32)]) -> Self {
            Self {
                spans,
                next: 0,
                active: Vec::with_capacity(8),
            }
        }
        fn enclosing(&mut self, line: u32) -> (u32, u32) {
            while self.next < self.spans.len() && self.spans[self.next].0 <= line {
                let sp = self.spans[self.next];
                if sp.1 >= line {
                    self.active.push(sp);
                }
                self.next += 1;
            }
            self.active.retain(|&(_, el)| el >= line);
            self.active
                .iter()
                .copied()
                .min_by_key(|(sl, el)| el.saturating_sub(*sl))
                .unwrap_or((1, u32::MAX))
        }
    }

    // Expand variable bindings within each enclosing function span in source order and index by (span, var).
    type ScopedBindingsMap = FxHashMap<((u32, u32), String), Vec<(u32, u32, String)>>;
    let mut bindings_by_key: ScopedBindingsMap = FxHashMap::default();
    let mut scope_maps: FxHashMap<(u32, u32), FxHashMap<String, String>> = FxHashMap::default();
    let mut bind_sweeper = FnSpanSweeper::new(&fn_spans);
    for (sl, el, ec, vname, rhs) in raw_bindings {
        let span = bind_sweeper.enclosing(sl);
        let map = scope_maps.entry(span).or_default();
        let expanded_rhs = expand_var_prefix(&rhs, map);
        map.insert(vname.clone(), expanded_rhs.clone());
        bindings_by_key
            .entry((span, vname))
            .or_default()
            .push((el, ec, expanded_rhs));
    }

    // Build expanded CallSite list in line order so FnSpanSweeper runs in O(F + C).
    let mut call_order: Vec<usize> = (0..out.semantics.calls.len()).collect();
    call_order.sort_unstable_by_key(|&i| {
        let c = &out.semantics.calls[i];
        (c.line, c.col)
    });
    let mut call_sweeper = FnSpanSweeper::new(&fn_spans);
    let mut owned_receivers: Vec<(usize, String, Option<String>)> = Vec::new();
    for idx in call_order {
        let call = &out.semantics.calls[idx];
        let fn_span = call_sweeper.enclosing(call.line);
        let recv_head = call
            .receiver
            .split(['.', '(', '<'])
            .next()
            .unwrap_or("")
            .trim();
        let bound_expr = if !recv_head.is_empty()
            && let Some(entries) = bindings_by_key.get(&(fn_span, recv_head.to_owned()))
        {
            // Find the latest binding that completed at or before (call.line, call.col).
            let pos = entries
                .partition_point(|&(bel, bec, _)| (bel, bec) <= (call.line, call.col));
            if pos > 0 {
                let expr = &entries[pos - 1].2;
                let trimmed = call.receiver.trim();
                Some(if trimmed == recv_head {
                    expr.clone()
                } else if let Some(rest) = trimmed.strip_prefix(recv_head)
                    && rest.starts_with('.')
                {
                    format!("{expr}{rest}")
                } else {
                    call.receiver.to_owned()
                })
            } else {
                None
            }
        } else {
            None
        };
        let gen_callee = if !call.full_callee.contains('<') {
            generic_callees_by_line
                .get(&call.line)
                .and_then(|cals| cals.iter().find(|gcal| gcal.contains(call.method)).cloned())
        } else {
            None
        };

        if bound_expr.is_some() || gen_callee.is_some() {
            owned_receivers.push((
                idx,
                bound_expr.unwrap_or_else(|| call.receiver.to_owned()),
                gen_callee,
            ));
        }
    }

    if owned_receivers.is_empty() {
        return;
    }

    let expanded_calls: Vec<crate::CallSite<'_>> = owned_receivers
        .iter()
        .map(|(idx, recv, gen_callee)| {
            let orig = &out.semantics.calls[*idx];
            crate::CallSite {
                receiver: recv.as_str(),
                method: orig.method,
                full_callee: gen_callee.as_deref().unwrap_or(orig.full_callee),
                args: orig.args.clone(),
                line: orig.line,
                col: orig.col,
                enclosing_id: orig.enclosing_id.clone(),
            }
        })
        .collect();

    let sem_ctx = SemanticContext {
        file_path: ctx.file_path,
        project_name: ctx.project_name.unwrap_or("default"),
        imports: &out.imports,
        project_packages: ctx.project_packages,
        is_test: out.is_test,
    };
    let mut seen_tables: FxHashSet<String> = out
        .parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Table)
        .map(|n| n.id.clone())
        .collect();
    let mut seen_endpoints: FxHashSet<String> = out
        .parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Endpoint)
        .map(|n| n.id.clone())
        .collect();
    crate::semantics::apply_fluent_call_chains(
        &expanded_calls,
        &sem_ctx,
        &mut out.parsed,
        &mut seen_tables,
        &mut seen_endpoints,
    );
}

/// Runs all UAST-only platform configuration extractors (`.NET` `appsettings*.json`/`web.config`,
/// JS/Cloudflare `wrangler.*`, JVM `application*.yml`/`bootstrap*.yml`/`persistence.xml`/`web.xml`)
/// purely over a config file's [`UastArena`].
pub fn apply_config_uast_typed(
    arena: &UastArena,
    root: NodeId,
    source: &str,
    file_path: &str,
    language: &str,
) -> TypedLayer4Delta {
    let mut pf = ParsedFile::new(file_path, language);
    crate::dotnet::configs::apply_dotnet_config_uast(arena, root, source, file_path, &mut pf);
    crate::js::configs::apply_js_config_uast(arena, root, source, file_path, &mut pf);
    crate::jvm::configs::apply_jvm_config_uast(arena, root, source, file_path, &mut pf);
    crate::infra::infra_hooks::apply_infra_config_uast(arena, root, source, file_path, &mut pf);
    convert_parsed_file_delta(pf, 0, 0, 0)
}

/// Converts newly emitted Layer 4+ nodes, edges, and unresolved refs from a [`ParsedFile`].
pub fn convert_parsed_file_delta(
    pf: ParsedFile,
    base_nodes: usize,
    base_edges: usize,
    base_urefs: usize,
) -> TypedLayer4Delta {
    let mut delta = TypedLayer4Delta::default();
    if base_nodes > 0
        && let Some(file_node) = pf.nodes.first()
        && file_node.kind == NodeKind::File
        && let Some(dir) = prop_str(file_node, "directive")
    {
        delta.file_directive = Some(dir.to_owned());
    }
    let mut node_kinds: FxHashMap<String, NodeKind> =
        FxHashMap::with_capacity_and_hasher(pf.nodes.len(), Default::default());
    for n in &pf.nodes {
        node_kinds.insert(n.id.clone(), n.kind);
    }
    let mut dropped_ids: FxHashSet<String> = FxHashSet::default();
    for node in pf.nodes.into_iter().skip(base_nodes) {
        if node.kind == NodeKind::File
            && delta.file_directive.is_none()
            && let Some(dir) = prop_str(&node, "directive")
        {
            delta.file_directive = Some(dir.to_owned());
        }
        if let Some(typed) = convert_extracted_node(&node) {
            delta.nodes.push(typed);
        } else {
            dropped_ids.insert(node.id);
        }
    }
    for edge in pf.edges.into_iter().skip(base_edges) {
        if !dropped_ids.is_empty()
            && (dropped_ids.contains(&edge.from_id) || dropped_ids.contains(&edge.to_id))
        {
            continue;
        }
        delta
            .edges
            .push(convert_extracted_edge(edge, &node_kinds));
    }
    for uref in pf.unresolved_refs.into_iter().skip(base_urefs) {
        delta.unresolved_refs.push(TypedUnresolvedRef {
            from_id: uref.from_id,
            target_name: uref.target_name,
            receiver: uref.qualifier,
            kind: uref.kind,
            line: uref.line,
        });
    }
    delta
}

/// Converts a Layer 4/5 [`ExtractedNode`] into a strongly-typed [`GraphNode`].
/// Returns `None` for Layer 1–3 structural nodes so Layer 4 hooks never duplicate L1–L3 extraction.
pub fn convert_extracted_node(node: &ExtractedNode) -> Option<GraphNode> {
    let data = match node.kind {
        NodeKind::Endpoint => NodeData::Endpoint(build_endpoint_props(node)),
        NodeKind::Ingress => NodeData::Ingress(build_endpoint_props(node)),
        NodeKind::EntryPoint => NodeData::EntryPoint(EntryPointProps {
            kind: prop_str(node, "entrypoint_kind")
                .or_else(|| prop_str(node, "instruction"))
                .or_else(|| prop_str(node, "kind"))
                .unwrap_or("entrypoint")
                .to_owned(),
            project_name: prop_str(node, "project_name").map(str::to_owned),
            line: prop_u32(node, "start_line")
                .or_else(|| prop_u32(node, "line"))
                .unwrap_or(1),
            android_component: prop_str(node, "android_component").map(str::to_owned),
            is_launcher: prop_bool(node, "is_launcher").unwrap_or(false),
        }),
        NodeKind::ExternalService => NodeData::ExternalService(build_external_service_props(node)),
        NodeKind::ApiInUse => NodeData::ApiInUse(build_external_service_props(node)),
        NodeKind::Database => NodeData::Database(DatabaseProps {
            engine: prop_str(node, "engine")
                .or_else(|| prop_str(node, "db_engine"))
                .or_else(|| prop_str(node, "provider"))
                .and_then(DatabaseEngineKind::from_label),
            category: prop_str(node, "category").and_then(DatabaseCategoryKind::from_label),
            connection_name: prop_str(node, "connection_name")
                .or_else(|| prop_str(node, "binding"))
                .map(str::to_owned),
        }),
        NodeKind::DbSchema => NodeData::DbSchema(DbSchemaProps {
            schema_name: prop_str(node, "schema_name")
                .unwrap_or(&node.name)
                .to_owned(),
            database_name: prop_str(node, "database_name").map(str::to_owned),
        }),
        NodeKind::Table => NodeData::Table(build_table_props(node)),
        NodeKind::DataSet => NodeData::DataSet(build_table_props(node)),
        NodeKind::Query => NodeData::Query(QueryProps {
            operation: prop_str(node, "operation")
                .unwrap_or("SQL")
                .to_owned(),
            sql_hash: prop_str(node, "sql_hash")
                .or_else(|| prop_str(node, "hash"))
                .unwrap_or(&node.id)
                .to_owned(),
            raw_sql_preview: prop_str(node, "raw_sql_preview")
                .or_else(|| prop_str(node, "query"))
                .or_else(|| prop_str(node, "sql"))
                .map(str::to_owned),
            line: prop_u32(node, "start_line")
                .or_else(|| prop_u32(node, "line"))
                .unwrap_or(1),
        }),
        NodeKind::Topic => NodeData::Topic(TopicProps {
            broker: prop_str(node, "broker")
                .or_else(|| prop_str(node, "provider"))
                .and_then(BrokerKind::from_label),
            channel: prop_str(node, "channel")
                .or_else(|| prop_str(node, "topic"))
                .or_else(|| prop_str(node, "queue"))
                .map(str::to_owned)
                .or_else(|| Some(node.name.clone())),
            target_kind: prop_str(node, "target_kind")
                .and_then(TargetRefKind::from_label)
                .unwrap_or(TargetRefKind::Concrete),
        }),
        NodeKind::Message => NodeData::Message(MessageProps {
            role: prop_str(node, "role")
                .or_else(|| prop_str(node, "message_role"))
                .and_then(CqrsMessageRole::from_label),
            type_name: prop_str(node, "type_name")
                .map(str::to_owned)
                .or_else(|| Some(node.name.clone())),
        }),
        NodeKind::Cache => NodeData::Cache(CacheProps {
            engine: prop_str(node, "engine")
                .or_else(|| prop_str(node, "cache_engine"))
                .or_else(|| prop_str(node, "provider"))
                .and_then(CacheEngineKind::from_label),
            key_pattern: prop_str(node, "key_pattern")
                .or_else(|| prop_str(node, "binding"))
                .map(str::to_owned),
        }),
        NodeKind::Transaction => NodeData::Transaction(TransactionProps {
            scope: prop_str(node, "scope").map(str::to_owned),
            isolation: prop_str(node, "isolation").map(str::to_owned),
            line: prop_u32(node, "start_line")
                .or_else(|| prop_u32(node, "line"))
                .unwrap_or(1),
        }),
        NodeKind::Policy => NodeData::Policy(PolicyProps {
            kind: prop_str(node, "policy_kind")
                .or_else(|| prop_str(node, "kind"))
                .unwrap_or("policy")
                .to_owned(),
            expression: prop_str(node, "expression")
                .or_else(|| prop_str(node, "roles"))
                .map(str::to_owned),
        }),
        NodeKind::Job => NodeData::Job(JobProps {
            schedule: prop_str(node, "schedule")
                .or_else(|| prop_str(node, "cron"))
                .map(str::to_owned),
            framework: prop_str(node, "framework")
                .or_else(|| prop_str(node, "provider"))
                .map(str::to_owned),
            line: prop_u32(node, "start_line")
                .or_else(|| prop_u32(node, "line"))
                .unwrap_or(1),
        }),
        NodeKind::Cloud => NodeData::Cloud(build_cloud_props(node)),
        NodeKind::CloudService => NodeData::CloudService(build_cloud_props(node)),
        NodeKind::CloudResource => NodeData::CloudResource(build_cloud_props(node)),
        NodeKind::Container => NodeData::Container(ContainerProps {
            base_image: prop_str(node, "base_image")
                .or_else(|| prop_str(node, "image"))
                .map(str::to_owned),
            stage: prop_str(node, "stage")
                .or_else(|| prop_str(node, "resource_type"))
                .map(str::to_owned),
        }),
        NodeKind::Pipeline => NodeData::Pipeline(PipelineProps {
            provider: prop_str(node, "provider")
                .or_else(|| prop_str(node, "platform"))
                .map(str::to_owned),
            trigger: prop_str(node, "trigger")
                .or_else(|| prop_str(node, "triggers"))
                .map(str::to_owned),
        }),
        NodeKind::Document => NodeData::Document(DocumentProps {
            title: prop_str(node, "title")
                .map(str::to_owned)
                .or_else(|| Some(node.name.clone())),
            format: prop_str(node, "format")
                .or_else(|| prop_str(node, "language"))
                .map(str::to_owned),
        }),
        NodeKind::Counter => NodeData::Counter(CounterProps {
            value: prop_u64(node, "value").unwrap_or(0),
        }),
        NodeKind::Domain => NodeData::Domain(DomainProps {
            description: prop_str(node, "description").map(str::to_owned),
            source: prop_str(node, "source").map(str::to_owned),
        }),
        NodeKind::BoundedContext => NodeData::BoundedContext(DomainProps {
            description: prop_str(node, "description").map(str::to_owned),
            source: prop_str(node, "source").map(str::to_owned),
        }),
        NodeKind::File => NodeData::File(FileProps {
            full_path: prop_str(node, "full_path")
                .or(node.path.as_deref())
                .unwrap_or(&node.name)
                .to_owned(),
            language: prop_str(node, "language").map(str::to_owned),
            artifact_role: ArtifactRole::Source,
            extension: prop_str(node, "extension").map(str::to_owned),
            size_bytes: prop_u64(node, "size_bytes").unwrap_or(0),
            loc: prop_u32(node, "loc").unwrap_or(0),
            is_test: prop_bool(node, "is_test").unwrap_or(false),
            is_generated: prop_bool(node, "is_generated").unwrap_or(false),
            namespace: prop_str(node, "namespace").map(str::to_owned),
            project_name: prop_str(node, "project_name").map(str::to_owned),
            directive: prop_str(node, "directive").map(str::to_owned),
        }),
        NodeKind::Type => {
            let sl = prop_u32(node, "start_line")
                .or_else(|| prop_u32(node, "line"))
                .unwrap_or(1);
            let el = prop_u32(node, "end_line").unwrap_or(sl);
            let kind = match prop_str(node, "type_kind")
                .or_else(|| prop_str(node, "kind"))
                .unwrap_or("class")
                .to_ascii_lowercase()
                .as_str()
            {
                "interface" => TypeKind::Interface,
                "struct" => TypeKind::Struct,
                "record" => TypeKind::Record,
                "enum" => TypeKind::Enum,
                "trait" => TypeKind::Trait,
                "union" => TypeKind::Union,
                "type_alias" | "typealias" => TypeKind::TypeAlias,
                "module" => TypeKind::Module,
                "component" => TypeKind::Component,
                "view" | "xaml_view" => TypeKind::View,
                "delegate" => TypeKind::Delegate,
                "annotation" | "attribute" => TypeKind::Annotation,
                "other" => TypeKind::Other,
                _ => TypeKind::Class,
            };
            NodeData::Type(TypeProps {
                kind,
                symbol: prop_str(node, "symbol")
                    .unwrap_or(&node.name)
                    .to_owned(),
                language: prop_str(node, "language").map(str::to_owned),
                namespace: prop_str(node, "namespace").map(str::to_owned),
                project_name: prop_str(node, "project_name").map(str::to_owned),
                visibility: prop_str(node, "visibility")
                    .map(parse_visibility)
                    .unwrap_or(Visibility::Unknown),
                is_exported: prop_bool(node, "is_exported").unwrap_or(false),
                is_abstract: prop_bool(node, "is_abstract").unwrap_or(false),
                is_static: prop_bool(node, "is_static").unwrap_or(false),
                is_partial: prop_bool(node, "is_partial").unwrap_or(false),
                is_sealed: prop_bool(node, "is_sealed").unwrap_or(false),
                is_test: prop_bool(node, "is_test").unwrap_or(false),
                start_line: sl,
                end_line: el,
                start_col: prop_u32(node, "start_col").unwrap_or(1),
                end_col: prop_u32(node, "end_col").unwrap_or(1),
                loc: el.saturating_sub(sl).saturating_add(1),
                attributes: prop_str_list(node, "attributes"),
                implements: prop_str_list(node, "implements"),
            })
        }
        NodeKind::Function => NodeData::Function(build_function_props(node, None)),
        NodeKind::Test => NodeData::Test(build_function_props(node, None)),
        NodeKind::Procedure => NodeData::Procedure(build_function_props(node, Some("sql"))),
        NodeKind::Member => NodeData::Member(build_member_props(node)),
        NodeKind::Package => NodeData::Package(PackageProps {
            ecosystem: prop_str(node, "ecosystem")
                .or_else(|| prop_str(node, "language"))
                .unwrap_or("infra")
                .to_owned(),
            version: prop_str(node, "version").map(str::to_owned),
            scope: prop_str(node, "scope")
                .or_else(|| prop_str(node, "provider_local_name"))
                .map(str::to_owned),
            is_workspace_inherited: prop_bool(node, "is_workspace_inherited").unwrap_or(false),
        }),
        NodeKind::ContractDeclaration => {
            NodeData::ContractDeclaration(build_contract_declaration_props(node))
        }
        NodeKind::Telemetry => NodeData::Telemetry(build_telemetry_props(node)),
        NodeKind::CallLiteral => NodeData::CallLiteral(build_call_literal_props(node)),
        NodeKind::Project => NodeData::Project(build_project_props(
            node,
            prop_str(node, "role").unwrap_or("Library"),
        )),
        NodeKind::Service
        | NodeKind::App
        | NodeKind::Worker
        | NodeKind::CliTool
        | NodeKind::Library
        | NodeKind::SharedLibrary
        | NodeKind::TestSuite
        | NodeKind::Module
        | NodeKind::Workload => NodeData::ProjectRole {
            role_kind: node.kind,
            props: build_project_props(node, node.kind.label()),
        },
        _ => return None,
    };

    let mut out = GraphNode::new(node.id.clone(), node.name.clone(), data);
    if let Some(ref p) = node.path {
        out = out.with_path(p.clone());
    }
    if let Some(ref fp) = node.file_path {
        out = out.with_file_path(fp.clone());
    }
    Some(out)
}

fn edge_prop_str<'a>(edge: &'a ExtractedEdge, key: &str) -> Option<&'a str> {
    edge.properties
        .iter()
        .find(|(k, _)| k == key)
        .and_then(|(_, v)| v.as_str())
}

fn edge_prop_bool(edge: &ExtractedEdge, key: &str) -> bool {
    edge.properties
        .iter()
        .find(|(k, _)| k == key)
        .and_then(|(_, v)| v.as_bool())
        .unwrap_or(false)
}

fn convert_extracted_edge(
    edge: ExtractedEdge,
    node_kinds: &FxHashMap<String, NodeKind>,
) -> TypedLayer4Edge {
    let line = edge
        .properties
        .iter()
        .find(|(k, _)| k == "line" || k == "start_line")
        .and_then(|(_, v)| v.as_u64())
        .map(|n| n as u32);
    let col = edge
        .properties
        .iter()
        .find(|(k, _)| k == "col" || k == "start_col")
        .and_then(|(_, v)| v.as_u64())
        .map(|n| n as u32);
    let data = if matches!(edge.kind, RelationshipKind::Calls | RelationshipKind::Instantiates)
        && !edge.properties.is_empty()
    {
        let loop_depth = edge
            .properties
            .iter()
            .find(|(k, _)| k == "loop_depth")
            .and_then(|(_, v)| v.as_u64())
            .map(|n| n as u16)
            .unwrap_or(0);
        EdgeData::Call(CallEdgeProps {
            line,
            col,
            is_dynamic: edge_prop_bool(&edge, "is_dynamic"),
            in_loop: edge_prop_bool(&edge, "in_loop"),
            is_conditional: edge_prop_bool(&edge, "is_conditional"),
            in_try: edge_prop_bool(&edge, "in_try"),
            in_catch: edge_prop_bool(&edge, "in_catch"),
            in_lock: edge_prop_bool(&edge, "in_lock"),
            is_awaited: edge_prop_bool(&edge, "is_awaited"),
            is_parallel: edge_prop_bool(&edge, "is_parallel"),
            loop_depth,
            arg_flow: edge_prop_str(&edge, "arg_flow").map(str::to_owned),
        })
    } else if edge.kind == RelationshipKind::ServiceCall {
        let http_method = edge_prop_str(&edge, "http_method").map(str::to_owned);
        let url = edge_prop_str(&edge, "url").map(str::to_owned);
        if http_method.is_some() || url.is_some() || line.is_some() {
            EdgeData::ServiceCall(ServiceCallEdgeProps {
                http_method,
                url,
                line,
            })
        } else {
            EdgeData::None
        }
    } else if edge.kind == RelationshipKind::UsesDb {
        let via = edge_prop_str(&edge, "via").map(str::to_owned);
        let provider = edge_prop_str(&edge, "provider").map(str::to_owned);
        if via.is_some() || provider.is_some() {
            EdgeData::UsesDb(UsesDbEdgeProps { via, provider })
        } else {
            EdgeData::None
        }
    } else {
        EdgeData::None
    };
    // Canonical L4/L5 orientation: `File|Function|Type` is the implementation backing an
    // `Endpoint` (`Endpoint -[:EXPOSED_BY]-> File|Function|Type`), while `Service|Worker|App`
    // and `CloudResource` own `EXPOSES` (`Workload|CloudResource -[:EXPOSES]-> Endpoint`).
    if edge.kind == RelationshipKind::Exposes {
        let to_is_endpoint = node_kinds.get(&edge.to_id) == Some(&NodeKind::Endpoint)
            || edge.to_id.starts_with("ws:ep:");
        let from_is_infra_or_workload = matches!(
            node_kinds.get(&edge.from_id),
            Some(
                NodeKind::Cloud
                    | NodeKind::CloudService
                    | NodeKind::CloudResource
                    | NodeKind::Project
                    | NodeKind::Service
                    | NodeKind::App
                    | NodeKind::Worker
                    | NodeKind::CliTool
                    | NodeKind::Library
                    | NodeKind::SharedLibrary
                    | NodeKind::TestSuite
                    | NodeKind::Module
                    | NodeKind::Workload
                    | NodeKind::Container
            )
        ) || edge.from_id.contains(":CloudResource:")
            || edge.from_id.starts_with("ws:p:")
            || edge.from_id.starts_with("ws:cloud:");
        if to_is_endpoint && !from_is_infra_or_workload {
            return TypedLayer4Edge {
                from_id: edge.to_id,
                to_id: edge.from_id,
                kind: RelationshipKind::ExposedBy,
                data,
            };
        }
    }
    TypedLayer4Edge {
        from_id: edge.from_id,
        to_id: edge.to_id,
        kind: edge.kind,
        data,
    }
}

fn build_function_props(node: &ExtractedNode, default_lang: Option<&str>) -> FunctionProps {
    let sl = prop_u32(node, "start_line")
        .or_else(|| prop_u32(node, "line"))
        .unwrap_or(1);
    let el = prop_u32(node, "end_line").unwrap_or(sl);
    let kind = match prop_str(node, "member_kind")
        .or_else(|| prop_str(node, "kind"))
        .unwrap_or("function")
        .to_ascii_lowercase()
        .as_str()
    {
        "method" => FunctionKind::Method,
        "constructor" => FunctionKind::Constructor,
        "destructor" => FunctionKind::Destructor,
        "property_accessor" | "accessor" => FunctionKind::PropertyAccessor,
        "operator" => FunctionKind::Operator,
        "local_function" => FunctionKind::LocalFunction,
        "lambda" => FunctionKind::Lambda,
        "module_init" => FunctionKind::ModuleInit,
        "macro" => FunctionKind::Macro,
        "procedure" => FunctionKind::Procedure,
        _ => FunctionKind::Function,
    };
    FunctionProps {
        kind,
        symbol: prop_str(node, "symbol")
            .unwrap_or(&node.name)
            .to_owned(),
        language: prop_str(node, "language")
            .map(str::to_owned)
            .or_else(|| default_lang.map(str::to_owned)),
        namespace: prop_str(node, "namespace").map(str::to_owned),
        project_name: prop_str(node, "project_name").map(str::to_owned),
        visibility: prop_str(node, "visibility")
            .map(parse_visibility)
            .unwrap_or(Visibility::Unknown),
        is_exported: prop_bool(node, "is_exported").unwrap_or(false),
        is_async: prop_bool(node, "is_async").unwrap_or(false),
        is_static: prop_bool(node, "is_static").unwrap_or(false),
        is_unsafe: prop_bool(node, "is_unsafe").unwrap_or(false),
        is_abstract: prop_bool(node, "is_abstract").unwrap_or(false),
        is_module_init: prop_bool(node, "is_module_init").unwrap_or(false),
        is_test: prop_bool(node, "is_test").unwrap_or(false),
        start_line: sl,
        end_line: el,
        start_col: prop_u32(node, "start_col").unwrap_or(1),
        end_col: prop_u32(node, "end_col").unwrap_or(1),
        loc: el.saturating_sub(sl).saturating_add(1),
        parameter_count: prop_u32(node, "parameter_count")
            .unwrap_or(0)
            .min(u16::MAX as u32) as u16,
        return_type: prop_str(node, "return_type").map(str::to_owned),
        cyclomatic_complexity: prop_u32(node, "cyclomatic_complexity")
            .unwrap_or(1)
            .max(1)
            .min(u16::MAX as u32) as u16,
        cognitive_complexity: prop_u32(node, "cognitive_complexity")
            .unwrap_or(0)
            .min(u16::MAX as u32) as u16,
        attributes: prop_str_list(node, "attributes"),
        test_framework: prop_str(node, "test_framework").map(str::to_owned),
        sub_kind: prop_str(node, "sub_kind").map(str::to_owned),
        ..Default::default()
    }
}

fn build_member_props(node: &ExtractedNode) -> MemberProps {
    let sl = prop_u32(node, "start_line")
        .or_else(|| prop_u32(node, "line"))
        .unwrap_or(1);
    let el = prop_u32(node, "end_line").unwrap_or(sl);
    let kind = match prop_str(node, "member_kind")
        .or_else(|| prop_str(node, "kind"))
        .unwrap_or("field")
        .to_ascii_lowercase()
        .as_str()
    {
        "property" => MemberKind::Property,
        "event" => MemberKind::Event,
        "constant" | "const" => MemberKind::Constant,
        "enum_member" | "enummember" => MemberKind::EnumMember,
        "variable" | "var" | "local" | "output" | "attr" => MemberKind::Variable,
        "indexer" => MemberKind::Indexer,
        _ => MemberKind::Field,
    };
    MemberProps {
        kind,
        symbol: prop_str(node, "symbol")
            .unwrap_or(&node.name)
            .to_owned(),
        language: prop_str(node, "language").map(str::to_owned),
        project_name: prop_str(node, "project_name").map(str::to_owned),
        visibility: prop_str(node, "visibility")
            .map(parse_visibility)
            .unwrap_or(Visibility::Unknown),
        data_type: prop_str(node, "data_type")
            .or_else(|| prop_str(node, "variable_type"))
            .map(str::to_owned),
        is_static: prop_bool(node, "is_static").unwrap_or(false),
        is_constant: prop_bool(node, "is_constant").unwrap_or(false),
        is_readonly: prop_bool(node, "is_readonly").unwrap_or(false),
        is_test: prop_bool(node, "is_test").unwrap_or(false),
        start_line: sl,
        end_line: el,
        loc: el.saturating_sub(sl).saturating_add(1),
        string_literal_count: prop_u32(node, "string_literal_count")
            .unwrap_or(0)
            .min(u16::MAX as u32) as u16,
        initializer_preview: prop_str(node, "initializer_preview")
            .or_else(|| prop_str(node, "initializer"))
            .or_else(|| prop_str(node, "default_value"))
            .map(str::to_owned),
        attributes: prop_str_list(node, "attributes"),
    }
}

fn build_project_props(node: &ExtractedNode, default_role: &str) -> ProjectProps {
    ProjectProps {
        ecosystem: prop_str(node, "ecosystem")
            .or_else(|| prop_str(node, "language"))
            .unwrap_or("infra")
            .to_owned(),
        project_type: prop_str(node, "project_type")
            .or_else(|| prop_str(node, "resource_type"))
            .unwrap_or(default_role)
            .to_owned(),
        language: prop_str(node, "language").map(str::to_owned),
        role: prop_str(node, "role").unwrap_or(default_role).to_owned(),
        manifest_path: prop_str(node, "manifest_path").map(str::to_owned),
        package_name: prop_str(node, "package_name").map(str::to_owned),
        package_version: prop_str(node, "package_version").map(str::to_owned),
        target_framework: prop_str(node, "target_framework").map(str::to_owned),
        is_test: prop_bool(node, "is_test").unwrap_or(false),
        is_aggregator: prop_bool(node, "is_aggregator").unwrap_or(false),
        layer: prop_str(node, "layer").map(ProjectLayer::from_label),
        primary_role: prop_str(node, "primary_role").map(str::to_owned),
        secondary_roles: prop_str_list(node, "secondary_roles"),
        all_roles: prop_str_list(node, "all_roles"),
        architectural_subsystem: prop_str(node, "architectural_subsystem").map(str::to_owned),
    }
}

fn build_call_literal_props(node: &ExtractedNode) -> CallLiteralProps {
    let kind = match prop_str(node, "literal_kind")
        .or_else(|| prop_str(node, "kind"))
        .unwrap_or("string")
        .to_ascii_lowercase()
        .as_str()
    {
        "number" | "integer" | "float" => LiteralKind::Number,
        "boolean" | "bool" => LiteralKind::Boolean,
        "null" => LiteralKind::Null,
        "char" => LiteralKind::Char,
        "regex" => LiteralKind::Regex,
        "interpolated" => LiteralKind::Interpolated,
        _ => LiteralKind::String,
    };
    let role = prop_str(node, "role")
        .map(parse_call_literal_role)
        .unwrap_or(CallLiteralRole::Business);
    let value = node
        .prop("value")
        .and_then(|v| v.as_str())
        .unwrap_or(&node.name)
        .to_owned();
    CallLiteralProps {
        kind,
        role,
        value,
        line: prop_u32(node, "line")
            .or_else(|| prop_u32(node, "start_line"))
            .unwrap_or(1),
        col: prop_u32(node, "column")
            .or_else(|| prop_u32(node, "col"))
            .unwrap_or(1),
        arg_index: prop_u32(node, "arg_index")
            .unwrap_or(0)
            .min(u16::MAX as u32) as u16,
        is_test: prop_bool(node, "is_test").unwrap_or(false),
        is_decorator: prop_bool(node, "is_decorator").unwrap_or(false),
        callee: prop_str(node, "callee").map(str::to_owned),
    }
}

fn parse_call_literal_role(raw: &str) -> CallLiteralRole {
    match raw.trim().to_ascii_lowercase().as_str() {
        "logging" => CallLiteralRole::Logging,
        "assertion" => CallLiteralRole::Assertion,
        "exception" => CallLiteralRole::Exception,
        "config" => CallLiteralRole::Config,
        "routing" => CallLiteralRole::Routing,
        "querybuilder" | "query_builder" => CallLiteralRole::QueryBuilder,
        "formatting" => CallLiteralRole::Formatting,
        "reflection" => CallLiteralRole::Reflection,
        "numeric" => CallLiteralRole::Numeric,
        "parambinding" | "param_binding" => CallLiteralRole::ParamBinding,
        "formaccess" | "form_access" => CallLiteralRole::FormAccess,
        "storage" => CallLiteralRole::Storage,
        "webapi" | "web_api" => CallLiteralRole::WebAPI,
        "testidentifier" | "test_identifier" => CallLiteralRole::TestIdentifier,
        "state" => CallLiteralRole::State,
        _ => CallLiteralRole::from_label(raw),
    }
}

fn parse_visibility(raw: &str) -> Visibility {
    match raw.trim().to_ascii_lowercase().as_str() {
        "public" => Visibility::Public,
        "internal" => Visibility::Internal,
        "protected" => Visibility::Protected,
        "private" => Visibility::Private,
        _ => Visibility::Unknown,
    }
}

fn prop_str_list(node: &ExtractedNode, key: &str) -> Vec<String> {
    let Some(val) = node.prop(key) else {
        return Vec::new();
    };
    if let Some(arr) = val.as_array() {
        return arr
            .iter()
            .filter_map(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
    }
    if let Some(s) = val.as_str() {
        return s
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect();
    }
    Vec::new()
}

fn build_endpoint_props(node: &ExtractedNode) -> EndpointProps {
    let raw_verb = prop_str(node, "http_method")
        .or_else(|| prop_str(node, "method"))
        .or_else(|| prop_str(node, "verb"));
    let protocol = prop_str(node, "protocol")
        .map(EndpointProtocol::from_label)
        .unwrap_or_else(|| match raw_verb.map(|v| v.trim().to_ascii_uppercase()).as_deref() {
            Some("GRPC") => EndpointProtocol::Grpc,
            Some("GRAPHQL" | "QUERY" | "MUTATION" | "SUBSCRIPTION") => EndpointProtocol::GraphQl,
            Some("WS" | "WEBSOCKET" | "WSS" | "SIGNALR") => EndpointProtocol::WebSocket,
            Some("RPC" | "TRPC") => EndpointProtocol::Rpc,
            Some("DUBBO") => EndpointProtocol::Dubbo,
            Some("MSG" | "MESSAGE") => EndpointProtocol::Message,
            Some("CLI") => EndpointProtocol::Cli,
            _ => EndpointProtocol::Rest,
        });
    let verb = raw_verb
        .and_then(|raw| {
            EndpointVerb::from_token_ci(raw).or_else(|| match raw.trim().to_ascii_uppercase().as_str() {
                "GRPC" | "DUBBO" | "TRPC" => Some(EndpointVerb::Rpc),
                "GRAPHQL" => Some(EndpointVerb::Query),
                "WEBSOCKET" | "WSS" | "SIGNALR" => Some(EndpointVerb::Ws),
                "REQUEST" | "MATCH" | "ROUTE" | "MSG" | "MESSAGE" => Some(EndpointVerb::Any),
                _ => None,
            })
        })
        .unwrap_or(match protocol {
            EndpointProtocol::Grpc
            | EndpointProtocol::Rpc
            | EndpointProtocol::Dubbo
            | EndpointProtocol::Tri => EndpointVerb::Rpc,
            EndpointProtocol::GraphQl => EndpointVerb::Query,
            EndpointProtocol::WebSocket => EndpointVerb::Ws,
            EndpointProtocol::Cli => EndpointVerb::Cli,
            EndpointProtocol::Message | EndpointProtocol::DeepLink => EndpointVerb::Any,
            EndpointProtocol::Rest => EndpointVerb::Get,
        });
    let route = prop_str(node, "route")
        .or_else(|| prop_str(node, "path"))
        .unwrap_or(&node.name)
        .to_owned();
    EndpointProps {
        protocol,
        http_method: verb,
        route,
        framework: prop_str(node, "framework").map(str::to_owned),
        project_name: prop_str(node, "project_name").map(str::to_owned),
        is_spec_contract: prop_bool(node, "is_spec_contract").unwrap_or(false),
        line: prop_u32(node, "start_line")
            .or_else(|| prop_u32(node, "line"))
            .unwrap_or(1),
        request_type: prop_str(node, "request_type").map(str::to_owned),
        response_type: prop_str(node, "response_type").map(str::to_owned),
        operation_type: prop_str(node, "operation_type").map(str::to_owned),
        status_code: prop_str(node, "status_code").map(str::to_owned),
        summary: prop_str(node, "summary").map(str::to_owned),
        required_roles: prop_str(node, "required_roles").map(str::to_owned),
        is_anonymous: prop_bool(node, "is_anonymous").unwrap_or(false),
    }
}

fn build_contract_declaration_props(node: &ExtractedNode) -> ce_ontology::ContractDeclarationProps {
    let ep = build_endpoint_props(node);
    ce_ontology::ContractDeclarationProps {
        protocol: ep.protocol,
        http_method: ep.http_method,
        route: ep.route,
        spec_format: prop_str(node, "spec_format")
            .or_else(|| prop_str(node, "language"))
            .map(str::to_owned),
        operation_id: prop_str(node, "operation_id").map(str::to_owned),
        service_name: prop_str(node, "service_name").map(str::to_owned),
        project_name: ep.project_name,
        request_type: ep.request_type,
        response_type: ep.response_type,
        line: ep.line,
    }
}

fn build_telemetry_props(node: &ExtractedNode) -> ce_ontology::TelemetryProps {
    ce_ontology::TelemetryProps {
        kind: prop_str(node, "telemetry_kind")
            .or_else(|| prop_str(node, "kind"))
            .unwrap_or("span")
            .to_owned(),
        framework: prop_str(node, "framework").map(str::to_owned),
        operation: prop_str(node, "operation")
            .or(Some(node.name.as_str()))
            .map(str::to_owned),
        line: prop_u32(node, "start_line")
            .or_else(|| prop_u32(node, "line"))
            .unwrap_or(1),
    }
}

fn build_external_service_props(node: &ExtractedNode) -> ExternalServiceProps {
    let protocol = prop_str(node, "protocol")
        .or_else(|| prop_str(node, "scheme"))
        .map(EndpointProtocol::from_label)
        .unwrap_or(EndpointProtocol::Rest);
    let http_method = prop_str(node, "http_method")
        .or_else(|| prop_str(node, "method"))
        .and_then(EndpointVerb::from_token_ci);
    let target = prop_str(node, "target")
        .or_else(|| prop_str(node, "url"))
        .or_else(|| prop_str(node, "uri"))
        .unwrap_or(&node.name)
        .to_owned();
    let target_kind = prop_str(node, "target_kind")
        .and_then(TargetRefKind::from_label)
        .unwrap_or(TargetRefKind::Concrete);
    ExternalServiceProps {
        protocol,
        http_method,
        target,
        target_kind,
        service_name: prop_str(node, "service_name")
            .or_else(|| prop_str(node, "host"))
            .map(str::to_owned),
        project_name: prop_str(node, "project_name").map(str::to_owned),
        line: prop_u32(node, "start_line")
            .or_else(|| prop_u32(node, "line"))
            .unwrap_or(1),
    }
}

fn build_table_props(node: &ExtractedNode) -> TableProps {
    TableProps {
        schema: prop_str(node, "schema")
            .or_else(|| prop_str(node, "schema_name"))
            .map(str::to_owned),
        sensitivity: prop_str(node, "sensitivity")
            .map(DataSensitivity::from_label)
            .unwrap_or(DataSensitivity::Unspecified),
        database_name: prop_str(node, "database_name")
            .or_else(|| prop_str(node, "database"))
            .map(str::to_owned),
    }
}

fn build_cloud_props(node: &ExtractedNode) -> CloudProps {
    CloudProps {
        provider: prop_str(node, "provider")
            .or_else(|| prop_str(node, "cloud_provider"))
            .map(str::to_owned),
        resource_type: prop_str(node, "resource_type")
            .or_else(|| prop_str(node, "service"))
            .or_else(|| prop_str(node, "kind"))
            .map(str::to_owned),
        binding: prop_str(node, "binding")
            .or_else(|| prop_str(node, "arn"))
            .map(str::to_owned),
        start_line: prop_u32(node, "start_line").or_else(|| prop_u32(node, "line")),
        end_line: prop_u32(node, "end_line"),
    }
}

#[inline]
fn prop_str<'a>(node: &'a ExtractedNode, key: &str) -> Option<&'a str> {
    node.prop(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

#[inline]
fn prop_u32(node: &ExtractedNode, key: &str) -> Option<u32> {
    node.prop(key).and_then(|v| v.as_u64()).map(|n| n as u32)
}

#[inline]
fn prop_u64(node: &ExtractedNode, key: &str) -> Option<u64> {
    node.prop(key).and_then(|v| v.as_u64())
}

#[inline]
fn prop_bool(node: &ExtractedNode, key: &str) -> Option<bool> {
    node.prop(key).and_then(|v| v.as_bool())
}

/// Infers a [`DatabaseEngineKind`] from a lowercase connection string or JDBC URL.
pub fn detect_db_engine_from_conn_str(low_val: &str) -> Option<DatabaseEngineKind> {
    let val = low_val.strip_prefix("jdbc:").unwrap_or(low_val);
    if val.starts_with("postgres://")
        || val.starts_with("postgresql://")
        || val.contains("npgsql")
    {
        Some(DatabaseEngineKind::PostgreSql)
    } else if val.starts_with("mysql://") || val.starts_with("mariadb://") {
        Some(DatabaseEngineKind::MySql)
    } else if val.starts_with("mongodb://") || val.starts_with("mongodb+srv://") {
        Some(DatabaseEngineKind::MongoDb)
    } else if val.starts_with("redis://") || val.starts_with("rediss://") {
        Some(DatabaseEngineKind::Redis)
    } else if val.contains("sqlite") || val.ends_with(".db") {
        Some(DatabaseEngineKind::Sqlite)
    } else if val.starts_with("sqlserver://")
        || val.contains("initial catalog=")
        || val.contains("server=")
    {
        Some(DatabaseEngineKind::SqlServer)
    } else {
        None
    }
}

/// Classifies ORM entity field sensitivity (Secret / PCI / PII) from its member name.
pub fn classify_field_sensitivity(field_name: &str) -> DataSensitivity {
    let low = field_name.to_ascii_lowercase();
    if low.contains("password")
        || low.contains("secret")
        || low.contains("apikey")
        || low.contains("api_key")
        || low.contains("privatekey")
        || low.contains("private_key")
        || low.contains("accesstoken")
        || low.contains("refreshtoken")
    {
        DataSensitivity::Secret
    } else if low.contains("cardnumber")
        || low.contains("card_number")
        || low.contains("creditcard")
        || low == "cvv"
        || low == "cvc"
        || low == "iban"
        || low.contains("bankaccount")
    {
        DataSensitivity::Pci
    } else if low.contains("email")
        || low == "ssn"
        || low.contains("socialsecurity")
        || low.contains("phonenumber")
        || low.contains("phone_number")
        || low.contains("dateofbirth")
        || low.contains("birthdate")
    {
        DataSensitivity::Pii
    } else {
        DataSensitivity::Unspecified
    }
}

/// Classifies a function parameter's semantic nature from its name and optional data type.
pub fn classify_param_nature_generic(
    name: &str,
    data_type: Option<&str>,
) -> Option<ParameterNature> {
    let low = name.to_ascii_lowercase();
    if low.contains("sql") || low == "query" {
        Some(ParameterNature::SqlQuery)
    } else if low.contains("cypher") || low.contains("graphql") {
        Some(ParameterNature::GraphQuery)
    } else if low.contains("url")
        || low.contains("uri")
        || low.contains("route")
        || low.contains("endpoint")
    {
        Some(ParameterNature::UrlOrRoute)
    } else if low.contains("connectionstring") || low.contains("connstr") || low == "dsn" {
        Some(ParameterNature::ConnectionString)
    } else if low.contains("filepath")
        || low.ends_with("path")
        || data_type.is_some_and(|t| t.ends_with("Path"))
    {
        Some(ParameterNature::FilePath)
    } else if low.contains("topic") || low.contains("queue") || low.contains("channel") {
        Some(ParameterNature::TopicOrQueue)
    } else if low.contains("secret")
        || low.contains("token")
        || low.contains("apikey")
        || low.contains("password")
    {
        Some(ParameterNature::SecretOrHeader)
    } else if low.contains("cachekey") {
        Some(ParameterNature::CacheKey)
    } else {
        None
    }
}

/// Evaluates config key-value pairs (JSON/YAML/TOML/properties) into typed Layer 4 nodes.
pub fn classify_config_kv_entry(
    project_key: &str,
    rel_path: &str,
    key: &str,
    value: &str,
    line: u32,
) -> Option<GraphNode> {
    let low_key = key.to_ascii_lowercase();
    let low_val = value.to_ascii_lowercase();
    if low_val.is_empty() {
        return None;
    }
    if low_key.contains("connectionstring")
        || low_key.contains("database_url")
        || low_key.contains("datasource.url")
        || low_key.ends_with(".dsn")
        || low_val.starts_with("jdbc:")
    {
        let engine = detect_db_engine_from_conn_str(&low_val);
        let leaf = key.rsplit(['.', ':']).next().unwrap_or(key);
        let leaf_low = leaf.to_ascii_lowercase();
        let is_generic_leaf = matches!(
            leaf_low.as_str(),
            "url" | "uri" | "dsn" | "host" | "connection" | "connectionstring" | "connection_string"
        );
        let conn_name = if is_generic_leaf { key } else { leaf };
        let db_id = if is_generic_leaf && !project_key.is_empty() && project_key != "default" {
            format!("db:{}:{}", project_key.to_ascii_lowercase(), conn_name.to_ascii_lowercase())
        } else {
            format!("db:{}", conn_name.to_ascii_lowercase())
        };
        return Some(
            GraphNode::new(
                db_id,
                conn_name,
                NodeData::Database(DatabaseProps {
                    engine,
                    category: None,
                    connection_name: Some(key.to_owned()),
                }),
            )
            .with_file_path(rel_path),
        );
    }
    if low_key.contains("redis.host") || low_key.contains("redis_url") {
        return Some(
            GraphNode::new(
                "cache:redis",
                "redis",
                NodeData::Cache(CacheProps {
                    engine: Some(CacheEngineKind::Redis),
                    key_pattern: None,
                }),
            )
            .with_file_path(rel_path),
        );
    }
    if low_key.contains("kv_namespaces") {
        return Some(
            GraphNode::new(
                format!("cache:{}", value.to_ascii_lowercase()),
                value,
                NodeData::Cache(CacheProps {
                    engine: Some(CacheEngineKind::Distributed),
                    key_pattern: None,
                }),
            )
            .with_file_path(rel_path),
        );
    }
    if low_key.contains("kafka.bootstrap") || low_key.contains("bootstrap-servers") {
        return Some(
            GraphNode::new(
                format!("ext:{project_key}:{value}@{line}"),
                "kafka",
                NodeData::ExternalService(ExternalServiceProps {
                    protocol: EndpointProtocol::Message,
                    http_method: None,
                    target: value.to_owned(),
                    target_kind: TargetRefKind::Concrete,
                    service_name: Some("kafka".to_owned()),
                    project_name: Some(project_key.to_owned()),
                    line,
                }),
            )
            .with_file_path(rel_path),
        );
    }
    if low_key
        .split(['.', ':', '_', '-', '/'])
        .any(|seg| seg == "stripe")
        || low_val.starts_with("sk_live_")
        || low_val.starts_with("sk_test_")
        || low_val.starts_with("pk_live_")
        || low_val.starts_with("pk_test_")
        || low_val.starts_with("rk_live_")
    {
        return Some(
            GraphNode::new(
                crate::ids::external_service_id("https", "api.stripe.com"),
                "Stripe",
                NodeData::ExternalService(ExternalServiceProps {
                    protocol: EndpointProtocol::Rest,
                    http_method: None,
                    target: "https://api.stripe.com".to_owned(),
                    target_kind: TargetRefKind::Concrete,
                    service_name: Some("Stripe".to_owned()),
                    project_name: Some(project_key.to_owned()),
                    line,
                }),
            )
            .with_file_path(rel_path),
        );
    }
    None
}

/// Returns `true` when `name` is a domain/user type rather than a built-in language primitive.
pub fn is_non_primitive_type(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    !matches!(
        name.to_ascii_lowercase().as_str(),
        "void"
            | "bool"
            | "boolean"
            | "byte"
            | "sbyte"
            | "char"
            | "short"
            | "ushort"
            | "int"
            | "uint"
            | "long"
            | "ulong"
            | "float"
            | "double"
            | "decimal"
            | "string"
            | "str"
            | "object"
            | "any"
            | "unknown"
            | "never"
            | "null"
            | "none"
            | "var"
            | "dynamic"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "isize"
            | "u8"
            | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "usize"
            | "f32"
            | "f64"
            | "number"
            | "undefined"
            | "self"
    )
}

/// Classifies a discovered file into its canonical [`ArtifactRole`].
pub fn classify_artifact_role(
    rel_path: &str,
    file_name: &str,
    ext: Option<&str>,
    is_manifest: bool,
) -> ArtifactRole {
    if is_manifest {
        return ArtifactRole::Manifest;
    }
    if ce_parser_sdk::is_test_file_path(rel_path) {
        return ArtifactRole::Test;
    }
    let low_name = file_name.to_ascii_lowercase();
    if low_name == "dockerfile"
        || low_name.starts_with("dockerfile.")
        || low_name.starts_with("docker-compose")
        || matches!(ext, Some("tf" | "tfvars" | "hcl" | "bicep" | "nix"))
    {
        return ArtifactRole::Infra;
    }
    if matches!(ext, Some("proto" | "graphql" | "gql" | "thrift" | "prisma")) {
        return ArtifactRole::Contract;
    }
    if matches!(ext, Some("md" | "mdx" | "rst" | "txt" | "adoc")) {
        return ArtifactRole::Documentation;
    }
    if low_name.starts_with(".env")
        || matches!(
            ext,
            Some("json" | "jsonc" | "yaml" | "yml" | "toml" | "ini" | "cfg" | "xml" | "config")
        )
    {
        return ArtifactRole::Config;
    }
    if matches!(
        ext,
        Some(
            "png"
                | "jpg"
                | "jpeg"
                | "gif"
                | "webp"
                | "svg"
                | "ico"
                | "bmp"
                | "avif"
                | "mp4"
                | "webm"
                | "m3u8"
                | "mp3"
                | "wav"
                | "woff"
                | "woff2"
                | "ttf"
                | "eot"
                | "otf"
                | "pdf"
                | "zip"
                | "lock"
        )
    ) {
        return ArtifactRole::Asset;
    }
    ArtifactRole::Source
}

/// Returns `true` when a discovered workspace file should be materialized into Layer 1 (`NodeKind::File`).
///
/// Mirrors `ce1` (`WorkspaceFileFilter.IsSupportedSourceOrConfigFile`): keeps manifests, platform
/// configs recognized by `ProjectParser::is_config_file`, supported code/schema/infra/CI files
/// matched by `ParserRegistry`, and standalone `.env` files, while excluding binary/media/font/image
/// assets, lockfiles, and unrecognized data `.json` blobs (skins, i18n, fixtures).
pub fn should_index_discovered_file(
    rel_path: &str,
    file_name: &str,
    ext: Option<&str>,
    matched_parser_id: Option<&str>,
    is_manifest: bool,
    is_project_config: bool,
) -> bool {
    if is_manifest {
        return true;
    }
    let low_name = file_name.to_ascii_lowercase();

    // Always skip known package lockfiles.
    if matches!(
        low_name.as_str(),
        "package-lock.json"
            | "yarn.lock"
            | "pnpm-lock.yaml"
            | "bun.lockb"
            | "bun.lock"
            | "composer.lock"
            | "cargo.lock"
            | "poetry.lock"
            | "pipfile.lock"
            | "gemfile.lock"
            | "mix.lock"
            | "flake.lock"
            | "pubspec.lock"
    ) {
        return false;
    }

    // Standalone environment / dotenv files (`.env`, `.env.local`, `.env.example`, `.dev.env`).
    if low_name == ".env"
        || low_name.starts_with(".env.")
        || low_name.ends_with(".env")
        || low_name.ends_with(".env.example")
        || low_name.ends_with(".env.sample")
    {
        return true;
    }

    if is_project_config || matches!(ext, Some("html" | "htm")) {
        return true;
    }

    let Some(pid) = matched_parser_id else {
        return false;
    };

    // Generic JSON files are only kept when a `ProjectParser::is_config_file` claimed them above
    // or when they are standalone schema/API/gateway contracts (avoiding skin/i18n/fixture blobs).
    if pid == "json" {
        let low_path = rel_path.to_ascii_lowercase();
        return low_name.starts_with("openapi")
            || low_name.starts_with("swagger")
            || low_name.starts_with("ocelot.")
            || low_name == "ocelot.json"
            || low_name.starts_with("yarp.")
            || low_name == "yarp.json"
            || low_name.ends_with(".schema.json")
            || low_path.contains("/.devcontainer/")
            || low_path.starts_with(".devcontainer/");
    }

    // Documentation files: keep root-level docs (`README.md`, `ARCHITECTURE.md`, `MANIFEST.md`),
    // `README.md` anywhere, `.mdx`, and ADRs (`adr/`), while skipping loose unowned `.md` notes
    // under arbitrary folders (e.g. `docs/perf/notes.md`) so empty folders are pruned cleanly.
    if pid == "markdown" {
        let low_path = rel_path.to_ascii_lowercase();
        let is_root = !rel_path.contains('/');
        return ext == Some("mdx")
            || is_root
            || low_name == "readme.md"
            || low_path.starts_with("adr/")
            || low_path.contains("/adr/");
    }

    // Reject binary/media/font/archive extensions defensively even if a fallback matched.
    !matches!(
        ext,
        Some(
            "png"
                | "jpg"
                | "jpeg"
                | "gif"
                | "webp"
                | "svg"
                | "ico"
                | "bmp"
                | "tiff"
                | "avif"
                | "mp4"
                | "webm"
                | "mov"
                | "avi"
                | "mkv"
                | "m3u8"
                | "mp3"
                | "wav"
                | "ogg"
                | "flac"
                | "woff"
                | "woff2"
                | "ttf"
                | "eot"
                | "otf"
                | "pdf"
                | "zip"
                | "tar"
                | "gz"
                | "tgz"
                | "7z"
                | "rar"
                | "jar"
                | "war"
                | "dll"
                | "exe"
                | "so"
                | "dylib"
                | "pdb"
                | "wasm"
                | "map"
                | "lock"
        )
    )
}

/// Returns `true` when `name` is a generic ORM/library placeholder rather than a concrete database.
pub fn is_generic_orm_database_name(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "typeorm"
            | "sequelize"
            | "prisma"
            | "drizzle"
            | "knex"
            | "kysely"
            | "mikro-orm"
            | "objection"
            | "entityframework"
            | "efcore"
            | "dapper"
            | "hibernate"
            | "nhibernate"
            | "jpa"
            | "jooq"
            | "sqlalchemy"
            | "django-orm"
            | "gorm"
            | "sqlx"
            | "diesel"
            | "sea-orm"
            | "activerecord"
            | "eloquent"
            | "doctrine"
    )
}

/// Infers a concrete [`DatabaseEngineKind`] from a dependency package name (e.g. `pg`, `mysql2`,
/// `@google-cloud/bigquery`, `@clickhouse/client`, `mongoose`, `ioredis`).
pub fn infer_db_engine_from_package(pkg: &str) -> Option<DatabaseEngineKind> {
    let low = pkg.trim().to_ascii_lowercase();
    if matches!(
        low.as_str(),
        "pg" | "postgres" | "postgresql" | "npgsql" | "psycopg2" | "psycopg" | "asyncpg" | "lib/pq"
    ) || low.contains("postgres")
        || low.contains("npgsql")
        || low.contains("pgx")
    {
        return Some(DatabaseEngineKind::PostgreSql);
    }
    if matches!(low.as_str(), "mysql" | "mysql2" | "pymysql" | "aiomysql")
        || low.contains("mysql")
        || low.contains("mariadb")
    {
        return Some(DatabaseEngineKind::MySql);
    }
    if low.contains("bigquery") {
        return Some(DatabaseEngineKind::BigQuery);
    }
    if low.contains("clickhouse") {
        return Some(DatabaseEngineKind::ClickHouse);
    }
    if matches!(low.as_str(), "mssql" | "tedious")
        || low.contains("sqlserver")
        || low.contains("sqlclient")
    {
        return Some(DatabaseEngineKind::SqlServer);
    }
    if matches!(low.as_str(), "mongodb" | "mongoose" | "pymongo" | "motor")
        || low.contains("mongodb")
    {
        return Some(DatabaseEngineKind::MongoDb);
    }
    if matches!(low.as_str(), "sqlite" | "sqlite3" | "better-sqlite3" | "rusqlite")
        || low.contains("sqlite")
    {
        return Some(DatabaseEngineKind::Sqlite);
    }
    if matches!(low.as_str(), "redis" | "ioredis" | "node-redis" | "go-redis")
        || low.contains("redis")
    {
        return Some(DatabaseEngineKind::Redis);
    }
    None
}

/// Returns `true` when a package name indicates a frontend SPA/UI application framework.
pub fn is_frontend_app_package(pkg: &str) -> bool {
    let low = pkg.trim().to_ascii_lowercase();
    matches!(
        low.as_str(),
        "@angular/core"
            | "@angular/platform-browser"
            | "react-dom"
            | "vue"
            | "svelte"
            | "next"
            | "nuxt"
            | "astro"
            | "solid-js"
            | "@ionic/angular"
            | "@ionic/react"
            | "electron"
    )
}

/// Returns `true` when a project manifest `project_type` represents a serverless/background worker.
pub fn is_worker_project_type(project_type: &str) -> bool {
    let low = project_type.trim().to_ascii_lowercase();
    low.contains("worker") || low.contains("function") || low.contains("lambda")
}

/// Architectural role implied by a Layer 4 `EntryPoint.kind` label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryPointRole {
    ServiceBootstrap,
    Worker,
    Cli,
    Other,
}

/// Classifies an `EntryPoint.kind` string into a typed [`EntryPointRole`].
pub fn classify_entrypoint_role(kind: &str) -> EntryPointRole {
    let low = kind.trim().to_ascii_lowercase();
    if low.contains("bootstrap") || low.contains("server") || low.contains("http") {
        EntryPointRole::ServiceBootstrap
    } else if low.contains("worker")
        || low.contains("queue")
        || low.contains("cron")
        || low.contains("scheduled")
        || low.contains("background")
    {
        EntryPointRole::Worker
    } else if low.contains("cli")
        || matches!(
            low.as_str(),
            "bin" | "main" | "main-method" | "python-main" | "top-level" | "executable"
        )
    {
        EntryPointRole::Cli
    } else {
        EntryPointRole::Other
    }
}

/// Default fallback semantic vocabulary shared across languages without bespoke profile entries.
pub mod default_vocab {
    pub const TEST_ANNOTATIONS: &[&str] =
        &["Test", "Fact", "Theory", "test", "pytest.mark", "TestMethod"];
    pub const TRANSACTION_METHODS: &[&str] = &[
        "BeginTransaction",
        "BeginTransactionAsync",
        "transaction",
        "begin_tx",
    ];
    pub const TRANSACTION_ANNOTATIONS: &[&str] = &["Transactional"];
    pub const CACHE_READ_METHODS: &[&str] =
        &["GetStringAsync", "TryGetValue", "hget", "mget", "cache_get"];
    pub const CACHE_WRITE_METHODS: &[&str] = &["SetStringAsync", "hset", "setex", "cache_set"];
    pub const CACHE_INVALIDATE_METHODS: &[&str] =
        &["RemoveAsync", "evict", "del", "invalidate", "CacheEvict"];
    pub const AUTH_ANNOTATIONS: &[&str] = &[
        "Authorize",
        "AllowAnonymous",
        "PreAuthorize",
        "Secured",
        "RolesAllowed",
        "UseGuards",
    ];
    pub const JOB_ANNOTATIONS: &[&str] = &[
        "Scheduled",
        "Cron",
        "RecurringJob",
        "FunctionName",
        "TimerTrigger",
    ];
    pub const CQRS_PUBLISH_METHODS: &[&str] = &[
        "Publish",
        "PublishAsync",
        "Send",
        "SendAsync",
        "dispatch",
        "emit",
    ];
    pub const CQRS_HANDLER_BASES: &[&str] = &[
        "IRequestHandler",
        "INotificationHandler",
        "IConsumer",
        "CommandHandler",
        "QueryHandler",
        "EventHandler",
    ];
    pub const DB_CONTEXT_BASES: &[&str] = &["DbContext", "IdentityDbContext"];
    pub const ENTITY_SET_WRAPPERS: &[&str] = &["DbSet"];
    pub const SQL_SINK_METHODS: &[&str] = &[
        "Query",
        "QueryAsync",
        "Execute",
        "ExecuteAsync",
        "FromSqlRaw",
        "ExecuteSqlRaw",
        "prepare",
        "rawQuery",
    ];
    pub const HTTP_CLIENT_METHODS: &[&str] = &[
        "GetAsync",
        "PostAsync",
        "PutAsync",
        "DeleteAsync",
        "PatchAsync",
        "fetch",
        "axios",
    ];
    pub const ROUTE_MOUNT_METHODS: &[&str] = &["use", "MapGroup", "include_router", "mount", "nest"];
    pub const GLOBAL_PREFIX_METHODS: &[&str] = &["setGlobalPrefix", "UsePathBase"];

    /// Default directory names excluded during workspace discovery.
    pub const DEFAULT_IGNORE_DIRS: &[&str] = &[
        ".git",
        ".vscode",
        ".hg",
        ".svn",
        ".ce",
        ".codeexplorer",
        ".packages",
        ".agents",
        ".gemini",
        ".claude",
        ".cursor",
        ".codex",
        ".worktrees",
        ".turbo",
        "worktrees",
        "scratch",
        "third_party",
        "thirdparty",
        "3rdparty",
        "node_modules",
        "target",
        "obj",
        "bin",
        ".venv",
        "venv",
        "__pycache__",
        ".pytest_cache",
        ".mypy_cache",
        ".next",
        ".nuxt",
        "dist",
        "build",
        "out",
        ".gradle",
        ".idea",
        "vendor",
    ];

    /// Predicate-bearing collection scan method names (`SIG-M-R-003`).
    pub const PREDICATE_LINEAR_SCAN_METHODS: &[&str] = &[
        "FirstOrDefault",
        "First",
        "SingleOrDefault",
        "Single",
        "LastOrDefault",
        "Last",
        "Find",
        "FindAll",
        "FindIndex",
        "FindLast",
        "RemoveAll",
        "Where",
        "Any",
        "All",
        "Count",
        "find",
        "findIndex",
        "filter",
        "some",
        "every",
    ];

    /// Collection variable suffixes treated as small bounded sets during loop analysis.
    pub const BOUNDED_SOURCE_SUFFIXES: &[&str] = &[
        "Suffixes",
        "Prefixes",
        "Extensions",
        "Attributes",
        "Tokens",
        "Keywords",
        "Markers",
        "Headers",
        "Chars",
        "Delimiters",
        "Patterns",
    ];

    /// Lookup map suffixes indicating unpartitioned global iteration inside loops.
    pub const UNPARTITIONED_LOOKUP_SUFFIXES: &[&str] = &[
        "Lookup",
        "ById",
        "ByName",
        "ByFile",
        "ByFileName",
        "ByType",
        "ByPath",
        "ByKey",
        "ByProject",
        "ByProjectId",
        "ByCanonical",
        "BySymbol",
        "ByShape",
        "ByScope",
        "Dictionary",
        "Registry",
    ];

    /// Global collection tokens indicating unpartitioned workspace-scale iteration.
    pub const UNPARTITIONED_GLOBAL_TOKENS: &[&str] = &[
        "AllFiles",
        "AllProjects",
        "AllTrees",
        "AllRelationships",
        "AllResources",
        "GlobalReferences",
        "GlobalSymbols",
        "GlobalBindingsLookup",
        "GlobalProjectDependencies",
        "KnownFiles",
        "FileScopedSymbols",
        "OverloadedFileScopedSymbols",
        "ProjectsInDepGraph",
        "WorkspaceFiles",
    ];
}

/// Fills empty loop-classification slices on a language's [`ce_uast::enricher::ScopeAnalysisProfile`]
/// from [`default_vocab`] so `ce-uast` itself stays 100% free of hardcoded language tables.
pub const fn enrich_scope_profile(
    mut profile: ce_uast::enricher::ScopeAnalysisProfile<'static>,
) -> ce_uast::enricher::ScopeAnalysisProfile<'static> {
    if profile.predicate_linear_scan_methods.is_empty() {
        profile.predicate_linear_scan_methods = default_vocab::PREDICATE_LINEAR_SCAN_METHODS;
    }
    if profile.bounded_source_suffixes.is_empty() {
        profile.bounded_source_suffixes = default_vocab::BOUNDED_SOURCE_SUFFIXES;
    }
    if profile.unpartitioned_lookup_suffixes.is_empty() {
        profile.unpartitioned_lookup_suffixes = default_vocab::UNPARTITIONED_LOOKUP_SUFFIXES;
    }
    if profile.unpartitioned_global_tokens.is_empty() {
        profile.unpartitioned_global_tokens = default_vocab::UNPARTITIONED_GLOBAL_TOKENS;
    }
    profile
}

/// Infers canonical cloud provider (`"GCP"`, `"AWS"`, `"Azure"`, `"Cloudflare"`) for a `Database`
/// from its typed [`ce_ontology::DatabaseEngineKind`] or naming convention (matching v1 `Database -[:HOSTED_IN]-> Cloud`).
pub fn infer_cloud_provider_for_database(
    engine: Option<ce_ontology::DatabaseEngineKind>,
    db_name: &str,
) -> Option<&'static str> {
    if let Some(eng) = engine {
        match eng {
            ce_ontology::DatabaseEngineKind::BigQuery
            | ce_ontology::DatabaseEngineKind::Firestore => return Some("GCP"),
            ce_ontology::DatabaseEngineKind::DynamoDb
            | ce_ontology::DatabaseEngineKind::Redshift
            | ce_ontology::DatabaseEngineKind::Athena => return Some("AWS"),
            ce_ontology::DatabaseEngineKind::CosmosDb => return Some("Azure"),
            ce_ontology::DatabaseEngineKind::D1 => return Some("Cloudflare"),
            _ => {}
        }
    }
    let low = db_name.to_ascii_lowercase();
    if low.contains("bigquery") || low.contains("gcp") || low.contains("firestore") || low.contains("spanner") || low.contains("cloudsql") {
        Some("GCP")
    } else if low.contains("dynamodb") || low.contains("redshift") || low.contains("aws") || low.contains("rds") || low.contains("aurora") {
        Some("AWS")
    } else if low.contains("cosmos") || low.contains("azure") {
        Some("Azure")
    } else if low.contains("supabase") {
        Some("Supabase")
    } else {
        None
    }
}

/// Infers canonical cloud provider (`"GCP"`, `"AWS"`, `"Azure"`, `"Cloudflare"`, `"Supabase"`, `"Stripe"`) for an
/// `ExternalService` target URL or host (matching v1 `ExternalService -[:HOSTED_IN]-> Cloud`).
#[inline]
fn contains_ascii_ci(haystack: &str, needle: &[u8]) -> bool {
    let hb = haystack.as_bytes();
    if needle.is_empty() || needle.len() > hb.len() {
        return false;
    }
    let first = needle[0];
    let limit = hb.len() - needle.len();
    let mut i = 0;
    while i <= limit {
        if hb[i].to_ascii_lowercase() == first && hb[i..i + needle.len()].eq_ignore_ascii_case(needle)
        {
            return true;
        }
        i += 1;
    }
    false
}

#[inline]
fn starts_with_ascii_ci(haystack: &str, prefix: &[u8]) -> bool {
    let hb = haystack.as_bytes();
    hb.len() >= prefix.len() && hb[..prefix.len()].eq_ignore_ascii_case(prefix)
}

pub fn infer_cloud_provider_for_external(target: &str) -> Option<&'static str> {
    if target.len() < 3 {
        return None;
    }
    if contains_ascii_ci(target, b"googleapis.com")
        || contains_ascii_ci(target, b"cloudfunctions.net")
        || contains_ascii_ci(target, b"run.app")
        || contains_ascii_ci(target, b"gcp")
    {
        Some("GCP")
    } else if contains_ascii_ci(target, b"amazonaws.com") || contains_ascii_ci(target, b"aws.") {
        Some("AWS")
    } else if contains_ascii_ci(target, b"azurewebsites.net")
        || contains_ascii_ci(target, b"azure.com")
        || contains_ascii_ci(target, b"windows.net")
    {
        Some("Azure")
    } else if contains_ascii_ci(target, b"cloudflare.com")
        || contains_ascii_ci(target, b"workers.dev")
    {
        Some("Cloudflare")
    } else if contains_ascii_ci(target, b"supabase") {
        Some("Supabase")
    } else if contains_ascii_ci(target, b"stripe.com")
        || target.eq_ignore_ascii_case("stripe")
        || starts_with_ascii_ci(target, b"sk_live_")
        || starts_with_ascii_ci(target, b"sk_test_")
        || starts_with_ascii_ci(target, b"pk_live_")
        || starts_with_ascii_ci(target, b"pk_test_")
        || starts_with_ascii_ci(target, b"rk_live_")
    {
        Some("Stripe")
    } else {
        None
    }
}

/// Returns `true` when an `EntryPoint.kind` represents an explicit executable entry point
/// (`main-method`, framework bootstrap, CLI bin, worker entry) rather than passive top-level script statements.
pub fn is_executable_entrypoint_kind(kind: &str) -> bool {
    !kind.eq_ignore_ascii_case("top-level")
}

/// Returns `true` when a dependency package name belongs to a background-job / queue worker framework.
pub fn is_worker_package(pkg_name: &str) -> bool {
    let low = pkg_name.to_ascii_lowercase();
    let leaf = low.rsplit('/').next().unwrap_or(&low);
    matches!(
        leaf,
        "apalis"
            | "apalis-core"
            | "apalis-sql"
            | "apalis-redis"
            | "apalis-cron"
            | "asynq"
            | "agenda"
            | "bullmq"
            | "bull"
            | "celery"
            | "dramatiq"
            | "rq"
            | "hangfire"
            | "quartz"
            | "sidekiq"
            | "machinery"
            | "temporalio"
            | "rdkafka"
            | "kafka-go"
            | "sarama"
            | "lapin"
    ) || low.starts_with("apalis-")
        || low.contains("/asynq")
        || low.contains("/kafka-go")
        || low.contains("/sarama")
}

/// Returns `true` when a dependency package name is an explicit HTTP/web-server framework.
pub fn is_web_service_package(pkg_name: &str) -> bool {
    let low = pkg_name.to_ascii_lowercase();
    is_standalone_web_service_package(pkg_name)
        || low.contains("spring-boot-starter-web")
        || low.contains("spring-boot-starter-webflux")
}

/// Returns `true` when a web framework package by itself promotes a manifest-`Library` project
/// (such as legacy ASP.NET Framework or PHP Laravel/Symfony) to `Service` even without an
/// explicit server plugin or entry point. Excludes `spring-boot-starter-web*` because JVM
/// multi-module helper libraries routinely depend on it without applying the Spring Boot plugin.
pub fn is_standalone_web_service_package(pkg_name: &str) -> bool {
    let low = pkg_name.to_ascii_lowercase();
    low.starts_with("microsoft.aspnet.webapi")
        || low.starts_with("microsoft.aspnet.mvc")
        || low == "microsoft.aspnetcore.app"
        || low == "microsoft.aspnetcore.app.ref"
        || low == "microsoft.aspnetcore.all"
        || low == "symfony/symfony"
        || low == "symfony/framework-bundle"
        || low == "laravel/framework"
}

/// Returns `true` when a manifest parser emitted a generic placeholder project name
/// that should fall back to the project's directory or workspace root name.
pub fn is_placeholder_project_name(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "python-project"
            | "gradle-project"
            | "terraform-root"
            | "coldfusion-app"
            | "rust-crate"
            | "go-module"
    )
}

/// Returns `true` when a project name or relative directory clearly designates a test suite.
pub fn is_test_project_hint(name: &str, rel_dir: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let p = format!("/{}/", rel_dir.replace('\\', "/").trim_matches('/').to_ascii_lowercase());
    n.ends_with("-tests")
        || n.ends_with("-test")
        || n.ends_with(".tests")
        || n.ends_with(".test")
        || n.ends_with(".unittests")
        || n.ends_with(".integrationtests")
        || n == "e2e"
        || n == "tests"
        || p.contains("/tests/")
        || p.contains("/test/")
        || p.contains("/e2e/")
        || p.contains("/__tests__/")
}

/// Returns `true` for infrastructure-as-code ecosystems whose stacks default to `Service`.
pub fn is_infra_service_ecosystem(ecosystem: &str) -> bool {
    matches!(
        ecosystem.to_ascii_lowercase().as_str(),
        "terraform" | "terragrunt"
    )
}

/// Returns `true` when an annotation/decorator designates a background or scheduled `Job`.
pub fn is_job_annotation(clean_attr: &str) -> bool {
    matches!(
        clean_attr.to_ascii_lowercase().as_str(),
        "task" | "shared_task" | "scheduled" | "cron" | "backgroundjob" | "recurringjob"
    )
}

/// Returns `true` when a base class/interface designates a background worker `Job` type.
pub fn is_job_base_type(base_type: &str) -> bool {
    let short = base_type
        .rsplit(['.', ':', '\\'])
        .next()
        .unwrap_or(base_type)
        .split('<')
        .next()
        .unwrap_or(base_type)
        .trim();
    matches!(short, "BackgroundService" | "IHostedService" | "IJob")
}

/// Returns `true` when a directory leaf name is a generic structural container rather than a
/// service or project identifier.
pub fn is_generic_project_folder(dir_leaf: &str) -> bool {
    matches!(
        dir_leaf.trim().to_ascii_lowercase().as_str(),
        "" | "."
            | "src"
            | "app"
            | "apps"
            | "lib"
            | "libs"
            | "libraries"
            | "packages"
            | "modules"
            | "shared"
            | "common"
            | "core"
            | "main"
            | "dist"
            | "build"
            | "server"
            | "client"
            | "web"
            | "api"
            | "frontend"
            | "backend"
            | "service"
            | "services"
            | "test"
            | "tests"
            | "e2e"
            | "scripts"
            | "bin"
            | "cmd"
            | "pkg"
            | "internal"
            | "config"
            | "infra"
            | "terraform"
    )
}

/// Normalizes a hostname label, template variable, route prefix, or project name/folder into a
/// compact alphanumeric service stem for cross-service matching.
pub fn normalize_service_stem(raw: &str) -> String {
    let mut s = raw.trim().to_ascii_lowercase();
    for pref in [
        "process.env.",
        "environment.",
        "env.",
        "config.",
        "this.",
        "base_url_",
    ] {
        if let Some(rest) = s.strip_prefix(pref) {
            s = rest.to_owned();
        }
    }
    for pref in [
        "internal-service-",
        "integration-service-",
        "external-service-",
        "internal_service_",
        "integration_service_",
        "external_service_",
        "internal-",
        "internal_",
        "service-",
        "service_",
        "rest-",
        "rest_",
        "grpc-",
        "grpc_",
    ] {
        if let Some(rest) = s.strip_prefix(pref)
            && !rest.is_empty()
        {
            s = rest.to_owned();
            break;
        }
    }
    for _ in 0..2 {
        let mut stripped = None;
        for suf in [
            "-staging",
            "-production",
            "-prod",
            "-stage",
            "-dev",
            "-local",
            "_service",
            "-service",
            "_svc",
            "-svc",
            "_host",
            "-host",
            "_url",
            "-url",
            "_uri",
            "-uri",
            "_api",
            "-api",
            "_endpoint",
            "-endpoint",
            "_client",
            "-client",
            "_base",
            "-base",
        ] {
            if let Some(rest) = s.strip_suffix(suf)
                && !rest.is_empty()
            {
                stripped = Some(rest.to_owned());
                break;
            }
        }
        if let Some(next) = stripped {
            s = next;
        } else {
            break;
        }
    }
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect()
}

/// Returns `true` when a normalized service stem is too generic to identify a workspace service.
pub fn is_generic_service_stem(stem: &str) -> bool {
    matches!(
        stem,
        "" | "app"
            | "api"
            | "svc"
            | "service"
            | "services"
            | "host"
            | "url"
            | "uri"
            | "base"
            | "baseurl"
            | "apiurl"
            | "serviceurl"
            | "endpoint"
            | "localhost"
            | "unknownservice"
            | "server"
            | "client"
            | "web"
            | "http"
            | "https"
            | "main"
            | "core"
            | "common"
            | "shared"
            | "config"
            | "env"
            | "environment"
            | "data"
            | "test"
            | "prod"
            | "dev"
            | "stage"
            | "staging"
            | "local"
            | "internal"
            | "external"
            | "default"
            | "gateway"
            | "proxy"
            | "portal"
            | "admin"
            | "auth"
            | "login"
            | "health"
            | "status"
            | "ping"
            | "metrics"
            | "graphql"
            | "ws"
            | "wss"
    )
}

/// Returns `true` when a raw identifier/segment explicitly carries a service/host/url affix
/// (e.g. `action_scheduler_service`, `bff_service`, `DOMAIN_V2_HOST`, `notifier_url`).
pub fn has_explicit_service_affix(raw: &str) -> bool {
    let low = raw.trim().to_ascii_lowercase();
    for suf in [
        "_service", "-service", "_svc", "-svc", "_host", "-host", "_url", "-url", "_uri", "-uri",
    ] {
        if low.ends_with(suf) && low.len() > suf.len() + 1 {
            return true;
        }
    }
    false
}

/// Returns `true` when a bare method name is a generic HTTP/client verb (`get`, `post`, `send`, etc.)
/// that should not be treated as a domain-specific URL/route parameter sink without a receiver.
pub fn is_bare_http_verb_name(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "get"
            | "post"
            | "put"
            | "delete"
            | "patch"
            | "head"
            | "options"
            | "request"
            | "send"
            | "create"
            | "open"
            | "call"
    )
}

/// Returns `true` when a short base type/interface name designates an integration or domain event.
pub fn is_event_base_type_name(short: &str) -> bool {
    matches!(
        short,
        "IntegrationEvent"
            | "IIntegrationEvent"
            | "DomainEvent"
            | "IDomainEvent"
            | "IEvent"
            | "Event"
    )
}

/// Returns `true` when a message/type name conventionally denotes an event.
pub fn is_event_type_name(name: &str) -> bool {
    name.ends_with("Event")
}

/// Returns `true` when a method name on or calling a publisher service signals event/outbox publishing.
pub fn is_event_publisher_wrapper_method(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    low.contains("event")
        || low.contains("publish")
        || low.contains("emit")
        || low.contains("dispatch")
        || low.contains("enqueue")
        || low.contains("outbox")
}

/// Detects standard auto-generated source file markers in the leading header (first 512 bytes).
pub fn is_generated_source_header(source: &str) -> bool {
    let mut end = source.len().min(512);
    while end > 0 && !source.is_char_boundary(end) {
        end -= 1;
    }
    let head = source[..end].to_ascii_lowercase();
    head.contains("<auto-generated")
        || head.contains("code generated by")
        || head.contains("do not edit")
        || head.contains("generated by the protocol buffer compiler")
}

/// Returns `true` when a file path denotes a generated TypeScript/JavaScript API client.
pub fn is_generated_api_client_path(path: &str) -> bool {
    let b = path.as_bytes();
    (b.len() >= 7 && b[b.len() - 7..].eq_ignore_ascii_case(b".gen.ts"))
        || (b.len() >= 7 && b[b.len() - 7..].eq_ignore_ascii_case(b".gen.js"))
}

/// Returns `true` when a project's canonical role string represents a network-callable service/worker
/// rather than a passive library, client app, or CLI tool.
pub fn is_callable_project_role(role: &str) -> bool {
    !role.eq_ignore_ascii_case("Library")
        && !role.eq_ignore_ascii_case("App")
        && !role.eq_ignore_ascii_case("CliTool")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ce_uast::TextSpan;
    use serde_json::json;

    #[test]
    fn extract_file_directive_reads_build_property_directive() {
        let mut arena = UastArena::new();
        let k = arena.intern_str("directive");
        let v = arena.intern_str("use server");
        let bp = arena.alloc(TextSpan::EMPTY, NodePayload::BuildProperty { key: k, value: v });
        let kids = arena.push_children(&[bp]);
        let doc = arena.alloc(TextSpan::EMPTY, NodePayload::Document { children: kids });
        arena.root = Some(doc);

        assert_eq!(
            extract_file_directive(&arena, doc, "").as_deref(),
            Some("use server")
        );

        let sem = crate::DefaultLanguageSemantics(ParserId("typescript"));
        let ctx = SemanticFileContext::new("src/actions.ts", "'use server';\n");
        let delta = apply_uast_hook_typed(
            &sem,
            &arena,
            doc,
            &ctx,
            FileSemantics::default(),
            Vec::new(),
        );
        assert_eq!(delta.file_directive.as_deref(), Some("use server"));
    }

    #[test]
    fn convert_extracted_node_forwards_typed_properties() {
        let ep = ExtractedNode::new("ep:1", NodeKind::Endpoint, "POST:/refund")
            .with_prop("http_method", "POST")
            .with_prop("route", "/refund")
            .with_prop("required_roles", "Admin,Manager")
            .with_prop("is_anonymous", true)
            .with_prop("request_type", "RefundReq")
            .with_prop("response_type", "RefundRes")
            .with_prop("operation_type", "Mutation")
            .with_prop("status_code", "201")
            .with_prop("summary", "Issue refund");
        let g_ep = convert_extracted_node(&ep).expect("endpoint");
        match g_ep.data {
            NodeData::Endpoint(p) => {
                assert_eq!(p.required_roles.as_deref(), Some("Admin,Manager"));
                assert!(p.is_anonymous);
                assert_eq!(p.request_type.as_deref(), Some("RefundReq"));
                assert_eq!(p.response_type.as_deref(), Some("RefundRes"));
                assert_eq!(p.operation_type.as_deref(), Some("Mutation"));
                assert_eq!(p.status_code.as_deref(), Some("201"));
                assert_eq!(p.summary.as_deref(), Some("Issue refund"));
            }
            other => panic!("unexpected: {other:?}"),
        }

        let func = ExtractedNode::new("fn:1", NodeKind::Function, "it_works")
            .with_prop("is_test", true)
            .with_prop("test_framework", "jest");
        let g_fn = convert_extracted_node(&func).expect("function");
        match g_fn.data {
            NodeData::Function(p) => {
                assert_eq!(p.test_framework.as_deref(), Some("jest"));
                assert!(p.is_test);
            }
            other => panic!("unexpected: {other:?}"),
        }

        let proc = ExtractedNode::new("proc:1", NodeKind::Procedure, "trg_audit")
            .with_prop("sub_kind", "trigger");
        let g_proc = convert_extracted_node(&proc).expect("procedure");
        match g_proc.data {
            NodeData::Procedure(p) => {
                assert_eq!(p.sub_kind.as_deref(), Some("trigger"));
            }
            other => panic!("unexpected: {other:?}"),
        }

        let proj = ExtractedNode::new("proj:1", NodeKind::Project, "orders-api")
            .with_prop("ecosystem", "dotnet")
            .with_prop("project_type", "web-api")
            .with_prop("role", "Service")
            .with_prop("primary_role", "Service")
            .with_prop("secondary_roles", json!(["Worker", "Messaging"]))
            .with_prop("all_roles", json!(["Service", "Worker", "Messaging"]))
            .with_prop("architectural_subsystem", "Orders");
        let g_proj = convert_extracted_node(&proj).expect("project");
        match g_proj.data {
            NodeData::Project(p) => {
                assert_eq!(p.primary_role.as_deref(), Some("Service"));
                assert_eq!(p.secondary_roles, vec!["Worker", "Messaging"]);
                assert_eq!(p.all_roles, vec!["Service", "Worker", "Messaging"]);
                assert_eq!(p.architectural_subsystem.as_deref(), Some("Orders"));
            }
            other => panic!("unexpected: {other:?}"),
        }

        let lit = ExtractedNode::new("lit:1", NodeKind::CallLiteral, "/api/orders")
            .with_prop("value", "/api/orders")
            .with_prop("callee", "HttpGet")
            .with_prop("role", "routing")
            .with_prop("literal_kind", "string")
            .with_prop("line", 12)
            .with_prop("column", 5)
            .with_prop("arg_index", 0);
        let g_lit = convert_extracted_node(&lit).expect("call literal");
        match g_lit.data {
            NodeData::CallLiteral(p) => {
                assert_eq!(p.callee.as_deref(), Some("HttpGet"));
                assert_eq!(p.role, CallLiteralRole::Routing);
                assert_eq!(p.value, "/api/orders");
                assert_eq!(p.line, 12);
                assert_eq!(p.col, 5);
            }
            other => panic!("unexpected: {other:?}"),
        }

        let ty = ExtractedNode::new("ty:1", NodeKind::Type, "GetOrderQueryHandler")
            .with_prop("implements", json!(["IQueryHandler<GetOrderQuery, OrderDto>"]));
        let g_ty = convert_extracted_node(&ty).expect("type");
        match g_ty.data {
            NodeData::Type(p) => {
                assert_eq!(p.implements, vec!["IQueryHandler<GetOrderQuery, OrderDto>"]);
            }
            other => panic!("unexpected: {other:?}"),
        }
    }
}
