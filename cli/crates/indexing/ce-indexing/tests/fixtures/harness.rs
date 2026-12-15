//! Self-contained synthetic pure-UAST `PlatformPlugin` fixtures for `ce-indexing` tests.
//!
//! Uses only `ce_parser_sdk` + `ce_uast` — zero `tree-sitter`, zero `parsers/*`, zero `rusqlite`.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use ce_indexing::{
    CallSemanticAction, CallSemanticRule, ExtensionRuleSet, LanguageSemantics, SemanticsRegistry,
};
use ce_ontology::{EndpointProtocol, EndpointVerb};
use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, ParserRegistry, PlatformPlugin, ProjectParser,
};
use ce_storage::GraphStore;
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, CollectionSyntaxKind, ControlFlowKind, DependencyScope,
    FunctionSyntaxKind, LiteralSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange,
    ParameterPassingMode, ProjectRefKind, ProjectRoleHint, PropertySheetKind, SourceSlice,
    SyntaxModifiers, TextSpan, TypeRefKind, TypeSyntaxKind, UastArena,
};

static NEXT_TMP_ID: AtomicU64 = AtomicU64::new(1);

pub struct TempWorkspace {
    pub root: PathBuf,
}

impl TempWorkspace {
    pub fn new(prefix: &str) -> Self {
        let id = NEXT_TMP_ID.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ce-indexing-{prefix}-{}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create temp workspace");
        Self { root }
    }

    pub fn write(&self, rel: &str, content: &str) {
        let path = self.root.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent dir");
        }
        std::fs::write(&path, content).expect("write fixture file");
    }

    pub fn remove(&self, rel: &str) {
        let _ = std::fs::remove_file(self.root.join(rel));
    }

    pub fn db_path(&self, name: &str) -> PathBuf {
        self.root.join(".ce").join(name)
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

pub const DEMO_CODE_ID: ParserId = ParserId("demo_code");
pub const DEMO_WEB_ID: ParserId = ParserId("demo_web");
pub const DEMO_JSON_ID: ParserId = ParserId("demo_json");
pub const DEMO_PROJ_ID: ParserId = ParserId("demo.proj");
pub const DEMO_PROPS_ID: ParserId = ParserId("demo.props");
pub const DEMO_WEB_PROJ_ID: ParserId = ParserId("demo.webproj");

/// Simple line-oriented DSL lowering straight into canonical `ce_uast::UastArena`:
/// - `ns <Name>`
/// - `const <Name> = <Value>`
/// - `type <Name> [: <Base1>, <Base2>] [@<Attr>] [@Route(<path>)]`
/// - `member <Name>: <Type>`
/// - `fn [async] <Name>(<p>:<T>, ...) [@<Attr>[(<arg>)]] [loop]`
/// - `call [recv.]<method>(<arg1>, <arg2>)`
/// - `end`
struct DemoCodeParser {
    id: ParserId,
    ext: &'static [&'static str],
    family: u8,
}

impl FileParser for DemoCodeParser {
    fn id(&self) -> ParserId {
        self.id
    }

    fn extensions(&self) -> &'static [&'static str] {
        self.ext
    }

    fn runtime_family(&self) -> u8 {
        self.family
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let mut arena = UastArena::with_capacity(64);
        let mut doc_kids = Vec::new();
        let mut ns_name: Option<SourceSlice> = None;

        let lines: Vec<&str> = ctx.source.lines().collect();
        let mut i = 0usize;
        while i < lines.len() {
            let line_0 = i as u32;
            let trimmed = lines[i].trim();
            i += 1;
            if trimmed.is_empty() || trimmed.starts_with("//") {
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix("ns ") {
                ns_name = Some(arena.intern_str(rest.trim()));
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix("const ")
                && let Some((k, v)) = rest.split_once('=')
            {
                let ks = arena.intern_str(k.trim());
                let vs = arena.intern_str(v.trim());
                let lit = arena.alloc(
                    span(line_0),
                    NodePayload::LiteralExpression {
                        kind: LiteralSyntaxKind::String,
                        value: vs,
                    },
                );
                let mut mods = SyntaxModifiers::NONE;
                mods.insert(SyntaxModifiers::CONST);
                mods.insert(SyntaxModifiers::PUBLIC);
                let var_id = arena.alloc(
                    span(line_0),
                    NodePayload::VariableDeclaration {
                        name: ks,
                        modifiers: mods,
                        is_global: true,
                        type_ref: None,
                        initializer: Some(lit),
                    },
                );
                doc_kids.push(var_id);
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix("type ") {
                let (t_node, next_i) = parse_type_block(&mut arena, rest, line_0, &lines, i);
                i = next_i;
                doc_kids.push(t_node);
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix("fn ") {
                let (f_node, next_i) = parse_fn_block(&mut arena, rest, line_0, &lines, i);
                i = next_i;
                doc_kids.push(f_node);
                continue;
            }
        }

        let final_kids = if let Some(ns) = ns_name {
            let ns_range = arena.push_children(&doc_kids);
            let ns_id = arena.alloc(
                span(0),
                NodePayload::NamespaceDeclaration {
                    name: ns,
                    modifiers: SyntaxModifiers::NONE,
                    is_file_scoped: true,
                    children: ns_range,
                },
            );
            arena.push_children(&[ns_id])
        } else {
            arena.push_children(&doc_kids)
        };
        let root = arena.alloc(
            span(0),
            NodePayload::Document {
                children: final_kids,
            },
        );
        Ok((arena, root))
    }
}

fn parse_type_block(
    arena: &mut UastArena,
    header: &str,
    start_line: u32,
    lines: &[&str],
    mut i: usize,
) -> (NodeId, usize) {
    let mut ann_ids = Vec::new();
    let mut base_ids = Vec::new();
    let mut head_part = header;
    while let Some(at_pos) = head_part.rfind('@') {
        let attr_raw = head_part[at_pos + 1..].trim();
        ann_ids.push(alloc_annotation(arena, attr_raw, start_line));
        head_part = head_part[..at_pos].trim();
    }
    ann_ids.reverse();

    let (tname, bases_str) = match head_part.split_once(':') {
        Some((n, b)) => (n.trim(), Some(b.trim())),
        None => (head_part.trim(), None),
    };
    if let Some(bs) = bases_str {
        for raw_b in bs.split('|') {
            let b = raw_b.trim();
            if b.is_empty() {
                continue;
            }
            let tr = alloc_type_ref(arena, b, start_line);
            base_ids.push(arena.alloc(
                span(start_line),
                NodePayload::BaseTypeClause {
                    type_ref: tr,
                    is_interface: b.starts_with('I') && b.len() > 1,
                },
            ));
        }
    }

    let mut members = Vec::new();
    while i < lines.len() {
        let l0 = i as u32;
        let t = lines[i].trim();
        i += 1;
        if t == "end" {
            break;
        }
        if let Some(mrest) = t.strip_prefix("member ")
            && let Some((mn, mt)) = mrest.split_once(':')
        {
            let ms = arena.intern_str(mn.trim());
            let tr = alloc_type_ref(arena, mt.trim(), l0);
            members.push(arena.alloc(
                span(l0),
                NodePayload::MemberDeclaration {
                    kind: MemberSyntaxKind::Property,
                    name: ms,
                    modifiers: SyntaxModifiers::PUBLIC,
                    type_ref: Some(tr),
                    initializer: None,
                    annotations: NodeRange::EMPTY,
                },
            ));
        } else if let Some(frest) = t.strip_prefix("fn ") {
            let (fn_id, next_i) = parse_fn_block(arena, frest, l0, lines, i);
            i = next_i;
            members.push(fn_id);
        }
    }

    let name_s = arena.intern_str(tname);
    let anns = arena.push_children(&ann_ids);
    let bases = arena.push_children(&base_ids);
    let mems = arena.push_children(&members);
    let tid = arena.alloc(
        TextSpan {
            start_byte: 0,
            end_byte: 0,
            start_line,
            start_col: 0,
            end_line: (i.saturating_sub(1)) as u32,
            end_col: 0,
        },
        NodePayload::TypeDeclaration {
            kind: TypeSyntaxKind::Class,
            name: name_s,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: anns,
            base_types: bases,
            members: mems,
        },
    );
    (tid, i)
}

fn parse_fn_block(
    arena: &mut UastArena,
    header: &str,
    start_line: u32,
    lines: &[&str],
    mut i: usize,
) -> (NodeId, usize) {
    let mut mods = SyntaxModifiers::PUBLIC;
    let mut rest = header.trim();
    if let Some(after) = rest.strip_prefix("async ") {
        mods.insert(SyntaxModifiers::ASYNC);
        rest = after.trim();
    }
    let has_loop = rest.ends_with(" loop");
    if has_loop {
        rest = rest.trim_end_matches(" loop").trim();
    }
    let mut ann_ids = Vec::new();
    while let Some(at_pos) = rest.rfind('@') {
        let attr_raw = rest[at_pos + 1..].trim();
        ann_ids.push(alloc_annotation(arena, attr_raw, start_line));
        rest = rest[..at_pos].trim();
    }
    ann_ids.reverse();

    let (fname, params_str) = match rest.split_once('(') {
        Some((n, p)) => (n.trim(), p.trim_end_matches(')').trim()),
        None => (rest.trim(), ""),
    };
    let mut param_ids = Vec::new();
    if !params_str.is_empty() {
        for p in params_str.split(',') {
            let p = p.trim();
            if p.is_empty() {
                continue;
            }
            let (pn, pt) = match p.split_once(':') {
                Some((a, b)) => (a.trim(), Some(b.trim())),
                None => (p, None),
            };
            let pns = arena.intern_str(pn);
            let tr = pt.map(|t| alloc_type_ref(arena, t, start_line));
            param_ids.push(arena.alloc(
                span(start_line),
                NodePayload::ParameterDeclaration {
                    name: pns,
                    modifiers: SyntaxModifiers::NONE,
                    passing_mode: ParameterPassingMode::Value,
                    type_ref: tr,
                    default_value: None,
                    pattern: None,
                    annotations: NodeRange::EMPTY,
                },
            ));
        }
    }

    let mut stmts = Vec::new();
    while i < lines.len() {
        let l0 = i as u32;
        let t = lines[i].trim();
        i += 1;
        if t == "end" {
            break;
        }
        if let Some(crest) = t.strip_prefix("call ") {
            stmts.push(alloc_call(arena, crest.trim(), l0));
        }
    }

    let body_range = arena.push_children(&stmts);
    let inner_block = arena.alloc(
        TextSpan {
            start_byte: 0,
            end_byte: 0,
            start_line,
            start_col: 0,
            end_line: (i.saturating_sub(1)) as u32,
            end_col: 0,
        },
        NodePayload::BlockStatement {
            statements: body_range,
            has_comment: false,
        },
    );
    let body = if has_loop {
        let lp = arena.alloc(
            span(start_line),
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Loop,
                is_async: false,
                condition: None,
                body: Some(inner_block),
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children: NodeRange::EMPTY,
            },
        );
        let r = arena.push_children(&[lp]);
        arena.alloc(
            span(start_line),
            NodePayload::BlockStatement {
                statements: r,
                has_comment: false,
            },
        )
    } else {
        inner_block
    };

    let name_s = arena.intern_str(fname);
    let anns = arena.push_children(&ann_ids);
    let prms = arena.push_children(&param_ids);
    let fn_id = arena.alloc(
        TextSpan {
            start_byte: 0,
            end_byte: 0,
            start_line,
            start_col: 0,
            end_line: (i.saturating_sub(1)) as u32,
            end_col: 0,
        },
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Method,
            name: name_s,
            receiver_type: SourceSlice::EMPTY,
            modifiers: mods,
            annotations: anns,
            parameters: prms,
            return_type: None,
            body: Some(body),
        },
    );
    (fn_id, i)
}

fn alloc_annotation(arena: &mut UastArena, raw: &str, line: u32) -> NodeId {
    let (name, arg_opt) = match raw.split_once('(') {
        Some((n, a)) => (n.trim(), Some(a.trim_end_matches(')').trim())),
        None => (raw.trim(), None),
    };
    let args = if let Some(arg) = arg_opt
        && !arg.is_empty()
    {
        let vs = arena.intern_str(arg);
        let lit = arena.alloc(
            span(line),
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: vs,
            },
        );
        let a = arena.alloc(
            span(line),
            NodePayload::Argument {
                name: SourceSlice::EMPTY,
                expression: Some(lit),
            },
        );
        arena.push_children(&[a])
    } else {
        NodeRange::EMPTY
    };
    let ns = arena.intern_str(name);
    arena.alloc(
        span(line),
        NodePayload::Annotation {
            name: ns,
            arguments: args,
        },
    )
}

fn alloc_type_ref(arena: &mut UastArena, raw: &str, line: u32) -> NodeId {
    if let Some((head, rest)) = raw.split_once('<')
        && let Some(inner) = rest.strip_suffix('>')
    {
        let child = alloc_type_ref(arena, inner.trim(), line);
        let r = arena.push_children(&[child]);
        let hs = arena.intern_str(head.trim());
        return arena.alloc(
            span(line),
            NodePayload::TypeReference {
                kind: TypeRefKind::Generic,
                name: hs,
                type_args: r,
            },
        );
    }
    let ns = arena.intern_str(raw.trim());
    arena.alloc(
        span(line),
        NodePayload::TypeReference {
            kind: TypeRefKind::Named,
            name: ns,
            type_args: NodeRange::EMPTY,
        },
    )
}

fn alloc_call(arena: &mut UastArena, raw: &str, line: u32) -> NodeId {
    let (callee_str, args_str) = match raw.split_once('(') {
        Some((c, a)) => (c.trim(), a.trim_end_matches(')').trim()),
        None => (raw.trim(), ""),
    };
    let (recv, meth) = match callee_str.rsplit_once('.') {
        Some((r, m)) => (arena.intern_str(r.trim()), arena.intern_str(m.trim())),
        None => (SourceSlice::EMPTY, arena.intern_str(callee_str)),
    };
    let mut arg_ids = Vec::new();
    if !args_str.is_empty() {
        for raw_a in args_str.split(',') {
            let a = raw_a.trim();
            if a.is_empty() {
                continue;
            }
            let expr = if (a.starts_with('"') && a.ends_with('"'))
                || (a.starts_with('\'') && a.ends_with('\''))
            {
                let vs = arena.intern_str(a);
                arena.alloc(
                    span(line),
                    NodePayload::LiteralExpression {
                        kind: LiteralSyntaxKind::String,
                        value: vs,
                    },
                )
            } else {
                let is = arena.intern_str(a);
                arena.alloc(
                    span(line),
                    NodePayload::IdentifierExpression {
                        name: is,
                        role: ce_uast::IdentifierRole::Symbol,
                    },
                )
            };
            arg_ids.push(arena.alloc(
                span(line),
                NodePayload::Argument {
                    name: SourceSlice::EMPTY,
                    expression: Some(expr),
                },
            ));
        }
    }
    let arg_range = arena.push_children(&arg_ids);
    arena.alloc(
        span(line),
        NodePayload::CallExpression {
            kind: CallSyntaxKind::Method,
            semantics: CallValueSemantics::None,
            callee: None,
            receiver: recv,
            method: meth,
            arguments: arg_range,
        },
    )
}

struct DemoJsonParser;

impl FileParser for DemoJsonParser {
    fn id(&self) -> ParserId {
        DEMO_JSON_ID
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["json"]
    }

    fn extraction_policy(
        &self,
        ctx: &ce_parser_sdk::ExtractionContext<'_>,
    ) -> ce_parser_sdk::ExtractionPolicy {
        let low = ctx.file_name.to_ascii_lowercase();
        if !ctx.is_test()
            && (ctx.is_project_config
                || low.starts_with("appsettings")
                || low.starts_with("config")
                || low == "settings.json")
        {
            ce_parser_sdk::ExtractionPolicy::CONFIG_KV_ONLY
        } else {
            ce_parser_sdk::ExtractionPolicy::NONE
        }
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let mut arena = UastArena::with_capacity(16);
        let mut kids = Vec::new();
        if let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(ctx.source) {
            for (k, v) in map {
                kids.push(lower_json_kv(&mut arena, &k, &v));
            }
        }
        let r = arena.push_children(&kids);
        let root = arena.alloc(span(0), NodePayload::Document { children: r });
        Ok((arena, root))
    }
}

fn lower_json_kv(arena: &mut UastArena, key: &str, val: &serde_json::Value) -> NodeId {
    let ks = arena.intern_str(key);
    let v_node = match val {
        serde_json::Value::Object(m) => {
            let mut inner = Vec::new();
            for (ik, iv) in m {
                inner.push(lower_json_kv(arena, ik, iv));
            }
            let r = arena.push_children(&inner);
            arena.alloc(
                span(0),
                NodePayload::CollectionExpression {
                    kind: CollectionSyntaxKind::Object,
                    elements: r,
                },
            )
        }
        serde_json::Value::String(s) => {
            let vs = arena.intern_str(&format!("\"{s}\""));
            arena.alloc(
                span(0),
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::String,
                    value: vs,
                },
            )
        }
        other => {
            let vs = arena.intern_str(&other.to_string());
            arena.alloc(
                span(0),
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::String,
                    value: vs,
                },
            )
        }
    };
    arena.alloc(
        span(0),
        NodePayload::KeyValueExpression {
            key: ks,
            value: Some(v_node),
        },
    )
}

/// Manifest DSL for `*.dproj`, `*.wproj`, and `packages.dprops`:
/// - `name <Name>`
/// - `test`
/// - `dep <Pkg>[=<Version>]`
/// - `ref <RelativePath>`
/// - `prop <Key>=<Value>`
struct DemoProjectParser {
    id: ParserId,
    eco: &'static str,
    patterns: &'static [&'static str],
    preferred: &'static [ParserId],
    is_props: bool,
}

impl ProjectParser for DemoProjectParser {
    fn id(&self) -> ParserId {
        self.id
    }

    fn ecosystem(&self) -> &'static str {
        self.eco
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        self.patterns
    }

    fn is_aggregator_manifest(&self, _file_name: &str) -> bool {
        self.is_props
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        self.preferred
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let mut arena = UastArena::with_capacity(16);
        let mut name = ctx.file_stem().to_owned();
        let mut is_test = false;
        let mut deps = Vec::new();
        let mut refs = Vec::new();
        let mut props = Vec::new();

        for (idx, line) in ctx.source.lines().enumerate() {
            let l0 = idx as u32;
            let t = line.trim();
            if let Some(n) = t.strip_prefix("name ") {
                name = n.trim().to_owned();
            } else if t == "test" {
                is_test = true;
            } else if let Some(d) = t.strip_prefix("dep ") {
                let (dn, dv) = match d.split_once('=') {
                    Some((a, b)) => (a.trim(), Some(b.trim())),
                    None => (d.trim(), None),
                };
                let dns = arena.intern_str(dn);
                let dvs = dv.map(|v| arena.intern_str(v)).unwrap_or(SourceSlice::EMPTY);
                deps.push(arena.alloc(
                    span(l0),
                    NodePayload::PackageDependency {
                        name: dns,
                        version: dvs,
                        scope: DependencyScope::Runtime,
                        is_workspace_inherited: dv.is_none(),
                    },
                ));
            } else if let Some(r) = t.strip_prefix("ref ") {
                let rs = arena.intern_str(r.trim());
                refs.push(arena.alloc(
                    span(l0),
                    NodePayload::ProjectReference {
                        target_path: rs,
                        alias: SourceSlice::EMPTY,
                        kind: ProjectRefKind::ProjectRef,
                    },
                ));
            } else if let Some(p) = t.strip_prefix("prop ")
                && let Some((k, v)) = p.split_once('=')
            {
                let ks = arena.intern_str(k.trim());
                let vs = arena.intern_str(v.trim());
                props.push(arena.alloc(span(l0), NodePayload::BuildProperty { key: ks, value: vs }));
            }
        }

        let eco_s = arena.intern_str(self.eco);
        let dep_r = arena.push_children(&deps);
        let ref_r = arena.push_children(&refs);
        let prop_r = arena.push_children(&props);
        let decl = if self.is_props {
            arena.alloc(
                span(0),
                NodePayload::PropertySheetDeclaration {
                    ecosystem: eco_s,
                    kind: PropertySheetKind::PackageVersions,
                    extends: SourceSlice::EMPTY,
                    dependencies: dep_r,
                    properties: prop_r,
                },
            )
        } else {
            let name_s = arena.intern_str(&name);
            arena.alloc(
                span(0),
                NodePayload::ProjectDeclaration {
                    name: name_s,
                    package_name: name_s,
                    ecosystem: eco_s,
                    project_type: eco_s,
                    role_hint: if is_test {
                        ProjectRoleHint::TestSuite
                    } else {
                        ProjectRoleHint::Service
                    },
                    is_test,
                    dependencies: dep_r,
                    project_refs: ref_r,
                    properties: prop_r,
                    entries: NodeRange::EMPTY,
                },
            )
        };
        let doc_r = arena.push_children(&[decl]);
        let root = arena.alloc(span(0), NodePayload::Document { children: doc_r });
        Ok((arena, root))
    }
}

pub struct DemoPlatform;

impl PlatformPlugin for DemoPlatform {
    fn name(&self) -> &'static str {
        "demo"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_shared_file_parser(DemoJsonParser);
        registry.register_file_parser(DemoCodeParser {
            id: DEMO_CODE_ID,
            ext: &["dcs"],
            family: 4,
        });
        registry.register_file_parser(DemoCodeParser {
            id: DEMO_WEB_ID,
            ext: &["dts"],
            family: 1,
        });
        registry.register_project_parser(DemoProjectParser {
            id: DEMO_PROJ_ID,
            eco: "dotnet",
            patterns: &["*.dproj"],
            preferred: &[DEMO_CODE_ID, DEMO_JSON_ID],
            is_props: false,
        });
        registry.register_project_parser(DemoProjectParser {
            id: DEMO_PROPS_ID,
            eco: "dotnet",
            patterns: &["packages.dprops"],
            preferred: &[],
            is_props: true,
        });
        registry.register_project_parser(DemoProjectParser {
            id: DEMO_WEB_PROJ_ID,
            eco: "js",
            patterns: &["*.wproj"],
            preferred: &[DEMO_WEB_ID, DEMO_JSON_ID],
            is_props: false,
        });
    }
}

struct DemoCodeSemantics {
    rules: ExtensionRuleSet,
}

impl LanguageSemantics for DemoCodeSemantics {
    fn parser_id(&self) -> ParserId {
        DEMO_CODE_ID
    }

    fn extension_rules(&self) -> Option<&ExtensionRuleSet> {
        Some(&self.rules)
    }
}

pub fn build_registries() -> (ParserRegistry, SemanticsRegistry) {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&DemoPlatform);

    let mut semantics = SemanticsRegistry::new();
    semantics.register(DemoCodeSemantics {
        rules: ExtensionRuleSet {
            call_rules: vec![CallSemanticRule {
                required_packages: &["acme.messaging"],
                receiver_hints: &["bus"],
                method: "EmitEvent",
                action: CallSemanticAction::PublishTopic {
                    broker: None,
                    channel_arg: 0,
                },
            }, CallSemanticRule {
                required_packages: &[],
                receiver_hints: &["app"],
                method: "MapGet",
                action: CallSemanticAction::ExposeEndpoint {
                    verb: EndpointVerb::Get,
                    protocol: EndpointProtocol::Rest,
                    route_arg: 0,
                    framework: "minimal",
                },
            }],
            decorator_endpoints: vec![ce_indexing::DecoratorEndpointRule {
                annotation: "HttpGet",
                verb: EndpointVerb::Get,
                protocol: EndpointProtocol::Rest,
                framework: "demo-http",
            }],
        },
    });
    (parsers, semantics)
}

/// Dumps sorted canonical `(id, kind, name, path, file_path, properties_json)` and
/// `(from_id, kind, to_id, properties_json)` from SQLite via `ce_storage::GraphStore`.
pub fn dump_canonical_graph(db: &Path) -> (Vec<Vec<serde_json::Value>>, Vec<Vec<serde_json::Value>>) {
    let store = GraphStore::open_read_only(db).expect("open graph.db");
    let empty = BTreeMap::new();
    let nodes = store
        .execute_sql(
            "SELECT id, kind, name, path, file_path, json(properties) \
             FROM nodes ORDER BY id ASC",
            &empty,
        )
        .expect("query nodes")
        .rows;
    let edges = store
        .execute_sql(
            "SELECT nf.id, e.kind, nt.id, CASE WHEN e.properties IS NULL THEN NULL ELSE json(e.properties) END \
             FROM edges e \
             JOIN nodes nf ON nf.nid = e.from_id \
             JOIN nodes nt ON nt.nid = e.to_id \
             ORDER BY nf.id ASC, e.kind ASC, nt.id ASC",
            &empty,
        )
        .expect("query edges")
        .rows;
    (nodes, edges)
}

pub fn seed_sample_workspace(ws: &TempWorkspace) {
    // Central package version sheet at workspace root
    ws.write(
        "packages.dprops",
        "dep Newtonsoft.Json=13.0.3\nprop TargetFramework=net9.0\n",
    );

    // Core library project
    ws.write("Core/Core.dproj", "name Core\ndep Newtonsoft.Json\n");
    ws.write(
        "Core/Order.dcs",
        "ns Demo.Core\n\
         type Order\n\
           member Email: string\n\
           member Total: decimal\n\
         end\n\
         type OrderService\n\
           fn async SaveOrder(order: Order) @Transactional\n\
             call redisCache.SetStringAsync(\"order:1\")\n\
             call db.Query(\"SELECT * FROM billing.Orders\")\n\
           end\n\
         end\n",
    );

    // API service project depending on Core, WITH nested ClientApp JS project inside it!
    ws.write(
        "Api/Api.dproj",
        "name Api\nref ../Core/Core.dproj\ndep Newtonsoft.Json\n",
    );
    ws.write(
        "Api/appsettings.json",
        "{\"ConnectionStrings\": {\"OrdersDb\": \"postgres://localhost/orders\"}}",
    );
    ws.write(
        "Api/OrdersController.dcs",
        "ns Demo.Api\n\
         const ORDERS_URL = \"/v1/orders/42\"\n\
         type OrdersController @Route(\"/orders\") @Authorize\n\
           fn async GetOrder(svc: OrderService) @HttpGet(\"/{id}\") loop\n\
             call svc.SaveOrder(item)\n\
             call bus.EmitEvent(\"orders.fetched\")\n\
           end\n\
         end\n\
         type CreateOrderHandler : IRequestHandler<CreateOrderCommand>\n\
           fn Handle()\n\
             call app.setGlobalPrefix(\"/v1\")\n\
           end\n\
         end\n",
    );
    ws.write(
        "Api/SyncJob.dcs",
        "ns Demo.Api\n\
         type SyncWorker\n\
           fn RunSync() @Scheduled\n\
             call http.GetAsync(\"/v1/orders/42\")\n\
           end\n\
         end\n",
    );

    // Nested frontend project inside `Api/ClientApp/` (Api does NOT know about it!)
    ws.write("Api/ClientApp/ClientApp.wproj", "name ClientApp\n");
    ws.write(
        "Api/ClientApp/App.dts",
        "type AppComponent\n\
           fn SaveOrder()\n\
             call http.GetAsync(\"/v1/orders/99\")\n\
           end\n\
         end\n",
    );
}

fn span(line_0: u32) -> TextSpan {
    TextSpan {
        start_byte: 0,
        end_byte: 0,
        start_line: line_0,
        start_col: 0,
        end_line: line_0,
        end_col: 0,
    }
}
