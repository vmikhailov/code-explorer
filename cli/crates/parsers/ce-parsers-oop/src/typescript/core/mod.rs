//! Core TypeScript & JavaScript language parser (`tree-sitter-typescript` + `tree-sitter-javascript`).
//!
//! Handles `.ts`, `.tsx`, `.mts`, `.cts`, `.js`, `.jsx`, `.mjs`, and `.cjs` files, extracting:
//! - `File`, `Type` (`class`, `interface`, `type_alias`, `enum`), `Function` (declarations,
//!   methods, method signatures, arrow/function expressions, object methods, named callbacks),
//!   `Member` (class fields, interface/type properties, enum members, object literal properties,
//!   module-level variables/constants), React/TSX `Component`, Express/Fastify/Hono/Koa `Endpoint`.
//! - `Scope` (`try`, `catch`, `finally`, `branch`, `loop`, `switch`), `Parameter`,
//!   `CallLiteral`, and `CallArgument` nodes for deep static analysis and SIG gates.
//! - Collects `imports`, `CallSite`, and `DecoratorSite` during the single Tree-sitter walk and
//!   dispatches to `libraries::ts_extension_registry()` and `frameworks::apply_ts_frameworks()`.

mod calls;
mod helpers;
mod members;
#[cfg(test)]
mod tests;

use helpers::*;
use crate::typescript::kinds::{JS_KINDS, JS_LANGUAGE, TS_KINDS, TS_LANGUAGE, TSX_KINDS, TSX_LANGUAGE, TsKinds};

use ce_parsers_shared::{
    CallArg, CallSite, DecoratorSite, ExtractedEdge, ExtractedNode, LanguageParser, NodeKind,
    ParseContext, ParseResult, ParsedFile, RelationshipKind, SemanticContext, UnresolvedRef,
    child_by_field_text, emit_call_literal_node,
    emit_uast_scopes, extract_file_node, first_child_of_kind_id, ids, is_kind, is_generic_test_dir,
    line_range, node_text, node_text_trimmed, parse_tree, start_position_1based, walk_preorder,
};
use ce_uast::UastArena;
use rustc_hash::FxHashSet;
use tree_sitter::{Language, Node};

const MAX_OBJECT_LITERAL_DEPTH: u8 = 6;
const MAX_CALL_SITE_ARGS: usize = 6;
const MAX_SYNTAX_ISSUES_PER_FILE: usize = 3;

/// Tree-sitter backed TypeScript & JavaScript parser (`.ts`, `.tsx`, `.mts`, `.cts`, `.js`, `.jsx`, `.mjs`, `.cjs`).
#[derive(Debug, Default, Clone, Copy)]
pub struct TypeScriptParser;

impl TypeScriptParser {
    #[inline]
    pub const fn new() -> Self {
        Self
    }
}

impl LanguageParser for TypeScriptParser {
    #[inline]
    fn name(&self) -> &'static str {
        "typescript"
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        if is_generic_test_dir(rel_path) {
            return true;
        }
        let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
        if lower
            .split('/')
            .any(|seg| matches!(seg, "__tests__" | "__mocks__" | "__fixtures__" | "spec" | "specs"))
        {
            return true;
        }
        let fname = lower.rsplit('/').next().unwrap_or(&lower);
        fname.ends_with(".spec.ts")
            || fname.ends_with(".spec.tsx")
            || fname.ends_with(".spec.js")
            || fname.ends_with(".spec.jsx")
            || fname.ends_with(".test.ts")
            || fname.ends_with(".test.tsx")
            || fname.ends_with(".test.js")
            || fname.ends_with(".test.jsx")
            || fname.contains(".stories.")
            || fname.contains(".story.")
            || lower.contains("/cypress/")
            || lower.contains("/playwright/")
    }

    fn should_skip_file(&self, file_name: &str) -> bool {
        let lower = file_name.to_ascii_lowercase();
        lower.ends_with(".d.ts")
            || lower.ends_with(".d.mts")
            || lower.ends_with(".d.cts")
            || lower.ends_with(".min.js")
            || lower.ends_with(".min.mjs")
            || lower.ends_with(".min.cjs")
            || lower.ends_with(".bundle.js")
            || lower.ends_with(".bundle.min.js")
            || lower.ends_with("_debug.ts")
            || lower.ends_with("_debug.js")
    }

    fn parse_to_uast(
        &self,
        ctx: &ParseContext<'_>,
    ) -> Option<(ce_uast::UastArena, ce_uast::NodeId)> {
        let (language, k, lang_label) = select_grammar(ctx.file_path);
        let tree = parse_tree(language, ctx.source, lang_label).ok()?;
        let mut arena = ce_uast::UastArena::with_capacity(256);
        let root =
            crate::typescript::uast::convert_ts_file_to_uast(&mut arena, tree.root_node(), ctx.source, k);
        Some((arena, root))
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::TYPESCRIPT_SEMANTIC_PROFILE
    }

    fn runtime_family(&self) -> u8 {
        1
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let (language, k, lang_label) = select_grammar(ctx.file_path);
        let tree = parse_tree(language, ctx.source, lang_label)?;
        let is_test = ctx.is_test_project || self.is_test_file(ctx.file_path);
        let project_key = ctx.project_name.unwrap_or("default");

        let mut pf =
            ParsedFile::new(ctx.file_path, lang_label).with_semantic_profile(self.semantic_profile());
        let mut file_node = extract_file_node(ctx, lang_label).with_prop("is_test", is_test);
        if let Some(drv) = detect_ts_config_db_driver(ctx.file_path, ctx.source) {
            file_node.set_prop("db_driver_engine", drv);
        }
        pf.add_node(file_node);

        let file_id = ctx.file_id();
        let root = tree.root_node();
        if root.has_error() {
            emit_syntax_error_issues(root, ctx, &file_id, &mut pf);
        }

        let mut imports: Vec<String> = Vec::new();
        let mut calls: Vec<CallSite<'_>> = Vec::new();
        let mut decorators: Vec<DecoratorSite<'_>> = Vec::new();

        let (force_module_init, const_kv, const_list) = {
            let mut walker = TsWalker {
                ctx,
                k,
                lang_label,
                file_id: file_id.clone(),
                project_key,
                is_test,
                pf: &mut pf,
                type_id_counts: rustc_hash::FxHashMap::default(),
                fn_id_counts: rustc_hash::FxHashMap::default(),
                seen_member_ids: FxHashSet::default(),
                seen_member_names_by_parent: FxHashSet::default(),
                seen_endpoint_ids: FxHashSet::default(),
                seen_scope_ids: FxHashSet::default(),
                seen_imports: FxHashSet::default(),
                top_level_calls: FxHashSet::default(),
                has_top_level_code: false,
                in_arrow_fn: false,
                const_kv: serde_json::Map::new(),
                const_list: Vec::new(),
                imports: &mut imports,
                calls: &mut calls,
                decorators: &mut decorators,
                uast_arena: UastArena::with_capacity(64),
            };

            walker.visit_program(root, &file_id);
            (
                walker.has_top_level_code || !walker.top_level_calls.is_empty(),
                walker.const_kv,
                walker.const_list,
            )
        };
        if let Some(file_node) = pf.nodes.first_mut()
            && file_node.kind == NodeKind::File
        {
            if !const_kv.is_empty() {
                file_node.set_prop("const_kv", serde_json::Value::Object(const_kv));
            }
            if !const_list.is_empty() {
                file_node.set_prop("const_list", serde_json::Value::Array(const_list));
            }
        }

        let sem_ctx = SemanticContext {
            file_path: ctx.file_path,
            project_name: project_key,
            imports: &imports,
            project_packages: ctx.project_packages,
            is_test,
        };
        super::libraries::ts_extension_registry().apply_calls(&calls, &sem_ctx, &mut pf);
        super::frameworks::apply_ts_frameworks(
            &tree,
            ctx.source,
            ctx,
            &imports,
            &calls,
            &decorators,
            is_test,
            &mut pf,
        );
        ce_parsers_shared::promote_file_calls_to_module_init(
            &mut pf,
            ctx.file_path,
            &file_id,
            lang_label,
            is_test,
            force_module_init,
        );
        if !decorators.is_empty() {
            let mut decs_by_target: rustc_hash::FxHashMap<&str, Vec<String>> =
                rustc_hash::FxHashMap::default();
            for dec in &decorators {
                if dec.target_id.is_empty() {
                    continue;
                }
                let formatted = if dec.args.is_empty() {
                    format!("@{}", dec.name)
                } else {
                    let arg_list: Vec<&str> = dec.args.iter().map(|a| a.raw).collect();
                    format!("@{}({})", dec.name, arg_list.join(", "))
                };
                decs_by_target
                    .entry(dec.target_id.as_str())
                    .or_default()
                    .push(formatted);
            }
            for node in &mut pf.nodes {
                if let Some(list) = decs_by_target.get(node.id.as_str()) {
                    node.set_prop("decorators", serde_json::json!(list));
                }
            }
        }

        Ok(pf)
    }
}

/// Mirrors C# `Layer3SyntacticAnalyzer.PopulateMemberNodesFromRawVariables`
/// (`ConfigRegex`, `ConfigInitializerRegex`, `EtlRegex`, `SqlQueryRegex`).
fn is_config_or_etl_variable(name: &str, init_text: &str) -> bool {
    if name.len() >= 3 {
        let lower = name.to_ascii_lowercase();
        if lower.contains("config")
            || lower.contains("setting")
            || lower.contains("cfg")
            || lower.contains("db_conn")
            || lower.contains("dbconn")
            || lower.contains("user")
            || lower.contains("pass")
            || lower.contains("token")
            || lower.contains("secret")
            || lower.contains("auth")
            || lower.contains("api_key")
            || lower.contains("apikey")
            || lower.contains("connection_string")
            || lower.contains("connectionstring")
        {
            return true;
        }
        if contains_ascii_word(
            &lower,
            &[
                "env", "url", "uri", "port", "host", "key", "etl", "sql", "query", "select",
                "insert", "upsert", "schema", "table", "column", "database", "migration",
                "extract", "transform", "load",
            ],
        ) {
            return true;
        }
    }
    if init_text.len() >= 6 {
        let lower_init = init_text.to_ascii_lowercase();
        if lower_init.contains("process.env")
            || lower_init.contains("configuration[")
            || lower_init.contains("environment.getenvironmentvariable")
            || lower_init.contains("system.environment")
            || lower_init.contains("import.meta.env")
            || lower_init.contains("dotenv")
        {
            return true;
        }
        let stripped = lower_init.trim_start_matches(|c: char| {
            c.is_whitespace() || matches!(c, '@' | '$' | '"' | '\'' | '`')
        });
        for kw in [
            "select",
            "insert",
            "update",
            "delete",
            "create table",
            "drop table",
            "merge",
            "alter table",
        ] {
            if let Some(rest) = stripped.strip_prefix(kw)
                && rest.chars().next().is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_')
            {
                return true;
            }
        }
    }
    false
}

fn contains_ascii_word(haystack: &str, words: &[&str]) -> bool {
    let bytes = haystack.as_bytes();
    for &w in words {
        let mut start = 0;
        while let Some(pos) = haystack[start..].find(w) {
            let abs = start + pos;
            let before_ok = abs == 0
                || !(bytes[abs - 1].is_ascii_alphanumeric() || bytes[abs - 1] == b'_');
            let after_idx = abs + w.len();
            let after_ok = after_idx == bytes.len()
                || !(bytes[after_idx].is_ascii_alphanumeric() || bytes[after_idx] == b'_');
            if before_ok && after_ok {
                return true;
            }
            start = abs + 1;
        }
    }
    false
}

fn select_grammar(file_path: &str) -> (&'static Language, &'static TsKinds, &'static str) {
    let ext = file_path.rsplit('.').next().unwrap_or("");
    if ext.eq_ignore_ascii_case("tsx") {
        (&TSX_LANGUAGE, &TSX_KINDS, "typescript")
    } else if ext.eq_ignore_ascii_case("ts")
        || ext.eq_ignore_ascii_case("mts")
        || ext.eq_ignore_ascii_case("cts")
    {
        (&TS_LANGUAGE, &TS_KINDS, "typescript")
    } else {
        (&JS_LANGUAGE, &JS_KINDS, "javascript")
    }
}

struct TsWalker<'a, 'b> {
    ctx: &'a ParseContext<'a>,
    k: &'static TsKinds,
    lang_label: &'static str,
    file_id: String,
    project_key: &'a str,
    is_test: bool,
    pf: &'b mut ParsedFile,
    type_id_counts: rustc_hash::FxHashMap<String, u32>,
    fn_id_counts: rustc_hash::FxHashMap<String, u32>,
    seen_member_ids: FxHashSet<String>,
    seen_member_names_by_parent: FxHashSet<(String, String)>,
    seen_endpoint_ids: FxHashSet<String>,
    seen_scope_ids: FxHashSet<String>,
    seen_imports: FxHashSet<String>,
    top_level_calls: FxHashSet<&'a str>,
    has_top_level_code: bool,
    in_arrow_fn: bool,
    const_kv: serde_json::Map<String, serde_json::Value>,
    const_list: Vec<serde_json::Value>,
    imports: &'b mut Vec<String>,
    calls: &'b mut Vec<CallSite<'a>>,
    decorators: &'b mut Vec<DecoratorSite<'a>>,
    uast_arena: UastArena,
}

impl<'a, 'b> TsWalker<'a, 'b> {
    fn visit_program(&mut self, root: Node<'_>, file_id: &str) {
        let mut cursor = root.walk();
        if !cursor.goto_first_child() {
            return;
        }
        loop {
            self.visit_top_level(cursor.node(), file_id, false, &[]);
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    fn visit_top_level(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        is_exported: bool,
        outer_decorators: &[Node<'_>],
    ) {
        let k = self.k;
        let nid = node.kind_id();
        if nid == 0 {
            return;
        }
        if nid == k.import_statement {
            self.handle_import(node);
        } else if nid == k.export_statement {
            self.handle_export(node, parent_id);
        } else if nid == k.class_declaration || nid == k.abstract_class_declaration {
            let has_call_dec = outer_decorators
                .iter()
                .any(|d| first_child_of_kind_id(*d, k.call_expression).is_some())
                || collect_direct_decorators(node, k)
                    .iter()
                    .any(|d| first_child_of_kind_id(*d, k.call_expression).is_some());
            if has_call_dec {
                self.has_top_level_code = true;
            }
            self.handle_class(node, parent_id, is_exported, outer_decorators);
        } else if nid == k.interface_declaration {
            self.handle_interface(node, parent_id, is_exported);
        } else if nid == k.type_alias_declaration {
            self.handle_type_alias(node, parent_id, is_exported);
        } else if nid == k.enum_declaration {
            self.handle_enum(node, parent_id, is_exported);
        } else if nid == k.function_declaration || nid == k.generator_function_declaration {
            self.handle_function(node, parent_id, None, is_exported, "function");
        } else if nid == k.lexical_declaration || nid == k.variable_declaration {
            self.handle_var_decl(node, parent_id, is_exported, true);
        } else if nid == k.internal_module || nid == k.module || nid == k.ambient_declaration {
            self.visit_namespace_or_ambient(node, parent_id, is_exported);
        } else if nid == k.expression_statement {
            let is_directive = node
                .named_child(0)
                .is_some_and(|c| c.kind_id() == k.string);
            if !is_directive {
                self.has_top_level_code = true;
            }
            self.handle_top_level_expression_stmt(node, parent_id);
        } else if nid == k.if_statement
            || k.is_loop_stmt(nid)
            || nid == k.switch_statement
            || nid == k.try_statement
        {
            self.has_top_level_code = true;
            let mut local_calls = FxHashSet::default();
            self.walk_body(node, parent_id, 0, 0, &mut local_calls, true, None);
        }
    }

    fn handle_export(&mut self, node: Node<'_>, parent_id: &str) {
        let src = self.ctx.source;
        let k = self.k;

        // Re-export: `export { foo } from "./bar"`
        if let Some(source_node) = node.child_by_field_name("source") {
            let spec = strip_quotes(node_text_trimmed(source_node, src));
            if !spec.is_empty() {
                let (line, _) = start_position_1based(node);
                self.record_import(spec);
                self.pf.add_unresolved(
                    UnresolvedRef::new(&self.file_id, spec, RelationshipKind::DependsOn)
                        .with_line(line)
                        .with_prop("import_kind", "reexport"),
                );
            }
        }

        // Collect decorators attached to the export_statement (e.g. `@Controller('x') export class Foo {}`)
        let export_decs = collect_direct_decorators(node, k);

        if let Some(decl) = node.child_by_field_name("declaration") {
            self.visit_top_level(decl, parent_id, true, &export_decs);
            return;
        }

        // Handle `export default ...` or child declarations
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if cid == 0 {
                    // skip
                } else if cid == k.class_declaration
                    || cid == k.abstract_class_declaration
                    || cid == k.interface_declaration
                    || cid == k.type_alias_declaration
                    || cid == k.enum_declaration
                    || cid == k.function_declaration
                    || cid == k.generator_function_declaration
                    || cid == k.lexical_declaration
                    || cid == k.variable_declaration
                    || cid == k.internal_module
                    || cid == k.module
                    || cid == k.ambient_declaration
                {
                    self.visit_top_level(c, parent_id, true, &export_decs);
                } else if cid == k.object {
                    self.extract_object_literal_members(c, parent_id, "default", true, 0);
                } else if k.is_function_expr(cid) {
                    let name = child_by_field_text(c, "name", src).unwrap_or("default");
                    self.handle_function(c, parent_id, Some(("", name)), true, "function");
                } else if cid == k.call_expression || cid == k.new_expression {
                    if let Some(fn_node) = unwrap_function_value(c, src, k) {
                        self.handle_function(
                            fn_node,
                            parent_id,
                            Some(("", "default")),
                            true,
                            "function",
                        );
                    }
                    let mut local_calls = FxHashSet::default();
                    self.walk_body(c, parent_id, 0, 0, &mut local_calls, true, None);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
    }

    fn visit_namespace_or_ambient(&mut self, node: Node<'_>, parent_id: &str, is_exported: bool) {
        let k = self.k;
        let mut cursor = node.walk();
        if !cursor.goto_first_child() {
            return;
        }
        loop {
            let c = cursor.node();
            if c.kind_id() == k.statement_block {
                let mut bc = c.walk();
                if bc.goto_first_child() {
                    loop {
                        self.visit_top_level(bc.node(), parent_id, is_exported, &[]);
                        if !bc.goto_next_sibling() {
                            break;
                        }
                    }
                }
            } else if c.is_named() {
                self.visit_top_level(c, parent_id, is_exported, &[]);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    fn handle_top_level_expression_stmt(&mut self, node: Node<'_>, parent_id: &str) {
        let k = self.k;
        // Check for top-level assignment of a function: `exports.foo = () => {}` / `module.exports = ...`
        if let Some(expr) = node.named_child(0)
            && expr.kind_id() == k.assignment_expression
            && let Some(left) = expr.child_by_field_name("left")
            && let Some(right) = expr.child_by_field_name("right")
        {
            let lhs = node_text_trimmed(left, self.ctx.source);
            let rhs_unwrapped = unwrap_ts_expr(right, k);
            if let Some(fn_node) = unwrap_function_value(rhs_unwrapped, self.ctx.source, k) {
                let (owner, short) = split_qualified_name(lhs);
                if !short.is_empty() {
                    self.handle_function(fn_node, parent_id, Some((owner, short)), true, "function");
                    return;
                }
            } else if rhs_unwrapped.kind_id() == k.class_expr {
                let (_, short) = split_qualified_name(lhs);
                let fallback = if short.is_empty() { lhs } else { short };
                self.handle_class_named(rhs_unwrapped, parent_id, true, &[], Some(fallback));
                return;
            } else if rhs_unwrapped.kind_id() == k.object {
                self.extract_object_literal_members(rhs_unwrapped, parent_id, lhs, true, 0);
                return;
            }
        }

        let mut local_calls = FxHashSet::default();
        self.walk_body(node, parent_id, 0, 0, &mut local_calls, true, None);
    }

    fn record_import(&mut self, spec: &str) {
        if self.seen_imports.insert(spec.to_owned()) {
            self.imports.push(spec.to_owned());
        }
    }

    fn handle_import(&mut self, node: Node<'_>) {
        let src = self.ctx.source;
        if let Some(source_node) = node.child_by_field_name("source") {
            let spec = strip_quotes(node_text_trimmed(source_node, src));
            if !spec.is_empty() {
                let (line, _) = start_position_1based(node);
                self.record_import(spec);
                self.pf.add_unresolved(
                    UnresolvedRef::new(&self.file_id, spec, RelationshipKind::DependsOn)
                        .with_line(line)
                        .with_prop("import_kind", "import"),
                );
            }
        }
    }

    fn handle_class(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        is_exported: bool,
        outer_decorators: &[Node<'_>],
    ) {
        self.handle_class_named(node, parent_id, is_exported, outer_decorators, None);
    }

    fn handle_class_named(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        is_exported: bool,
        outer_decorators: &[Node<'_>],
        override_name: Option<&str>,
    ) {
        let src = self.ctx.source;
        let Some(name) = child_by_field_text(node, "name", src).or(override_name) else {
            return;
        };
        if name.is_empty() {
            return;
        }

        let type_id = self.alloc_type_id(name);
        let (start_line, end_line) = line_range(node);
        let loc = end_line.saturating_sub(start_line).saturating_add(1);

        let mut is_react_component = false;

        // Collect decorators from outer export_statement, direct children, and preceding siblings (deduplicated by AST node id).
        let mut class_decs: Vec<Node<'_>> = Vec::new();
        class_decs.extend_from_slice(outer_decorators);
        let k = self.k;
        class_decs.extend(collect_direct_decorators(node, k));
        class_decs.extend(collect_preceding_sibling_decorators(node, k));
        let mut seen_dec_ids: FxHashSet<usize> = FxHashSet::default();
        class_decs.retain(|d| seen_dec_ids.insert(d.id()));

        let controller_prefix = find_controller_prefix(&class_decs, src, k);
        for dec in &class_decs {
            self.record_decorator(*dec, &type_id, &type_id, name, "", true, false);
            self.extract_decorator_object_functions(*dec, parent_id, "");
        }

        let k = self.k;
        // Heritage: extends / implements
        if let Some(heritage) = first_child_of_kind_id(node, k.class_heritage) {
            let mut hc = heritage.walk();
            if hc.goto_first_child() {
                loop {
                    let clause = hc.node();
                    let cid = clause.kind_id();
                    if cid == k.extends_clause {
                        for target in extract_heritage_targets(clause, src, k) {
                            let clean = strip_generic_args(target);
                            if is_react_base_class(clean) {
                                is_react_component = true;
                            }
                            if !clean.is_empty() {
                                self.pf.add_unresolved(
                                    UnresolvedRef::new(
                                        &type_id,
                                        clean,
                                        RelationshipKind::InheritsFrom,
                                    )
                                    .with_line(start_line),
                                );
                            }
                        }
                    } else if cid == k.implements_clause {
                        for target in extract_heritage_targets(clause, src, k) {
                            let clean = strip_generic_args(target);
                            if !clean.is_empty() {
                                self.pf.add_unresolved(
                                    UnresolvedRef::new(
                                        &type_id,
                                        clean,
                                        RelationshipKind::Implements,
                                    )
                                    .with_line(start_line),
                                );
                            }
                        }
                    }
                    if !hc.goto_next_sibling() {
                        break;
                    }
                }
            }
        }

        let mut extracted = ExtractedNode::new(&type_id, NodeKind::Type, name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language(self.lang_label)
            .with_symbol(name)
            .with_line_range(start_line, end_line)
            .with_prop("start_col", (node.start_position().column as u32).saturating_add(1))
            .with_prop("end_col", (node.end_position().column as u32).saturating_add(1))
            .with_prop("line_start", start_line)
            .with_prop("line_end", end_line)
            .with_prop("loc", loc)
            .with_prop("type_kind", "class")
            .with_prop("is_test", self.is_test)
            .with_prop("is_exported", is_exported);

        if is_react_component {
            extracted = extracted
                .with_prop("is_component", true)
                .with_prop("entity_kind", "component");
        }

        self.pf.add_node(extracted);
        self.pf
            .add_edge(ExtractedEdge::new(parent_id, &type_id, RelationshipKind::Contains));

        // Visit class body methods and properties
        if let Some(body) = node.child_by_field_name("body") {
            let mut bc = body.walk();
            if bc.goto_first_child() {
                loop {
                    let member = bc.node();
                    let mid = member.kind_id();
                    if mid != 0 && (mid == k.method_definition || mid == k.method_signature) {
                        self.handle_method(
                            member,
                            &type_id,
                            name,
                            controller_prefix.as_deref(),
                        );
                    } else if mid != 0
                        && (mid == k.public_field_definition
                            || mid == k.field_definition
                            || mid == k.property_definition)
                    {
                        self.handle_class_field(
                            member,
                            &type_id,
                            name,
                            controller_prefix.as_deref(),
                        );
                    }
                    if !bc.goto_next_sibling() {
                        break;
                    }
                }
            }
        }
    }

    fn handle_interface(&mut self, node: Node<'_>, parent_id: &str, is_exported: bool) {
        let src = self.ctx.source;
        let Some(name) = child_by_field_text(node, "name", src) else {
            return;
        };
        let type_id = self.alloc_type_id(name);
        let (start_line, end_line) = line_range(node);
        let loc = end_line.saturating_sub(start_line).saturating_add(1);

        let extracted = ExtractedNode::new(&type_id, NodeKind::Type, name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language(self.lang_label)
            .with_symbol(name)
            .with_line_range(start_line, end_line)
            .with_prop("start_col", (node.start_position().column as u32).saturating_add(1))
            .with_prop("end_col", (node.end_position().column as u32).saturating_add(1))
            .with_prop("line_start", start_line)
            .with_prop("line_end", end_line)
            .with_prop("loc", loc)
            .with_prop("type_kind", "interface")
            .with_prop("is_test", self.is_test)
            .with_prop("is_exported", is_exported);

        self.pf.add_node(extracted);
        self.pf
            .add_edge(ExtractedEdge::new(parent_id, &type_id, RelationshipKind::Contains));

        let k = self.k;
        if let Some(ext_clause) = first_child_of_kind_id(node, k.extends_type_clause) {
            for target in extract_heritage_targets(ext_clause, src, k) {
                let clean = strip_generic_args(target);
                if !clean.is_empty() {
                    self.pf.add_unresolved(
                        UnresolvedRef::new(&type_id, clean, RelationshipKind::InheritsFrom)
                            .with_line(start_line),
                    );
                }
            }
        }

        if let Some(body) = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.interface_body))
            .or_else(|| first_child_of_kind_id(node, k.object_type))
        {
            self.extract_type_body_members(body, &type_id, name);
        }
    }

    fn handle_type_alias(&mut self, node: Node<'_>, parent_id: &str, is_exported: bool) {
        let src = self.ctx.source;
        let Some(name) = child_by_field_text(node, "name", src) else {
            return;
        };
        let type_id = self.alloc_type_id(name);
        let (start_line, end_line) = line_range(node);
        let loc = end_line.saturating_sub(start_line).saturating_add(1);

        let extracted = ExtractedNode::new(&type_id, NodeKind::Type, name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language(self.lang_label)
            .with_symbol(name)
            .with_line_range(start_line, end_line)
            .with_prop("start_col", (node.start_position().column as u32).saturating_add(1))
            .with_prop("end_col", (node.end_position().column as u32).saturating_add(1))
            .with_prop("line_start", start_line)
            .with_prop("line_end", end_line)
            .with_prop("loc", loc)
            .with_prop("type_kind", "interface")
            .with_prop("is_test", self.is_test)
            .with_prop("is_exported", is_exported);

        self.pf.add_node(extracted);
        self.pf
            .add_edge(ExtractedEdge::new(parent_id, &type_id, RelationshipKind::Contains));

        // Extract `property_signature` / `method_signature` from object type aliases (`type Foo = { a: string; }`)
        if let Some(value) = node.child_by_field_name("value") {
            self.extract_object_types_from_type_expr(value, &type_id, name);
        }
    }

    fn extract_object_types_from_type_expr(
        &mut self,
        node: Node<'_>,
        type_id: &str,
        owner_name: &str,
    ) {
        let k = self.k;
        let nid = node.kind_id();
        if nid == k.object_type {
            self.extract_type_body_members(node, type_id, owner_name);
        } else if nid != 0
            && (nid == k.intersection_type
                || nid == k.union_type
                || nid == k.parenthesized_type)
        {
            let mut cursor = node.walk();
            if cursor.goto_first_child() {
                loop {
                    let c = cursor.node();
                    if c.is_named() {
                        self.extract_object_types_from_type_expr(c, type_id, owner_name);
                    }
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
        }
    }

    fn extract_type_body_members(&mut self, body: Node<'_>, type_id: &str, owner_name: &str) {
        let k = self.k;
        let mut cursor = body.walk();
        if !cursor.goto_first_child() {
            return;
        }
        loop {
            let member = cursor.node();
            if is_kind(member, k.method_signature) {
                self.handle_method(member, type_id, owner_name, None);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    fn handle_enum(&mut self, node: Node<'_>, parent_id: &str, is_exported: bool) {
        let src = self.ctx.source;
        let Some(name) = child_by_field_text(node, "name", src) else {
            return;
        };
        let type_id = self.alloc_type_id(name);
        let (start_line, end_line) = line_range(node);
        let loc = end_line.saturating_sub(start_line).saturating_add(1);

        let extracted = ExtractedNode::new(&type_id, NodeKind::Type, name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language(self.lang_label)
            .with_symbol(name)
            .with_line_range(start_line, end_line)
            .with_prop("start_col", (node.start_position().column as u32).saturating_add(1))
            .with_prop("end_col", (node.end_position().column as u32).saturating_add(1))
            .with_prop("line_start", start_line)
            .with_prop("line_end", end_line)
            .with_prop("loc", loc)
            .with_prop("type_kind", "enum")
            .with_prop("is_test", self.is_test)
            .with_prop("is_exported", is_exported);

        self.pf.add_node(extracted);
        self.pf
            .add_edge(ExtractedEdge::new(parent_id, &type_id, RelationshipKind::Contains));

        // Enum members are not materialized as standalone Member nodes (matching C# TypeScriptSyntaxAdapter),
        // but string-valued enum members (`EnvEnum.FOO = 'bar'`, `Method.Get = 'GET'`) are recorded in `const_list`.
        if let Some(body) = node.child_by_field_name("body") {
            let mut next_auto_num: Option<i64> = Some(0);
            let mut cursor = body.walk();
            if cursor.goto_first_child() {
                loop {
                    let item = cursor.node();
                    if item.is_named()
                        && let Some(mname) = child_by_field_text(item, "name", src)
                    {
                        let (mln, _) = line_range(item);
                        let clean_m = strip_quotes(mname);
                        let val_node = item.child_by_field_name("value");
                        if let Some(sv) = extract_ts_const_string(val_node, src, self.k) {
                            next_auto_num = None;
                            if !clean_m.is_empty() && !sv.is_empty() {
                                let qual = format!("{name}.{clean_m}");
                                self.const_kv
                                    .entry(qual.clone())
                                    .or_insert_with(|| serde_json::Value::String(sv.to_owned()));
                                self.const_list.push(serde_json::json!([qual, mln, sv]));
                            }
                        } else if let Some(vn) = val_node
                            && vn.kind_id() == self.k.number
                        {
                            let ntxt = node_text_trimmed(vn, src);
                            if let Ok(parsed_n) = ntxt.parse::<i64>() {
                                next_auto_num = Some(parsed_n + 1);
                            } else {
                                next_auto_num = None;
                            }
                            if !clean_m.is_empty() && !ntxt.is_empty() {
                                let qual = format!("{name}.{clean_m}");
                                self.const_kv
                                    .entry(qual.clone())
                                    .or_insert_with(|| serde_json::Value::String(ntxt.to_owned()));
                                self.const_list.push(serde_json::json!([qual, mln, ntxt]));
                            }
                        } else if val_node.is_none()
                            && let Some(auto_n) = next_auto_num
                        {
                            next_auto_num = Some(auto_n + 1);
                            if !clean_m.is_empty() {
                                let ntxt = auto_n.to_string();
                                let qual = format!("{name}.{clean_m}");
                                self.const_kv
                                    .entry(qual.clone())
                                    .or_insert_with(|| serde_json::Value::String(ntxt.clone()));
                                self.const_list.push(serde_json::json!([qual, mln, ntxt]));
                            }
                        }
                    }
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
        }
    }

}

const TS_DB_DRIVER_PATTERNS: &[(&str, &str)] = &[
    ("type: 'postgres'", "PostgreSQL"),
    ("type: \"postgres\"", "PostgreSQL"),
    ("dialect: 'postgres'", "PostgreSQL"),
    ("dialect: \"postgres\"", "PostgreSQL"),
    ("type: 'mysql'", "MySQL"),
    ("type: \"mysql\"", "MySQL"),
    ("dialect: 'mysql'", "MySQL"),
    ("dialect: \"mysql\"", "MySQL"),
    ("type: 'sqlite'", "SQLite"),
    ("type: \"sqlite\"", "SQLite"),
    ("dialect: 'sqlite'", "SQLite"),
    ("dialect: \"sqlite\"", "SQLite"),
];

fn detect_ts_config_db_driver(file_path: &str, source: &str) -> Option<&'static str> {
    let fname = file_path.rsplit(['/', '\\']).next().unwrap_or(file_path);
    let fname_low = fname.to_ascii_lowercase();
    if !fname_low.contains("config") && !fname_low.contains("datasource") {
        return None;
    }
    let lower = source.to_ascii_lowercase();
    for &(pat, eng) in TS_DB_DRIVER_PATTERNS {
        if lower.contains(pat) {
            return Some(eng);
        }
    }
    None
}
