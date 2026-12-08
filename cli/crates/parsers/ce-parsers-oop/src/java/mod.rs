//! Tree-sitter Java language parser (`.java`) and Java library semantic extensions.
//!
//! Extracts:
//! - `File` (with `package`, `is_test`), `Type` (`class`, `interface`, `enum`, `record`, `annotation`),
//!   `Member` (fields), `Function` (methods, constructors), `Parameter`, `EntryPoint` (`main`, `@Scheduled`).
//! - `Scope` (`try`, `catch` with `is_empty`/`has_comment`/`exception_type`, `branch`/`if`,
//!   `loop`/`for`/`enhanced_for`/`while`/`do`, `switch`), `CallLiteral`, and `is_test`.
//! - Framework annotations: Spring MVC/WebFlux, Micronaut, Quarkus/JAX-RS, Dropwizard/Jersey,
//!   GraphQL (Spring GraphQL / Netflix DGS), SOAP/JAX-WS, gRPC/Dubbo, JPA/Hibernate `@Entity`/`@Table`/`@Query`,
//!   `@KafkaListener`/`@RabbitListener`/`@JmsListener`/`@SqsListener`/`@PulsarListener`/`@Incoming`,
//!   `@FeignClient`/`@RegisterRestClient`/`@HttpExchange`/`@GrpcClient`.
//! - Dispatches collected `CallSite`s to [`libraries::java_extension_registry()`].

pub mod libraries;
pub mod views;

pub use libraries::java_extension_registry;
pub use views::JvmViewParser;

use std::sync::LazyLock;

use ce_parsers_shared::{
    BaseTypeSite, CallArg, CallSite, DecoratorSite, ExtractedEdge, ExtractedNode, FileSemantics,
    LanguageParser, NodeKind, ParseContext, ParseResult, ParsedFile, RelationshipKind,
    SemanticContext, UnresolvedRef, child_by_field_text, emit_call_literal_node, emit_uast_scopes,
    extract_file_node, first_child_of_kind_id, ids, is_generic_test_dir, line_range,
    node_text_trimmed, parse_tree, start_position_1based,
};
use ce_uast::UastArena;
use rustc_hash::{FxHashMap, FxHashSet};
#[cfg(test)]
use serde_json::json;
use tree_sitter::{Language, Node};

static JAVA_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_java::LANGUAGE.into());

const MAX_CALL_SITE_ARGS: usize = 6;

/// Tree-sitter parser for Java (`.java`) source files.
#[derive(Debug, Default, Clone, Copy)]
pub struct JavaParser;

impl JavaParser {
    #[inline]
    pub const fn new() -> Self {
        Self
    }
}

impl LanguageParser for JavaParser {
    #[inline]
    fn name(&self) -> &'static str {
        "java"
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["java"]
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
        fname.ends_with("tests.java") || fname.ends_with("test.java")
    }

    fn parse_to_uast(
        &self,
        ctx: &ParseContext<'_>,
    ) -> Option<(ce_uast::UastArena, ce_uast::NodeId)> {
        let tree = parse_tree(&JAVA_LANGUAGE, ctx.source, self.name()).ok()?;
        let mut arena = ce_uast::UastArena::with_capacity(256);
        let root = uast::convert_java_file_to_uast(&mut arena, tree.root_node(), ctx.source);
        Some((arena, root))
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::JAVA_SEMANTIC_PROFILE
    }

    fn runtime_family(&self) -> u8 {
        5
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let tree = parse_tree(&JAVA_LANGUAGE, ctx.source, self.name())?;
        let is_test = ctx.is_test_project || self.is_test_file(ctx.file_path);
        let project_key = ctx.project_name.or(ctx.project_id).unwrap_or("default");

        let mut pf =
            ParsedFile::new(ctx.file_path, self.name()).with_semantic_profile(self.semantic_profile());
        let file_id = ctx.file_id();
        let mut file_node = extract_file_node(ctx, self.name()).with_prop("is_test", is_test);

        let root = tree.root_node();
        let mut package_name: Option<&str> = None;

        let k = kinds();
        if let Some(pkg_decl) = first_child_of_kind_id(root, k.package_declaration) {
            let mut cursor = pkg_decl.walk();
            if cursor.goto_first_child() {
                loop {
                    let child = cursor.node();
                    let cid = child.kind_id();
                    if cid == k.scoped_identifier || cid == k.identifier {
                        let pkg = node_text_trimmed(child, ctx.source);
                        if !pkg.is_empty() {
                            package_name = Some(pkg);
                            file_node.set_prop("package", pkg);
                        }
                        break;
                    }
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
        }
        pf.add_node(file_node);

        let mut imports: Vec<String> = Vec::new();
        let mut semantics = FileSemantics::default();

        {
            let mut state = JavaWalkState {
                ctx,
                pf: &mut pf,
                file_id: &file_id,
                project_key,
                package_name,
                is_test,
                emitted_counts: FxHashMap::default(),
                seen_lit_ids: FxHashSet::default(),
                seen_scope_ids: FxHashSet::default(),
                imports: &mut imports,
                semantics: &mut semantics,
                uast_arena: UastArena::with_capacity(64),
            };
            state.visit_children(root, &file_id, None, None, is_test);
        }

        let sem_ctx = SemanticContext {
            file_path: ctx.file_path,
            project_name: project_key,
            imports: &imports,
            project_packages: ctx.project_packages,
            is_test,
        };
        libraries::java_extension_registry().apply(&semantics, &sem_ctx, &mut pf);

        Ok(pf)
    }
}

struct JavaWalkState<'a, 'pf> {
    ctx: &'a ParseContext<'a>,
    pf: &'pf mut ParsedFile,
    file_id: &'a str,
    project_key: &'a str,
    package_name: Option<&'a str>,
    is_test: bool,
    emitted_counts: FxHashMap<String, u32>,
    seen_lit_ids: FxHashSet<String>,
    seen_scope_ids: FxHashSet<String>,
    imports: &'pf mut Vec<String>,
    semantics: &'pf mut FileSemantics<'a>,
    uast_arena: UastArena,
}

impl<'a, 'pf> JavaWalkState<'a, 'pf> {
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

    fn visit_children(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        enclosing_type: Option<&str>,
        enclosing_fn: Option<&str>,
        in_test: bool,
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
                in_test,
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
        in_test: bool,
    ) {
        let k = kinds();
        let nid = node.kind_id();
        if nid == k.import_declaration {
            self.visit_import(node);
        } else if nid == k.class_declaration {
            self.visit_type_decl(node, parent_id, enclosing_type, "class", in_test);
        } else if nid == k.interface_declaration {
            self.visit_type_decl(node, parent_id, enclosing_type, "interface", in_test);
        } else if nid == k.enum_declaration {
            self.visit_type_decl(node, parent_id, enclosing_type, "enum", in_test);
        } else if nid == k.record_declaration {
            self.visit_type_decl(node, parent_id, enclosing_type, "class", in_test);
        } else if nid == k.annotation_type_declaration {
            self.visit_type_decl(node, parent_id, enclosing_type, "interface", in_test);
        } else if nid == k.method_declaration {
            self.visit_method(node, parent_id, enclosing_type, false, in_test);
        } else if nid == k.constructor_declaration {
            self.visit_method(node, parent_id, enclosing_type, true, in_test);
        } else if nid == k.field_declaration {
            self.visit_field(node, parent_id, enclosing_type);
        } else if nid == k.method_invocation {
            let caller = enclosing_fn.unwrap_or(parent_id);
            self.visit_method_invocation(node, caller, in_test);
            self.visit_children(node, parent_id, enclosing_type, enclosing_fn, in_test);
        } else if nid == k.object_creation_expression {
            let caller = enclosing_fn.unwrap_or(parent_id);
            self.visit_object_creation(node, caller, in_test);
            self.visit_children(node, parent_id, enclosing_type, enclosing_fn, in_test);
        } else {
            self.visit_children(node, parent_id, enclosing_type, enclosing_fn, in_test);
        }
    }

    fn visit_import(&mut self, node: Node<'_>) {
        let src = self.ctx.source;
        let (line, _) = start_position_1based(node);
        let raw = node_text_trimmed(node, src);
        let cleaned = raw
            .trim_start_matches("import")
            .trim()
            .trim_start_matches("static")
            .trim()
            .trim_end_matches(';')
            .trim();
        if !cleaned.is_empty() {
            self.imports.push(cleaned.to_owned());
            self.pf.add_unresolved(
                UnresolvedRef::new(self.file_id, cleaned, RelationshipKind::DependsOn)
                    .with_line(line)
                    .with_prop("import_kind", "import"),
            );
        }
    }

    fn visit_type_decl(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        enclosing_type: Option<&str>,
        type_kind: &'static str,
        in_test: bool,
    ) {
        let src = self.ctx.source;
        let Some(name) = child_by_field_text(node, "name", src) else {
            return;
        };
        let (start_line, end_line) = line_range(node);
        let qualified = join_java_name(enclosing_type, name);
        let full_symbol = match enclosing_type {
            Some(_) => qualified.clone(),
            None => join_java_name(self.package_name, name),
        };
        let id = self.unique_id(ids::type_id(self.ctx.file_path, name), start_line);

        let mod_info = inspect_java_modifiers(
            node,
            src,
            parent_id,
            &id,
            name,
            true,
            &mut self.semantics.decorators,
        );

        let mut extracted = ExtractedNode::new(&id, NodeKind::Type, name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language("java")
            .with_symbol(&full_symbol)
            .with_visibility(mod_info.visibility)
            .with_line_range(start_line, end_line)
            .with_prop("start_col", (node.start_position().column as u32).saturating_add(1))
            .with_prop("end_col", (node.end_position().column as u32).saturating_add(1))
            .with_prop("type_kind", type_kind)
            .with_prop("is_test", in_test);

        if let Some(pkg) = self.package_name {
            extracted.set_prop("package", pkg);
        }
        if !mod_info.annotations.is_empty() {
            extracted.set_prop("annotations", mod_info.annotations.clone());
        }

        self.pf.add_node(extracted);
        self.pf
            .add_edge(ExtractedEdge::new(parent_id, &id, RelationshipKind::Contains));

        let k = kinds();
        // extends (superclass for class, superinterfaces for interface)
        if let Some(superclass) = node.child_by_field_name("superclass") {
            self.extract_type_refs(
                superclass,
                &id,
                name,
                RelationshipKind::InheritsFrom,
                start_line,
                in_test,
            );
        }
        if let Some(extends_ifaces) = first_child_of_kind_id(node, k.extends_interfaces) {
            self.extract_type_refs(
                extends_ifaces,
                &id,
                name,
                RelationshipKind::InheritsFrom,
                start_line,
                in_test,
            );
        }

        // implements (super_interfaces)
        if let Some(ifaces) = node.child_by_field_name("interfaces") {
            self.extract_type_refs(
                ifaces,
                &id,
                name,
                RelationshipKind::Implements,
                start_line,
                in_test,
            );
        } else if let Some(ifaces) = first_child_of_kind_id(node, k.super_interfaces) {
            self.extract_type_refs(
                ifaces,
                &id,
                name,
                RelationshipKind::Implements,
                start_line,
                in_test,
            );
        }

        if let Some(body) = node.child_by_field_name("body") {
            self.visit_children(body, &id, Some(&qualified), None, in_test);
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
