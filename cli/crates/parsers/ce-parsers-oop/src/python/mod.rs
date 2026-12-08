//! Tree-sitter Python language parser (`.py`, `.pyi`).
//!
//! Extracts:
//! - `File`, `Type` (`class`), `Function` (functions & methods with cyclomatic complexity,
//!   async flag, visibility, decorators), `Member` (class fields & attributes).
//! - `Scope` (`try`, `except` with `is_empty`/`has_comment`/`exception_type`, `finally`,
//!   `branch`, `loop`, `with`), `Parameter`, and `CallLiteral` nodes.
//! - ORM model classes (SQLAlchemy, Django ORM, SQLModel, Tortoise ORM, Peewee, Beanie/MongoEngine)
//!   mapped to `Table` nodes with `PERSISTED_IN` edges.
//! - Framework endpoints & entrypoints: FastAPI/Flask/Starlette/Litestar/Sanic/Quart/Django-Ninja
//!   routes (with `APIRouter`/`Blueprint` prefix resolution), Django `path`/`re_path`/`url` & DRF
//!   `permission_classes`, Celery/Dramatiq/RQ/Huey/Taskiq/Temporal/FastStream tasks & actors
//!   (`EntryPoint` + `Topic`), Strawberry/Graphene GraphQL, gRPC Servicers, and Typer/Click CLI.
//! - Declarative library semantic extensions via [`libraries::python_extension_registry()`].

pub mod libraries;

use std::sync::LazyLock;

use ce_parsers_shared::{
    BaseTypeSite, CallArg, CallSite, DecoratorSite, ExtractedEdge, ExtractedNode, FileSemantics,
    LanguageParser, MethodSite, NodeKind, ParseContext, ParseResult, ParsedFile, RelationshipKind,
    SemanticContext, UnresolvedRef, child_by_field_text, emit_call_literal_node, emit_uast_scopes,
    extract_file_node, first_child_of_kind_id, ids, is_generic_test_dir, line_range, node_text,
    node_text_trimmed, normalize_http_route, parse_tree, start_position_1based,
};
use ce_uast::UastArena;
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;
use tree_sitter::{Language, Node};

static PYTHON_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_python::LANGUAGE.into());

const MAX_CALL_SITE_ARGS: usize = 6;

/// Tree-sitter parser for Python (`.py`, `.pyi`) source files.
#[derive(Debug, Default, Clone, Copy)]
pub struct PythonParser;

impl PythonParser {
    #[inline]
    pub const fn new() -> Self {
        Self
    }
}

impl LanguageParser for PythonParser {
    #[inline]
    fn name(&self) -> &'static str {
        "python"
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["py", "pyi"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        if is_generic_test_dir(rel_path) {
            return true;
        }
        let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
        if lower.split('/').any(|seg| seg == "test_data" || seg == "testdata") {
            return true;
        }
        let fname = lower.rsplit('/').next().unwrap_or(&lower);
        fname.ends_with("_test.py") || fname.ends_with("test_.py")
    }

    fn parse_to_uast(
        &self,
        ctx: &ParseContext<'_>,
    ) -> Option<(ce_uast::UastArena, ce_uast::NodeId)> {
        let tree = parse_tree(&PYTHON_LANGUAGE, ctx.source, self.name()).ok()?;
        let mut arena = ce_uast::UastArena::with_capacity(256);
        let root = uast::convert_python_file_to_uast(&mut arena, tree.root_node(), ctx.source);
        Some((arena, root))
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::PYTHON_SEMANTIC_PROFILE
    }

    fn runtime_family(&self) -> u8 {
        2
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let tree = parse_tree(&PYTHON_LANGUAGE, ctx.source, self.name())?;
        let is_test = ctx.is_test_project || self.is_test_file(ctx.file_path);
        let project_key = ctx.project_name.or(ctx.project_id).unwrap_or("default");

        let mut pf =
            ParsedFile::new(ctx.file_path, self.name()).with_semantic_profile(self.semantic_profile());
        let file_id = ctx.file_id();
        pf.add_node(extract_file_node(ctx, self.name()).with_prop("is_test", is_test));

        let mut imports: Vec<String> = Vec::new();
        let mut semantics = FileSemantics::default();
        let mut router_prefixes: FxHashMap<String, String> = FxHashMap::default();

        {
            let mut state = PythonWalkState {
                ctx,
                pf: &mut pf,
                file_id: &file_id,
                project_key,
                is_test,
                emitted_counts: FxHashMap::default(),
                seen_members_in_parent: FxHashSet::default(),
                seen_imports: FxHashSet::default(),
                seen_scope_ids: FxHashSet::default(),
                imports: &mut imports,
                semantics: &mut semantics,
                router_prefixes: &mut router_prefixes,
                uast_arena: UastArena::with_capacity(64),
            };
            state.visit_children(tree.root_node(), &file_id, None, None);
        }

        let sem_ctx = SemanticContext {
            file_path: ctx.file_path,
            project_name: project_key,
            imports: &imports,
            project_packages: ctx.project_packages,
            is_test,
        };
        libraries::python_extension_registry().apply(&semantics, &sem_ctx, &mut pf);
        let has_top_level_stmts = has_python_top_level_statements(tree.root_node());
        ce_parsers_shared::promote_file_calls_to_module_init(
            &mut pf,
            ctx.file_path,
            &file_id,
            self.name(),
            is_test,
            has_top_level_stmts,
        );

        Ok(pf)
    }
}

struct PythonWalkState<'a, 'pf> {
    ctx: &'a ParseContext<'a>,
    pf: &'pf mut ParsedFile,
    file_id: &'a str,
    project_key: &'a str,
    is_test: bool,
    emitted_counts: FxHashMap<String, u32>,
    seen_members_in_parent: FxHashSet<(String, String)>,
    seen_imports: FxHashSet<String>,
    seen_scope_ids: FxHashSet<String>,
    imports: &'pf mut Vec<String>,
    semantics: &'pf mut FileSemantics<'a>,
    router_prefixes: &'pf mut FxHashMap<String, String>,
    uast_arena: UastArena,
}

impl<'a, 'pf> PythonWalkState<'a, 'pf> {
    fn unique_id(&mut self, base: String, _line: u32) -> String {
        let count = {
            let entry = self.emitted_counts.entry(base.clone()).or_insert(0);
            *entry += 1;
            *entry
        };
        if count == 1 {
            base
        } else {
            let mut candidate = String::with_capacity(base.len() + 8);
            candidate.push_str(&base);
            candidate.push('#');
            push_u32(&mut candidate, count);
            candidate
        }
    }

    fn unique_member_id(&mut self, base: String, line: u32) -> String {
        let count = {
            let entry = self.emitted_counts.entry(base.clone()).or_insert(0);
            *entry += 1;
            *entry
        };
        if count == 1 {
            base
        } else {
            let mut candidate = String::with_capacity(base.len() + 8);
            candidate.push_str(&base);
            candidate.push(':');
            push_u32(&mut candidate, line);
            candidate
        }
    }

    fn record_import(&mut self, name: &str) {
        let trimmed = name.trim();
        if !trimmed.is_empty() && self.seen_imports.insert(trimmed.to_owned()) {
            self.imports.push(trimmed.to_owned());
        }
    }

    fn has_import_prefix(&self, prefix: &str) -> bool {
        self.imports.iter().any(|imp| {
            imp.eq_ignore_ascii_case(prefix)
                || imp
                    .to_ascii_lowercase()
                    .starts_with(&format!("{}.", prefix.to_ascii_lowercase()))
        })
    }

    fn visit_children(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        enclosing_type: Option<&str>,
        enclosing_fn: Option<&str>,
    ) {
        let mut cursor = node.walk();
        if !cursor.goto_first_child() {
            return;
        }
        loop {
            self.visit_node(
                cursor.node(),
                parent_id,
                enclosing_type,
                enclosing_fn,
                &[],
            );
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    fn visit_node(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        enclosing_type: Option<&str>,
        enclosing_fn: Option<&str>,
        decorators: &[Node<'_>],
    ) {
        let k = kinds();
        let nid = node.kind_id();
        if nid == k.decorated_definition {
            self.visit_decorated(node, parent_id, enclosing_type, enclosing_fn);
        } else if nid == k.class_definition {
            self.visit_class(node, parent_id, enclosing_type, enclosing_fn, decorators);
        } else if nid == k.function_definition {
            self.visit_function(node, parent_id, enclosing_type, enclosing_fn, decorators);
        } else if nid == k.import_statement {
            self.visit_import(node);
        } else if nid == k.import_from_statement {
            self.visit_import_from(node);
        } else if nid == k.assignment {
            self.check_router_prefix_assignment(node);
            self.visit_assignment_member(node, parent_id, enclosing_fn);
            self.visit_children(node, parent_id, enclosing_type, enclosing_fn);
        } else if nid == k.call {
            let caller = enclosing_fn.unwrap_or(parent_id);
            self.visit_call(node, caller);
            self.visit_children(node, parent_id, enclosing_type, enclosing_fn);
        } else if nid == k.if_statement {
            self.check_main_guard(node);
            self.visit_children(node, parent_id, enclosing_type, enclosing_fn);
        } else {
            self.visit_children(node, parent_id, enclosing_type, enclosing_fn);
        }
    }

    fn visit_assignment_member(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        enclosing_fn: Option<&str>,
    ) {
        let src = self.ctx.source;
        let k = kinds();
        let Some(left) = node.child_by_field_name("left") else {
            return;
        };
        if left.kind_id() != k.identifier {
            return;
        }
        let name = node_text_trimmed(left, src);
        if name.is_empty() {
            return;
        }
        let right = node.child_by_field_name("right");
        let init_text = match right {
            Some(r) => ce_parsers_shared::bounded_initializer_text(node_text(r, src), 512),
            None => name.to_owned(),
        };
        let is_constant = name.chars().all(|c| !c.is_lowercase());
        let owner_id = if parent_id.contains(":Type:") {
            parent_id
        } else {
            enclosing_fn.unwrap_or(parent_id)
        };
        let scope = if owner_id.contains(":Function:") {
            "local"
        } else if owner_id.contains(":Type:") {
            "class"
        } else {
            "global"
        };
        let Some(var_type) =
            ce_parsers_shared::classify_raw_variable(name, &init_text, scope, is_constant)
        else {
            return;
        };
        let (start_line, end_line) = line_range(node);
        let start_col = (node.start_position().column as u32).saturating_add(1);
        let end_col = (node.end_position().column as u32).saturating_add(1);
        let mid = self.unique_member_id(ids::member_id(self.ctx.file_path, name), start_line);
        if !self
            .seen_members_in_parent
            .insert((owner_id.to_owned(), name.to_owned()))
        {
            return;
        }
        let mut mem_node = ExtractedNode::new(&mid, NodeKind::Member, name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_line_range(start_line, end_line)
            .with_prop("start_col", start_col)
            .with_prop("end_col", end_col)
            .with_prop("kind", "variable")
            .with_prop("variable_type", var_type)
            .with_prop("initializer_expression", init_text)
            .with_prop("is_constant", is_constant);
        if scope == "global" {
            mem_node.set_prop("is_static", true);
        }
        self.pf.add_node(mem_node);
        let rel = if owner_id.contains(":Type:") {
            RelationshipKind::HasMember
        } else if owner_id.contains(":Function:") {
            RelationshipKind::Declares
        } else {
            RelationshipKind::Contains
        };
        self.pf.add_edge(ExtractedEdge::new(owner_id, &mid, rel));
    }

    fn check_router_prefix_assignment(&mut self, node: Node<'_>) {
        let src = self.ctx.source;
        let k = kinds();
        let Some(left) = node.child_by_field_name("left") else {
            return;
        };
        if left.kind_id() != k.identifier {
            return;
        }
        let var_name = node_text_trimmed(left, src);
        if let Some(t_ann) = node.child_by_field_name("type") {
            let t_txt = node_text_trimmed(t_ann, src);
            if !var_name.is_empty() && !t_txt.is_empty() {
                self.pf.add_var_binding(var_name, t_txt);
            }
        }
        let Some(right) = node.child_by_field_name("right") else {
            return;
        };
        if right.kind_id() != k.call {
            return;
        }
        let Some(func) = right.child_by_field_name("function") else {
            return;
        };
        let func_name = node_text_trimmed(func, src);
        let leaf = func_name.rsplit('.').next().unwrap_or(func_name);
        if matches!(leaf, "APIRouter" | "Blueprint" | "Router") {
            if let Some(args) = right.child_by_field_name("arguments")
                && let Some(prefix) =
                    extract_kwarg_string(args, src, &["prefix", "url_prefix", "path"])
            {
                self.router_prefixes
                    .insert(var_name.to_owned(), prefix.to_owned());
            }
        } else if !var_name.is_empty()
            && leaf.bytes().next().is_some_and(|b| b.is_ascii_uppercase())
        {
            self.pf.add_var_binding(var_name, leaf);
        }
    }

    fn visit_decorated(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        enclosing_type: Option<&str>,
        enclosing_fn: Option<&str>,
    ) {
        let mut decs: Vec<Node<'_>> = Vec::new();
        let mut def_node: Option<Node<'_>> = None;
        let k = kinds();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let child = cursor.node();
                let cid = child.kind_id();
                if cid == k.decorator {
                    decs.push(child);
                } else if cid == k.class_definition || cid == k.function_definition {
                    def_node = Some(child);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        if let Some(def) = def_node {
            self.visit_node(
                def,
                parent_id,
                enclosing_type,
                enclosing_fn,
                &decs,
            );
        }
    }

    fn visit_class(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        enclosing_type: Option<&str>,
        enclosing_fn: Option<&str>,
        decorators: &[Node<'_>],
    ) {
        let src = self.ctx.source;
        let Some(name) = child_by_field_text(node, "name", src) else {
            return;
        };
        let (start_line, end_line) = line_range(node);
        let start_col = (node.start_position().column as u32).saturating_add(1);
        let end_col = (node.end_position().column as u32).saturating_add(1);
        let qualified = join_qualified(enclosing_type, name);
        let id = self.unique_id(ids::type_id(self.ctx.file_path, name), start_line);

        let mut extracted = ExtractedNode::new(&id, NodeKind::Type, name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language("python")
            .with_symbol(&qualified)
            .with_visibility(python_visibility(name))
            .with_line_range(start_line, end_line)
            .with_prop("start_col", start_col)
            .with_prop("end_col", end_col)
            .with_prop("type_kind", "class")
            .with_prop("is_test", self.is_test);

        if !decorators.is_empty() {
            let mut dec_names: Vec<&str> = Vec::with_capacity(decorators.len());
            for d in decorators {
                let norm = normalize_python_decorator_name(node_text_trimmed(*d, src));
                if !norm.is_empty() && !dec_names.contains(&norm) {
                    dec_names.push(norm);
                }
            }
            if !dec_names.is_empty() {
                extracted.set_prop("attributes", dec_names);
            }
        }

        // Collect base classes & keyword arguments in superclass list (e.g. `SQLModel, table=True`)
        let mut base_names: Vec<String> = Vec::new();
        let mut has_table_kwarg_true = false;

        let k = kinds();
        if let Some(superclasses) = node.child_by_field_name("superclasses") {
            let mut cursor = superclasses.walk();
            if cursor.goto_first_child() {
                loop {
                    let arg = cursor.node();
                    let aid = arg.kind_id();
                    if aid == k.identifier || aid == k.attribute {
                        let base_raw = node_text_trimmed(arg, src);
                        if !base_raw.is_empty() && base_raw != "object" {
                            base_names.push(base_raw.to_owned());
                            let (qual, base_name) = split_qualifier(base_raw);
                            self.semantics.base_types.push(BaseTypeSite {
                                type_id: id.clone(),
                                type_name: name,
                                base_raw,
                                base_simple: base_name,
                                line: start_line,
                                is_test: self.is_test,
                            });
                            let mut uref = UnresolvedRef::new(
                                &id,
                                base_name,
                                RelationshipKind::InheritsFrom,
                            )
                            .with_line(start_line);
                            if let Some(q) = qual {
                                uref = uref.with_qualifier(q);
                            }
                            self.pf.add_unresolved(uref);
                        }
                    } else if aid == k.subscript {
                        if let Some(val) = arg.child_by_field_name("value") {
                            let base_raw = node_text_trimmed(val, src);
                            if !base_raw.is_empty() {
                                base_names.push(base_raw.to_owned());
                                let (qual, base_name) = split_qualifier(base_raw);
                                let mut uref = UnresolvedRef::new(
                                    &id,
                                    base_name,
                                    RelationshipKind::InheritsFrom,
                                )
                                .with_line(start_line);
                                if let Some(q) = qual {
                                    uref = uref.with_qualifier(q);
                                }
                                self.pf.add_unresolved(uref);
                            }
                        }
                    } else if aid == k.keyword_argument
                        && let (Some(kn), Some(v)) = (
                            arg.child_by_field_name("name"),
                            arg.child_by_field_name("value"),
                        )
                        && node_text_trimmed(kn, src) == "table"
                        && node_text_trimmed(v, src) == "True"
                    {
                        has_table_kwarg_true = true;
                    }
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
        }

        // Inspect class body for fields (`Member`), `__tablename__`, `Meta.db_table`, DRF `permission_classes`
        let mut explicit_table_name: Option<String> = None;
        let mut drf_permissions: Vec<String> = Vec::new();

        if let Some(body) = node.child_by_field_name("body") {
            let mut bcur = body.walk();
            if bcur.goto_first_child() {
                loop {
                    let stmt = bcur.node();
                    let sid = stmt.kind_id();
                    if sid == k.expression_statement {
                        if let Some(assign) = first_child_of_kind_id(stmt, k.assignment)
                            && let Some(left) = assign.child_by_field_name("left")
                                && left.kind_id() == k.identifier {
                                    let field_name = node_text_trimmed(left, src);
                                    if field_name == "__tablename__" {
                                        if let Some(right) = assign.child_by_field_name("right")
                                            && right.kind_id() == k.string
                                                && let Some(t) = unquote_python_string(
                                                    node_text_trimmed(right, src),
                                                )
                                                    && !t.is_empty() {
                                                        explicit_table_name = Some(t.to_owned());
                                                    }
                                    } else if field_name == "permission_classes"
                                        && let Some(right) = assign.child_by_field_name("right") {
                                            collect_identifiers(right, src, &mut drf_permissions);
                                        }
                                }
                    } else if sid == k.class_definition
                        && let Some(meta_name) = child_by_field_text(stmt, "name", src)
                            && meta_name == "Meta"
                                && let Some(t) = extract_meta_db_table(stmt, src) {
                                    explicit_table_name = Some(t);
                                }
                    if !bcur.goto_next_sibling() {
                        break;
                    }
                }
            }
        }

        if !drf_permissions.is_empty() {
            extracted.set_prop("permission_classes", drf_permissions);
        }

        self.pf.add_node(extracted);
        let class_rel = if parent_id == self.file_id {
            RelationshipKind::Contains
        } else {
            RelationshipKind::Declares
        };
        self.pf.add_edge(ExtractedEdge::new(parent_id, &id, class_rel));

        // ORM Model -> Table node extraction (SQLAlchemy, Django, SQLModel, Tortoise, Peewee, Beanie/MongoEngine)
        if !self.is_test
            && let Some(table_name) =
                self.detect_orm_table_name(name, &base_names, has_table_kwarg_true, explicit_table_name)
            {
                let tid = ids::table_id(&table_name);
                self.pf.add_node(
                    ExtractedNode::new(&tid, NodeKind::Table, &table_name)
                        .with_path(self.ctx.file_path)
                        .with_file_path(self.ctx.file_path)
                        .with_language("python")
                        .with_line_range(start_line, end_line)
                        .with_prop("model_class", name),
                );
                self.pf.add_edge(ExtractedEdge::new(
                    &id,
                    &tid,
                    RelationshipKind::PersistedIn,
                ));
            }

        // Record class-level decorators as DecoratorSites for declarative framework extensions
        if !self.is_test {
            for dec in decorators {
                self.push_python_decorator_site(*dec, parent_id, &id, name, true);
            }
        }

        if let Some(body) = node.child_by_field_name("body") {
            self.visit_children(body, &id, Some(&qualified), enclosing_fn);
        }
    }

    fn detect_orm_table_name(
        &self,
        class_name: &str,
        bases: &[String],
        has_table_kwarg_true: bool,
        explicit_table_name: Option<String>,
    ) -> Option<String> {
        if let Some(tbl) = explicit_table_name {
            return Some(tbl);
        }

        let is_orm_base = bases.iter().any(|b| {
            let leaf = b.rsplit('.').next().unwrap_or(b);
            matches!(
                b.as_str(),
                "models.Model"
                    | "db.Model"
                    | "peewee.Model"
                    | "tortoise.models.Model"
                    | "Base"
                    | "DeclarativeBase"
                    | "AbstractUser"
                    | "AbstractBaseUser"
                    | "Document"
                    | "DynamicDocument"
            ) || (leaf == "SQLModel" && has_table_kwarg_true)
                || (leaf == "Model"
                    && (self.has_import_prefix("django")
                        || self.has_import_prefix("sqlalchemy")
                        || self.has_import_prefix("flask_sqlalchemy")
                        || self.has_import_prefix("tortoise")
                        || self.has_import_prefix("peewee")))
                || (leaf == "BaseModel" && self.has_import_prefix("peewee"))
        });

        if is_orm_base {
            Some(to_snake_case(class_name))
        } else {
            None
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
