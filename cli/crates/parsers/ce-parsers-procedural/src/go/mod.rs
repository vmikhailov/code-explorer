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
                symbol_counts: FxHashMap::default(),
                seen_members_in_parent: FxHashSet::default(),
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
            project_packages: ctx.project_packages,
            is_test,
        };
        libraries::go_extension_registry().apply_calls(&calls, &sem_ctx, &mut pf);
        libraries::apply_go_special_semantics(&calls, &sem_ctx, &mut pf);
        ce_parsers_shared::promote_file_calls_to_module_init(
            &mut pf,
            ctx.file_path,
            &file_id,
            self.name(),
            is_test,
            false,
        );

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
    symbol_counts: FxHashMap<String, u32>,
    seen_members_in_parent: FxHashSet<(String, String)>,
    seen_imports: FxHashSet<String>,
    seen_scope_ids: FxHashSet<String>,
    imports: &'pf mut Vec<String>,
    calls: &'pf mut Vec<CallSite<'a>>,
    uast_arena: UastArena,
}

impl<'a, 'pf> GoWalkState<'a, 'pf> {
    fn unique_fn_id(&mut self, base: String) -> String {
        let count = {
            let entry = self.symbol_counts.entry(base.clone()).or_insert(0);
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

    fn unique_id(&mut self, base: String, line: u32) -> String {
        let count = {
            let entry = self.symbol_counts.entry(base.clone()).or_insert(0);
            *entry += 1;
            *entry
        };
        if count == 1 {
            base
        } else {
            let mut candidate = String::with_capacity(base.len() + 10);
            candidate.push_str(&base);
            candidate.push(':');
            push_u32(&mut candidate, line);
            if self.symbol_counts.contains_key(&candidate) {
                candidate.push(':');
                push_u32(&mut candidate, count);
            }
            self.symbol_counts.insert(candidate.clone(), 1);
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
            self.visit_go_var_or_const(node, enclosing_fn.unwrap_or(parent_id), is_const);
            self.visit_children(node, parent_id, enclosing_fn, in_test);
        } else if nid == k.short_var_declaration {
            self.emit_go_short_var(node, enclosing_fn.unwrap_or(parent_id));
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
        let mut cursor = node.walk();
        if !cursor.goto_first_child() {
            return;
        }
        let k = kinds();
        loop {
            let child = cursor.node();
            let cid = child.kind_id();
            if cid == k.const_spec || cid == k.var_spec {
                self.emit_go_spec(child, parent_id, is_const);
            } else if child.named_child_count() > 0 && cid != k.comment {
                // Unwrap `var_spec_list` (`var ( ... )`) and `const_spec_list` blocks.
                self.visit_go_var_or_const(child, parent_id, is_const);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    fn emit_go_spec(&mut self, child: Node<'_>, parent_id: &str, is_const: bool) {
        let src = self.ctx.source;
        let k = kinds();
        let (sline, eline) = line_range(child);
        let start_col = (child.start_position().column as u32).saturating_add(1);
        let end_col = (child.end_position().column as u32).saturating_add(1);
        let spec_str_val = extract_go_spec_string_literal(child, src);
        let scope = if parent_id.contains(":Function:") {
            "local"
        } else {
            "global"
        };

        let mut names: Vec<&str> = Vec::new();
        let mut values: Vec<&str> = Vec::new();
        let mut passed_eq = false;
        let mut sc = child.walk();
        if sc.goto_first_child() {
            loop {
                let part = sc.node();
                let pid = part.kind_id();
                if pid == k.eq {
                    passed_eq = true;
                } else if !passed_eq && pid == k.identifier {
                    names.push(node_text_trimmed(part, src));
                } else if pid == k.expression_list {
                    passed_eq = true;
                    let mut ec = part.walk();
                    if ec.goto_first_child() {
                        loop {
                            let en = ec.node();
                            if en.is_named() {
                                values.push(node_text_trimmed(en, src));
                            }
                            if !ec.goto_next_sibling() {
                                break;
                            }
                        }
                    }
                } else if passed_eq && part.is_named() {
                    values.push(node_text_trimmed(part, src));
                }
                if !sc.goto_next_sibling() {
                    break;
                }
            }
        }

        for (i, name) in names.into_iter().enumerate() {
            if name.is_empty() || name == "_" {
                continue;
            }
            let init_text = values
                .get(i)
                .map(|v| ce_parsers_shared::bounded_initializer_text(v, 512))
                .unwrap_or_default();
            let Some(var_type) =
                ce_parsers_shared::classify_raw_variable(name, &init_text, scope, is_const)
            else {
                continue;
            };
            if !self
                .seen_members_in_parent
                .insert((parent_id.to_owned(), name.to_owned()))
            {
                continue;
            }
            let mid = self.unique_id(ids::member_id(self.ctx.file_path, name), sline);
            let mut member = ExtractedNode::new(&mid, NodeKind::Member, name)
                .with_path(self.ctx.file_path)
                .with_file_path(self.ctx.file_path)
                .with_language("go")
                .with_symbol(name)
                .with_line_range(sline, eline)
                .with_prop("start_col", start_col)
                .with_prop("end_col", end_col)
                .with_prop("kind", "variable")
                .with_prop("variable_type", var_type)
                .with_prop("initializer_expression", init_text)
                .with_prop("is_constant", is_const);
            if scope == "global" {
                member.set_prop("is_static", true);
            }
            if let Some(sv) = spec_str_val
                && !self.is_test
                && is_const
                && name.to_ascii_lowercase().contains("topic")
                && (sv.to_ascii_lowercase().ends_with("_topic")
                    || sv.to_ascii_lowercase().ends_with("-topic"))
            {
                let tid = format!("ws:top:gcp:$sym:{}:{sline}:{sv}", self.ctx.file_path);
                self.pf.add_node(
                    ExtractedNode::new(&tid, NodeKind::Topic, sv)
                        .with_path(self.ctx.file_path)
                        .with_file_path(self.ctx.file_path)
                        .with_prop("broker", "gcp")
                        .with_prop("symbolic_topic_expr", sv)
                        .with_prop("is_go_const_literal", true),
                );
                self.pf.add_edge(ExtractedEdge::new(
                    parent_id,
                    &tid,
                    RelationshipKind::Consumes,
                ));
            }
            self.pf.add_node(member);
            let rel = if scope == "local" {
                RelationshipKind::Declares
            } else {
                RelationshipKind::Contains
            };
            self.pf.add_edge(ExtractedEdge::new(parent_id, &mid, rel));
        }
    }

    fn emit_go_short_var(&mut self, node: Node<'_>, parent_id: &str) {
        let src = self.ctx.source;
        let k = kinds();
        let Some(left) = node.child_by_field_name("left") else {
            return;
        };
        let Some(right) = node.child_by_field_name("right") else {
            return;
        };
        let (sline, eline) = line_range(node);
        let start_col = (node.start_position().column as u32).saturating_add(1);
        let end_col = (node.end_position().column as u32).saturating_add(1);
        let scope = if parent_id.contains(":Function:") {
            "local"
        } else {
            "global"
        };

        let mut names: Vec<&str> = Vec::new();
        if left.kind_id() == k.expression_list {
            let mut lc = left.walk();
            if lc.goto_first_child() {
                loop {
                    let ln = lc.node();
                    if ln.kind_id() == k.identifier {
                        names.push(node_text_trimmed(ln, src));
                    }
                    if !lc.goto_next_sibling() {
                        break;
                    }
                }
            }
        } else if left.kind_id() == k.identifier {
            names.push(node_text_trimmed(left, src));
        }

        let mut values: Vec<&str> = Vec::new();
        if right.kind_id() == k.expression_list {
            let mut rc = right.walk();
            if rc.goto_first_child() {
                loop {
                    let rn = rc.node();
                    if rn.is_named() {
                        values.push(node_text_trimmed(rn, src));
                    }
                    if !rc.goto_next_sibling() {
                        break;
                    }
                }
            }
        } else {
            values.push(node_text_trimmed(right, src));
        }

        for (i, name) in names.into_iter().enumerate() {
            if name.is_empty() || name == "_" {
                continue;
            }
            let init_text = values
                .get(i)
                .map(|v| ce_parsers_shared::bounded_initializer_text(v, 512))
                .unwrap_or_default();
            let Some(var_type) =
                ce_parsers_shared::classify_raw_variable(name, &init_text, scope, false)
            else {
                continue;
            };
            if !self
                .seen_members_in_parent
                .insert((parent_id.to_owned(), name.to_owned()))
            {
                continue;
            }
            let mid = self.unique_id(ids::member_id(self.ctx.file_path, name), sline);
            let mut member = ExtractedNode::new(&mid, NodeKind::Member, name)
                .with_path(self.ctx.file_path)
                .with_file_path(self.ctx.file_path)
                .with_language("go")
                .with_symbol(name)
                .with_line_range(sline, eline)
                .with_prop("start_col", start_col)
                .with_prop("end_col", end_col)
                .with_prop("kind", "variable")
                .with_prop("variable_type", var_type)
                .with_prop("initializer_expression", init_text)
                .with_prop("is_constant", false);
            if scope == "global" {
                member.set_prop("is_static", true);
            }
            self.pf.add_node(member);
            let rel = if scope == "local" {
                RelationshipKind::Declares
            } else {
                RelationshipKind::Contains
            };
            self.pf.add_edge(ExtractedEdge::new(parent_id, &mid, rel));
        }
    }

}

fn extract_go_spec_string_literal<'a>(spec: Node<'_>, src: &'a str) -> Option<&'a str> {
    let raw = node_text_trimmed(spec, src);
    let (_, rhs) = raw.split_once('=')?;
    let trimmed = rhs.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('`') && trimmed.ends_with('`')))
    {
        let inner = trimmed[1..trimmed.len() - 1].trim();
        if !inner.is_empty() && !inner.contains('"') {
            return Some(inner);
        }
    }
    None
}

mod helpers;
mod kinds;
pub(crate) mod uast;
mod walker;
#[cfg(test)]
mod tests;

use helpers::*;
use kinds::kinds;
