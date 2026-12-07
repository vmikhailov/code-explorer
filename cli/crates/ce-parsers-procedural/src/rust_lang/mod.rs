//! Tree-sitter Rust language parser (`.rs`) and Rust library semantic extensions.
//!
//! Extracts:
//! - `File` (with `is_test`), `Type` (`mod`, `struct`, `enum`, `trait`, `type_alias`),
//!   `Member` (struct fields), `Function` (free functions, trait methods, impl methods with
//!   `HasMethod`), `EntryPoint` (`main`, Clap CLI `#[derive(Parser)]`, `tokio::spawn`).
//! - `Scope` (`branch`/`if_expression`, `match`/`match_expression`, `loop`/`for`/`while`/`loop`),
//!   `Parameter`, `CallLiteral`, and `is_test` (`#[test]`, `#[cfg(test)]`, `tests/`).
//! - Framework & ORM constructs: Axum chained `.route()`/`.nest()`, Actix-web attributes &
//!   fluent `web::get().to(...)`, Rocket attributes, Warp/Poem/Salvo/Dropshot routes,
//!   Tonic gRPC (`#[tonic::async_trait]`, `*Client::connect`), async-graphql/Juniper,
//!   Diesel `table!` & `#[diesel(table_name = ...)]`, SeaORM `#[sea_orm(table_name = "...")]`.
//! - Collects `imports` and `CallSite` events during the single Tree-sitter walk and dispatches
//!   to [`libraries::rust_extension_registry()`] and [`libraries::apply_rust_special_semantics()`].

pub mod libraries;

use std::sync::LazyLock;

use ce_parsers_shared::{
    CallArg, CallSite, DecoratorSite, ExtractedEdge, ExtractedNode, FileSemantics, LanguageParser,
    NodeKind, ParseContext, ParseResult, ParsedFile, RelationshipKind, SemanticContext,
    UnresolvedRef, child_by_field_text, emit_call_literal_node, emit_uast_scopes,
    extract_file_node, first_child_of_kind_id, ids, is_generic_test_dir, line_range, node_text,
    node_text_trimmed, normalize_http_route, parse_tree, start_position_1based, walk_preorder,
};
use ce_uast::UastArena;
use rustc_hash::{FxHashMap, FxHashSet};
#[cfg(test)]
use serde_json::json;
use tree_sitter::{Language, Node};

static RUST_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_rust::LANGUAGE.into());

const MAX_CALL_SITE_ARGS: usize = 6;

/// Tree-sitter parser for Rust (`.rs`) source files.
#[derive(Debug, Default, Clone, Copy)]
pub struct RustParser;

impl RustParser {
    #[inline]
    pub const fn new() -> Self {
        Self
    }
}

impl LanguageParser for RustParser {
    #[inline]
    fn name(&self) -> &'static str {
        "rust"
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["rs"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        if is_generic_test_dir(rel_path) {
            return true;
        }
        let fname = rel_path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(rel_path)
            .to_ascii_lowercase();
        fname.ends_with("_test.rs") || fname.ends_with("_tests.rs") || fname == "tests.rs"
    }

    fn parse_to_uast(
        &self,
        ctx: &ParseContext<'_>,
    ) -> Option<(ce_uast::UastArena, ce_uast::NodeId)> {
        let tree = parse_tree(&RUST_LANGUAGE, ctx.source, self.name()).ok()?;
        let mut arena = ce_uast::UastArena::with_capacity(256);
        let root = uast::convert_rust_file_to_uast(&mut arena, tree.root_node(), ctx.source);
        Some((arena, root))
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::RUST_SEMANTIC_PROFILE
    }

    fn runtime_family(&self) -> u8 {
        6
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let tree = parse_tree(&RUST_LANGUAGE, ctx.source, self.name())?;
        let file_is_test = ctx.is_test_project || self.is_test_file(ctx.file_path);
        let project_key = ctx.project_name.or(ctx.project_id).unwrap_or("default");

        let mut pf =
            ParsedFile::new(ctx.file_path, self.name()).with_semantic_profile(self.semantic_profile());
        let file_id = ctx.file_id();
        pf.add_node(extract_file_node(ctx, self.name()).with_prop("is_test", file_is_test));

        let root = tree.root_node();
        let mut imports: Vec<String> = Vec::new();
        let mut semantics = FileSemantics::default();

        {
            let mut state = RustWalkState {
                ctx,
                pf: &mut pf,
                file_id: &file_id,
                project_key,
                local_types: FxHashMap::default(),
                emitted_ids: FxHashSet::default(),
                seen_imports: FxHashSet::default(),
                seen_scope_ids: FxHashSet::default(),
                imports: &mut imports,
                semantics: &mut semantics,
                uast_arena: UastArena::with_capacity(64),
            };

            // Pre-scan structs/enums/traits so `impl` blocks can attach edges directly
            state.collect_local_types(root, None);
            state.visit_children(root, &file_id, None, None, None, file_is_test, "");
        }

        let sem_ctx = SemanticContext {
            file_path: ctx.file_path,
            project_name: project_key,
            imports: &imports,
            is_test: file_is_test,
        };
        libraries::rust_extension_registry().apply(&semantics, &sem_ctx, &mut pf);
        libraries::apply_rust_special_semantics(&semantics.calls, &sem_ctx, &mut pf);

        Ok(pf)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ImplSpecialKind {
    None,
    TonicGrpc,
    GraphQlQuery,
    GraphQlSubscription,
}

struct RustWalkState<'a, 'pf> {
    ctx: &'a ParseContext<'a>,
    pf: &'pf mut ParsedFile,
    file_id: &'a str,
    project_key: &'a str,
    local_types: FxHashMap<&'a str, String>,
    emitted_ids: FxHashSet<String>,
    seen_imports: FxHashSet<String>,
    seen_scope_ids: FxHashSet<String>,
    imports: &'pf mut Vec<String>,
    semantics: &'pf mut FileSemantics<'a>,
    uast_arena: UastArena,
}

impl<'a, 'pf> RustWalkState<'a, 'pf> {
    fn unique_id(&mut self, base: String, line: u32) -> String {
        if self.emitted_ids.insert(base.clone()) {
            base
        } else {
            let mut candidate = String::with_capacity(base.len() + 12);
            candidate.push_str(&base);
            candidate.push(':');
            push_u32(&mut candidate, line);
            self.emitted_ids.insert(candidate.clone());
            candidate
        }
    }

    fn record_import(&mut self, path: &str) {
        if path.is_empty() {
            return;
        }
        if self.seen_imports.insert(path.to_owned()) {
            self.imports.push(path.to_owned());
        }
        if let Some(root_crate) = path.split("::").next()
            && !root_crate.is_empty()
                && root_crate != "crate"
                && root_crate != "self"
                && root_crate != "super"
                && self.seen_imports.insert(root_crate.to_owned())
            {
                self.imports.push(root_crate.to_owned());
            }
    }

    fn collect_local_types(&mut self, node: Node<'_>, mod_prefix: Option<&str>) {
        let src = self.ctx.source;
        let mut cursor = node.walk();
        if !cursor.goto_first_child() {
            return;
        }
        let k = kinds();
        loop {
            let child = cursor.node();
            let cid = child.kind_id();
            if cid == k.struct_item
                || cid == k.enum_item
                || cid == k.trait_item
                || cid == k.type_item
            {
                if let Some(name) = child_by_field_text(child, "name", src) {
                    let (start_line, _) = line_range(child);
                    let qual = join_rust_path(mod_prefix, name);
                    let id =
                        self.unique_id(ids::type_id(self.ctx.file_path, &qual), start_line);
                    self.local_types.insert(name, id);
                }
            } else if cid == k.mod_item
                && let (Some(name), Some(body)) = (
                    child_by_field_text(child, "name", src),
                    child.child_by_field_name("body"),
                )
            {
                let qual = join_rust_path(mod_prefix, name);
                self.collect_local_types(body, Some(&qual));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn visit_children(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        enclosing_mod: Option<&str>,
        enclosing_type: Option<&str>,
        enclosing_fn: Option<&str>,
        in_test: bool,
        route_prefix: &str,
    ) {
        let k = kinds();
        let mut cursor = node.walk();
        if !cursor.goto_first_child() {
            return;
        }
        let mut pending_attrs: Vec<Node<'_>> = Vec::new();
        loop {
            let child = cursor.node();
            if child.kind_id() == k.attribute_item {
                pending_attrs.push(child);
            } else {
                let attrs = std::mem::take(&mut pending_attrs);
                self.visit_node(
                    child,
                    parent_id,
                    enclosing_mod,
                    enclosing_type,
                    enclosing_fn,
                    &attrs,
                    in_test,
                    route_prefix,
                );
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn visit_node(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        enclosing_mod: Option<&str>,
        enclosing_type: Option<&str>,
        enclosing_fn: Option<&str>,
        attrs: &[Node<'_>],
        in_test: bool,
        route_prefix: &str,
    ) {
        let k = kinds();
        let nid = node.kind_id();
        if nid == k.mod_item {
            self.visit_mod(node, parent_id, enclosing_mod, attrs, in_test);
        } else if nid == k.struct_item {
            self.visit_type_item(node, parent_id, enclosing_mod, "struct", attrs, in_test);
        } else if nid == k.enum_item {
            self.visit_type_item(node, parent_id, enclosing_mod, "enum", attrs, in_test);
        } else if nid == k.trait_item {
            self.visit_trait(node, parent_id, enclosing_mod, in_test);
        } else if nid == k.type_item {
            self.visit_type_item(node, parent_id, enclosing_mod, "type_alias", attrs, in_test);
        } else if nid == k.impl_item {
            self.visit_impl(node, parent_id, enclosing_mod, attrs, in_test);
        } else if nid == k.function_item {
            self.visit_function(
                node,
                parent_id,
                enclosing_mod,
                enclosing_type,
                attrs,
                None,
                ImplSpecialKind::None,
                in_test,
            );
        } else if nid == k.function_signature_item {
            self.visit_function_signature(node, parent_id, enclosing_type, in_test);
        } else if (nid == k.const_item || nid == k.static_item) && enclosing_fn.is_none() {
            self.visit_const_or_static(node, parent_id, enclosing_mod, enclosing_type, in_test);
            self.visit_children(
                node,
                parent_id,
                enclosing_mod,
                enclosing_type,
                enclosing_fn,
                in_test,
                route_prefix,
            );
        } else if nid == k.use_declaration {
            self.visit_use_declaration(node);
        } else if nid == k.call_expression {
            let caller = enclosing_fn.unwrap_or(parent_id);
            let next_prefix =
                self.visit_call(node, caller, in_test, route_prefix);
            if let Some(ref child_prefix) = next_prefix {
                // Only arguments of `.nest("/api", inner)` / `.scope("/api", ...)` inherit the prefix;
                // the receiver (`function`) stays at the outer `route_prefix`.
                if let Some(func_node) = node.child_by_field_name("function") {
                    self.visit_node(
                        func_node,
                        parent_id,
                        enclosing_mod,
                        enclosing_type,
                        enclosing_fn,
                        &[],
                        in_test,
                        route_prefix,
                    );
                }
                if let Some(args_node) = node.child_by_field_name("arguments") {
                    self.visit_node(
                        args_node,
                        parent_id,
                        enclosing_mod,
                        enclosing_type,
                        enclosing_fn,
                        &[],
                        in_test,
                        child_prefix,
                    );
                }
            } else {
                self.visit_children(
                    node,
                    parent_id,
                    enclosing_mod,
                    enclosing_type,
                    enclosing_fn,
                    in_test,
                    route_prefix,
                );
            }
        } else if nid == k.macro_invocation {
            let caller = enclosing_fn.unwrap_or(parent_id);
            self.visit_macro_invocation(node, caller, in_test);
            self.visit_children(
                node,
                parent_id,
                enclosing_mod,
                enclosing_type,
                enclosing_fn,
                in_test,
                route_prefix,
            );
        } else {
            self.visit_children(
                node,
                parent_id,
                enclosing_mod,
                enclosing_type,
                enclosing_fn,
                in_test,
                route_prefix,
            );
        }
    }

    fn visit_const_or_static(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        enclosing_mod: Option<&str>,
        enclosing_type: Option<&str>,
        in_test: bool,
    ) {
        let src = self.ctx.source;
        let Some(name) = child_by_field_text(node, "name", src) else {
            return;
        };
        let (start_line, end_line) = line_range(node);
        let k = kinds();
        let member_kind = if node.kind_id() == k.static_item {
            "static"
        } else {
            "const"
        };
        let qualified = match enclosing_type {
            Some(t) => join_rust_path(Some(t), name),
            None => join_rust_path(enclosing_mod, name),
        };
        let id = self.unique_id(ids::member_id(self.ctx.file_path, &qualified), start_line);

        let mut string_literal_count = 0u32;
        if let Some(val) = node.child_by_field_name("value") {
            walk_preorder(val, |n| {
                let nid = n.kind_id();
                if nid == k.string_literal || nid == k.raw_string_literal {
                    string_literal_count = string_literal_count.saturating_add(1);
                }
            });
        }

        let mut extracted = ExtractedNode::new(&id, NodeKind::Member, name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language("rust")
            .with_symbol(&qualified)
            .with_visibility(rust_visibility(node, src))
            .with_line_range(start_line, end_line)
            .with_prop("member_kind", member_kind)
            .with_prop("is_test", in_test);
        if string_literal_count > 0 {
            extracted.set_prop("string_literal_count", string_literal_count);
        }

        self.pf.add_node(extracted);
        let rel = if enclosing_type.is_some() && parent_id != self.file_id {
            RelationshipKind::HasMember
        } else {
            RelationshipKind::Contains
        };
        self.pf.add_edge(ExtractedEdge::new(parent_id, &id, rel));
    }

    fn visit_mod(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        enclosing_mod: Option<&str>,
        attrs: &[Node<'_>],
        in_test: bool,
    ) {
        let src = self.ctx.source;
        let Some(name) = child_by_field_text(node, "name", src) else {
            return;
        };
        let (start_line, end_line) = line_range(node);
        let mod_is_test = in_test || has_cfg_test_attr(attrs, src) || name == "tests";

        if let Some(body) = node.child_by_field_name("body") {
            let qual = join_rust_path(enclosing_mod, name);
            let id = self.unique_id(ids::type_id(self.ctx.file_path, &qual), start_line);
            self.pf.add_node(
                ExtractedNode::new(&id, NodeKind::Type, name)
                    .with_path(self.ctx.file_path)
                    .with_file_path(self.ctx.file_path)
                    .with_language("rust")
                    .with_symbol(&qual)
                    .with_visibility(rust_visibility(node, src))
                    .with_line_range(start_line, end_line)
                    .with_prop("type_kind", "mod")
                    .with_prop("is_test", mod_is_test),
            );
            self.pf
                .add_edge(ExtractedEdge::new(parent_id, &id, RelationshipKind::Contains));
            self.visit_children(body, &id, Some(&qual), None, None, mod_is_test, "");
        } else {
            // External module declaration: `mod foo;`
            self.pf.add_unresolved(
                UnresolvedRef::new(self.file_id, name, RelationshipKind::DependsOn)
                    .with_line(start_line)
                    .with_prop("import_kind", "mod"),
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn visit_type_item(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        enclosing_mod: Option<&str>,
        type_kind: &'static str,
        attrs: &[Node<'_>],
        in_test: bool,
    ) {
        let src = self.ctx.source;
        let Some(name) = child_by_field_text(node, "name", src) else {
            return;
        };
        let (start_line, end_line) = line_range(node);
        let qual = join_rust_path(enclosing_mod, name);
        let id = self
            .local_types
            .get(name)
            .cloned()
            .unwrap_or_else(|| self.unique_id(ids::type_id(self.ctx.file_path, &qual), start_line));

        self.pf.add_node(
            ExtractedNode::new(&id, NodeKind::Type, name)
                .with_path(self.ctx.file_path)
                .with_file_path(self.ctx.file_path)
                .with_language("rust")
                .with_symbol(&qual)
                .with_visibility(rust_visibility(node, src))
                .with_line_range(start_line, end_line)
                .with_prop("type_kind", type_kind)
                .with_prop("is_test", in_test),
        );
        self.pf
            .add_edge(ExtractedEdge::new(parent_id, &id, RelationshipKind::Contains));

        // Collect struct/enum attributes as DecoratorSites for declarative framework extensions
        // (SeaORM, Diesel, Clap CLI, etc.).
        if !in_test {
            self.push_rust_decorator_sites(attrs, parent_id, &id, name, true);
        }

        // Extract struct fields as Member nodes
        let k = kinds();
        if type_kind == "struct"
            && let Some(body) = node.child_by_field_name("body")
                && body.kind_id() == k.field_declaration_list {
                    let mut cursor = body.walk();
                    if cursor.goto_first_child() {
                        loop {
                            let child = cursor.node();
                            if child.kind_id() == k.field_declaration
                                && let Some(fname) = child_by_field_text(child, "name", src) {
                                    let (sline, eline) = line_range(child);
                                    let mut fqual =
                                        String::with_capacity(qual.len() + 2 + fname.len());
                                    fqual.push_str(&qual);
                                    fqual.push_str("::");
                                    fqual.push_str(fname);
                                    let mid = self.unique_id(
                                        ids::member_id(self.ctx.file_path, &fqual),
                                        sline,
                                    );
                                    let mut member =
                                        ExtractedNode::new(&mid, NodeKind::Member, fname)
                                            .with_path(self.ctx.file_path)
                                            .with_file_path(self.ctx.file_path)
                                            .with_language("rust")
                                            .with_symbol(&fqual)
                                            .with_visibility(rust_visibility(child, src))
                                            .with_line_range(sline, eline)
                                            .with_prop("is_test", in_test);
                                    if let Some(ft) = child_by_field_text(child, "type", src) {
                                        member.set_prop("field_type", ft);
                                    }
                                    self.pf.add_node(member);
                                    self.pf.add_edge(ExtractedEdge::new(
                                        &id,
                                        &mid,
                                        RelationshipKind::HasMember,
                                    ));
                                }
                            if !cursor.goto_next_sibling() {
                                break;
                            }
                        }
                    }
                }
    }

    fn push_rust_decorator_sites(
        &mut self,
        attrs: &[Node<'_>],
        owner_id: &str,
        target_id: &str,
        target_name: &str,
        is_type_level: bool,
    ) {
        let src = self.ctx.source;
        for attr in attrs {
            let raw_full = node_text_trimmed(*attr, src);
            let inner = raw_full
                .trim_start_matches("#!")
                .trim_start_matches('#')
                .trim()
                .trim_start_matches('[')
                .trim_end_matches(']')
                .trim();
            if inner.is_empty() {
                continue;
            }
            let (line, _) = line_range(*attr);
            let (attr_name, rest_opt) = match inner.find(['(', '{']) {
                Some(idx) => {
                    let close = inner.rfind([')', '}']).unwrap_or(inner.len());
                    let body = if close > idx {
                        &inner[idx + 1..close]
                    } else {
                        ""
                    };
                    (inner[..idx].trim(), Some(body.trim()))
                }
                None => (inner, None),
            };
            let short = attr_name.rsplit("::").next().unwrap_or(attr_name).trim();
            if short == "derive" {
                if let Some(body) = rest_opt {
                    for part in body.split(',') {
                        let trait_raw = part.trim();
                        let trait_short =
                            trait_raw.rsplit("::").next().unwrap_or(trait_raw).trim();
                        if !trait_short.is_empty() {
                            self.semantics.decorators.push(DecoratorSite {
                                name: trait_short,
                                args: Vec::new(),
                                line,
                                owner_id: owner_id.to_owned(),
                                target_id: target_id.to_owned(),
                                target_name: target_name.to_owned(),
                                class_route_prefix: String::new(),
                                is_type_level,
                            });
                        }
                    }
                }
                continue;
            }
            let mut args = Vec::new();
            if let Some(body) = rest_opt {
                for part in body.split(',') {
                    let p = part.trim();
                    if p.is_empty() {
                        continue;
                    }
                    let string_value = if let Some(q) = extract_quoted_str(p) {
                        Some(q.to_owned())
                    } else if let Some(eq) = p.find('=') {
                        let rhs = p[eq + 1..].trim().trim_matches('"');
                        if !rhs.is_empty() {
                            Some(rhs.to_owned())
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    args.push(CallArg {
                        raw: p,
                        string_value,
                        is_numeric: false,
                    });
                }
            }
            self.semantics.decorators.push(DecoratorSite {
                name: short,
                args,
                line,
                owner_id: owner_id.to_owned(),
                target_id: target_id.to_owned(),
                target_name: target_name.to_owned(),
                class_route_prefix: String::new(),
                is_type_level,
            });
        }
    }

    fn emit_orm_table(&mut self, owner_id: &str, table_name: &str, orm: &str, line: u32) {
        if table_name.is_empty() {
            return;
        }
        let tid = ids::table_id(table_name);
        self.pf.add_node(
            ExtractedNode::new(&tid, NodeKind::Table, table_name)
                .with_path(self.ctx.file_path)
                .with_file_path(self.ctx.file_path)
                .with_prop("orm", orm)
                .with_prop("line", line),
        );
        self.pf
            .add_edge(ExtractedEdge::new(owner_id, &tid, RelationshipKind::PersistedIn));
        self.pf
            .add_edge(ExtractedEdge::new(owner_id, &tid, RelationshipKind::UsesDb));
    }

    fn visit_trait(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        enclosing_mod: Option<&str>,
        in_test: bool,
    ) {
        let src = self.ctx.source;
        let Some(name) = child_by_field_text(node, "name", src) else {
            return;
        };
        let (start_line, end_line) = line_range(node);
        let qual = join_rust_path(enclosing_mod, name);
        let id = self
            .local_types
            .get(name)
            .cloned()
            .unwrap_or_else(|| self.unique_id(ids::type_id(self.ctx.file_path, &qual), start_line));

        self.pf.add_node(
            ExtractedNode::new(&id, NodeKind::Type, name)
                .with_path(self.ctx.file_path)
                .with_file_path(self.ctx.file_path)
                .with_language("rust")
                .with_symbol(&qual)
                .with_visibility(rust_visibility(node, src))
                .with_line_range(start_line, end_line)
                .with_prop("type_kind", "trait")
                .with_prop("is_test", in_test),
        );
        self.pf
            .add_edge(ExtractedEdge::new(parent_id, &id, RelationshipKind::Contains));

        // Supertraits (`trait Foo: Bar + Baz`)
        let k = kinds();
        if let Some(bounds) = node.child_by_field_name("bounds") {
            let mut cursor = bounds.walk();
            if cursor.goto_first_child() {
                loop {
                    let child = cursor.node();
                    let cid = child.kind_id();
                    if cid == k.type_identifier
                        || cid == k.scoped_type_identifier
                        || cid == k.generic_type
                    {
                        let raw = strip_rust_generics(node_text_trimmed(child, src));
                        if !raw.is_empty() {
                            let (q, bname) = split_rust_path(raw);
                            let mut uref =
                                UnresolvedRef::new(&id, bname, RelationshipKind::InheritsFrom)
                                    .with_line(start_line);
                            if let Some(q) = q {
                                uref = uref.with_qualifier(q);
                            }
                            self.pf.add_unresolved(uref);
                        }
                    }
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
        }

        if let Some(body) = node.child_by_field_name("body") {
            self.visit_children(body, &id, enclosing_mod, Some(&qual), None, in_test, "");
        }
    }

}

mod helpers;
mod kinds;
pub(crate) mod uast;
mod walker;
#[cfg(test)]
mod tests;

use helpers::*;
use kinds::kinds;
use walker::*;
