//! Tree-sitter Go language parser (`.go`) and Go library semantic extensions.
//!
//! Extracts:
//! - `File` (with `package`, `is_test`), `Type` (`struct`, `interface`, `type`),
//!   `Member` (struct fields + embedded struct `InheritsFrom`), `Function` (package functions,
//!   receiver methods linked via `HasMethod`, interface methods), `EntryPoint` (`main`, Cobra CLI).
//! - `Scope` (`branch`/`if`, `loop`/`for`, `switch`, `select`, `defer`), `Parameter`,
//!   and `CallLiteral` nodes for deep static analysis and SIG gates.
//! - Collects `imports` and `CallSite` events during the single Tree-sitter walk and dispatches
//!   to [`libraries::go_extension_registry()`] and [`libraries::apply_go_special_semantics()`].

pub mod libraries;

use std::sync::LazyLock;

use ce_parsers_shared::{
    CallArg, CallSite, ExtractedEdge, ExtractedNode, LanguageParser, NodeKind, ParseContext,
    ParseResult, ParsedFile, RelationshipKind, SemanticContext, UnresolvedRef,
    child_by_field_text, emit_call_literal_node,
    emit_uast_scopes, extract_file_node, first_child_of_kind_id, ids, is_generic_test_dir,
    line_range, node_text_trimmed, parse_tree, start_position_1based,
};
use ce_uast::UastArena;
use rustc_hash::{FxHashMap, FxHashSet};
use tree_sitter::{Language, Node};

static GO_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_go::LANGUAGE.into());

const MAX_CALL_SITE_ARGS: usize = 6;

/// Tree-sitter parser for Go (`.go`) source files.
#[derive(Debug, Default, Clone, Copy)]
pub struct GoParser;

impl GoParser {
    #[inline]
    pub const fn new() -> Self {
        Self
    }
}

impl LanguageParser for GoParser {
    #[inline]
    fn name(&self) -> &'static str {
        "go"
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["go"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        if is_generic_test_dir(rel_path) {
            return true;
        }
        let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
        lower.ends_with("_test.go") || lower.split('/').any(|seg| seg == "testdata")
    }

    fn should_skip_file(&self, file_name: &str) -> bool {
        let lower = file_name.to_ascii_lowercase();
        lower.ends_with(".pb.go")
            || lower.ends_with(".pb.gw.go")
            || lower.ends_with("_generated.go")
            || lower.ends_with(".generated.go")
    }

    fn parse_to_uast(
        &self,
        ctx: &ParseContext<'_>,
    ) -> Option<(ce_uast::UastArena, ce_uast::NodeId)> {
        let tree = parse_tree(&GO_LANGUAGE, ctx.source, self.name()).ok()?;
        let mut arena = ce_uast::UastArena::with_capacity(256);
        let root = uast::convert_go_file_to_uast(&mut arena, tree.root_node(), ctx.source);
        Some((arena, root))
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GO_SEMANTIC_PROFILE
    }

    fn runtime_family(&self) -> u8 {
        3
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let tree = parse_tree(&GO_LANGUAGE, ctx.source, self.name())?;
        let is_test = ctx.is_test_project || self.is_test_file(ctx.file_path);
        let project_key = ctx.project_name.or(ctx.project_id).unwrap_or("default");

        let mut pf =
            ParsedFile::new(ctx.file_path, self.name()).with_semantic_profile(self.semantic_profile());
        let file_id = ctx.file_id();
        let mut file_node = extract_file_node(ctx, self.name()).with_prop("is_test", is_test);

        let root = tree.root_node();
        let mut package_name: Option<&str> = None;

        let k = kinds();
        // First pass: capture package name before emitting file node
        if let Some(pkg_clause) = first_child_of_kind_id(root, k.package_clause)
            && let Some(pkg_id) = first_child_of_kind_id(pkg_clause, k.package_identifier) {
                let pkg = node_text_trimmed(pkg_id, ctx.source);
                if !pkg.is_empty() {
                    package_name = Some(pkg);
                    file_node.set_prop("package", pkg);
                }
            }
        pf.add_node(file_node);

        let mut imports: Vec<String> = Vec::new();
        let mut calls: Vec<CallSite<'_>> = Vec::new();

        {
            let mut state = GoWalkState {
                ctx,
                pf: &mut pf,
                file_id: &file_id,
                package_name,
                is_test,
                local_types: FxHashMap::default(),
                emitted_ids: FxHashSet::default(),
                seen_imports: FxHashSet::default(),
                seen_scope_ids: FxHashSet::default(),
                imports: &mut imports,
                calls: &mut calls,
                uast_arena: UastArena::with_capacity(64),
            };

            // Pre-scan top-level types so methods can attach HasMethod edges cleanly
            state.collect_top_level_types(root);
            state.visit_children(root, &file_id, None, is_test);
        }

        let sem_ctx = SemanticContext {
            file_path: ctx.file_path,
            project_name: project_key,
            imports: &imports,
            is_test,
        };
        libraries::go_extension_registry().apply_calls(&calls, &sem_ctx, &mut pf);
        libraries::apply_go_special_semantics(&calls, &sem_ctx, &mut pf);

        Ok(pf)
    }
}

struct GoWalkState<'a, 'pf> {
    ctx: &'a ParseContext<'a>,
    pf: &'pf mut ParsedFile,
    file_id: &'a str,
    package_name: Option<&'a str>,
    is_test: bool,
    local_types: FxHashMap<&'a str, String>,
    emitted_ids: FxHashSet<String>,
    seen_imports: FxHashSet<String>,
    seen_scope_ids: FxHashSet<String>,
    imports: &'pf mut Vec<String>,
    calls: &'pf mut Vec<CallSite<'a>>,
    uast_arena: UastArena,
}

impl<'a, 'pf> GoWalkState<'a, 'pf> {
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

    fn collect_top_level_types(&mut self, root: Node<'_>) {
        let src = self.ctx.source;
        let mut cursor = root.walk();
        if !cursor.goto_first_child() {
            return;
        }
        let k = kinds();
        loop {
            let child = cursor.node();
            if child.kind_id() == k.type_declaration {
                let mut tc = child.walk();
                if tc.goto_first_child() {
                    loop {
                        let spec = tc.node();
                        let sid = spec.kind_id();
                        if (sid == k.type_spec || sid == k.type_alias)
                            && let Some(name) = child_by_field_text(spec, "name", src) {
                                let (start_line, _) = line_range(spec);
                                let id = self.unique_id(
                                    ids::type_id(self.ctx.file_path, name),
                                    start_line,
                                );
                                self.local_types.insert(name, id);
                            }
                        if !tc.goto_next_sibling() {
                            break;
                        }
                    }
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    fn visit_children(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        enclosing_fn: Option<&str>,
        in_test: bool,
    ) {
        let mut cursor = node.walk();
        if !cursor.goto_first_child() {
            return;
        }
        loop {
            self.visit_node(cursor.node(), parent_id, enclosing_fn, in_test);
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    fn visit_node(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        enclosing_fn: Option<&str>,
        in_test: bool,
    ) {
        let k = kinds();
        let nid = node.kind_id();
        if nid == k.import_declaration {
            self.visit_import_declaration(node);
        } else if nid == k.type_declaration {
            self.visit_type_declaration(node, parent_id);
        } else if nid == k.const_declaration || nid == k.var_declaration {
            let is_const = nid == k.const_declaration;
            if is_const || enclosing_fn.is_none() {
                self.visit_go_var_or_const(node, parent_id, is_const);
            }
            self.visit_children(node, parent_id, enclosing_fn, in_test);
        } else if nid == k.function_declaration {
            self.visit_function(node, parent_id);
        } else if nid == k.method_declaration {
            self.visit_method(node);
        } else if nid == k.call_expression {
            let caller = enclosing_fn.unwrap_or(parent_id);
            self.visit_call(node, caller, in_test);
            self.visit_children(node, parent_id, enclosing_fn, in_test);
        } else {
            self.visit_children(node, parent_id, enclosing_fn, in_test);
        }
    }

    fn visit_import_declaration(&mut self, node: Node<'_>) {
        let src = self.ctx.source;
        let mut stack = vec![node];
        let k = kinds();
        while let Some(cur) = stack.pop() {
            if cur.kind_id() == k.import_spec {
                if let Some(path_node) = cur.child_by_field_name("path") {
                    let raw = node_text_trimmed(path_node, src);
                    let path = raw.trim_matches(|c| c == '"' || c == '`');
                    if !path.is_empty() {
                        let (line, _) = start_position_1based(cur);
                        self.pf.add_unresolved(
                            UnresolvedRef::new(self.file_id, path, RelationshipKind::DependsOn)
                                .with_line(line)
                                .with_prop("import_kind", "import"),
                        );
                        if self.seen_imports.insert(path.to_owned()) {
                            self.imports.push(path.to_owned());
                        }
                    }
                }
                continue;
            }
            let mut cursor = cur.walk();
            if cursor.goto_first_child() {
                loop {
                    stack.push(cursor.node());
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
        }
    }

    fn visit_go_var_or_const(&mut self, node: Node<'_>, parent_id: &str, is_const: bool) {
        let src = self.ctx.source;
        let mut cursor = node.walk();
        if !cursor.goto_first_child() {
            return;
        }
        let k = kinds();
        loop {
            let child = cursor.node();
            let cid = child.kind_id();
            if cid == k.const_spec || cid == k.var_spec {
                let (sline, eline) = line_range(child);
                let mut sc = child.walk();
                if sc.goto_first_child() {
                    loop {
                        let part = sc.node();
                        let pid = part.kind_id();
                        if pid == k.identifier {
                            let name = node_text_trimmed(part, src);
                            if !name.is_empty() && name != "_" {
                                let mid = self.unique_id(
                                    ids::member_id(self.ctx.file_path, name),
                                    sline,
                                );
                                let member = ExtractedNode::new(&mid, NodeKind::Member, name)
                                    .with_path(self.ctx.file_path)
                                    .with_file_path(self.ctx.file_path)
                                    .with_language("go")
                                    .with_symbol(name)
                                    .with_visibility(go_visibility(name))
                                    .with_line_range(sline, eline)
                                    .with_prop("member_kind", "variable")
                                    .with_prop("is_const", is_const)
                                    .with_prop("is_test", self.is_test);
                                self.pf.add_node(member);
                                self.pf.add_edge(ExtractedEdge::new(
                                    parent_id,
                                    &mid,
                                    RelationshipKind::Contains,
                                ));
                            }
                        } else if pid == k.eq || pid == k.expression_list {
                            break;
                        }
                        if !sc.goto_next_sibling() {
                            break;
                        }
                    }
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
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
