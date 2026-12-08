//! Tree-sitter Perl parser (`.pl`, `.pm`, `.t`) powered by `ts-parser-perl`.
//!
//! Uses pre-resolved `u16` `kind_id()` tables (`define_node_kinds!`, `SIG-RS-C-001`) for zero-cost
//! CST traversal of `package`/`class`/`role` types, `sub`/`method` functions, `our`/`my` globals,
//! `use`/`require` dependencies, `use base`/`parent` inheritance, Catalyst/Mojolicious/Dancer
//! routes, DBI SQL queries & table lineage, LWP/HTTP::Tiny external service calls, and calls.

use std::sync::LazyLock;

use ce_parsers_shared::{
    define_node_kinds, emit_external_service_call, extract_file_node, extract_sql_table_ops,
    first_child_of_kind_id, ids, is_test_file_path, line_range, looks_like_sql, node_text_trimmed,
    normalize_http_route, parse_tree, ExtractedEdge, ExtractedNode, LanguageParser, NodeKind,
    ParseContext, ParseResult, ParsedFile, RelationshipKind, UnresolvedRef,
};
use rustc_hash::FxHashSet;
use serde_json::json;
use tree_sitter::{Language, Node};

static PERL_LANGUAGE: LazyLock<Language> = LazyLock::new(|| ts_parser_perl::LANGUAGE.into());

define_node_kinds! {
    struct PerlKinds {
        ambiguous_function_call_expression => "ambiguous_function_call_expression",
        array => "array",
        assignment_expression => "assignment_expression",
        attribute => "attribute",
        attribute_name => "attribute_name",
        attribute_value => "attribute_value",
        attrlist => "attrlist",
        bareword => "bareword",
        block => "block",
        class_statement => "class_statement",
        func1op_call_expression => "func1op_call_expression",
        function => "function",
        function_call_expression => "function_call_expression",
        hash => "hash",
        interpolated_string_literal => "interpolated_string_literal",
        method => "method",
        method_call_expression => "method_call_expression",
        method_declaration_statement => "method_declaration_statement",
        package => "package",
        package_statement => "package_statement",
        quoted_word_list => "quoted_word_list",
        require_expression => "require_expression",
        role_statement => "role_statement",
        scalar => "scalar",
        string_content => "string_content",
        string_literal => "string_literal",
        subroutine_declaration_statement => "subroutine_declaration_statement",
        use_statement => "use_statement",
        variable_declaration => "variable_declaration",
    }
}

static PERL_KINDS: LazyLock<PerlKinds> = LazyLock::new(|| PerlKinds::from_language(&PERL_LANGUAGE));

const DBI_SQL_METHODS: &[&str] = &[
    "prepare",
    "prepare_cached",
    "do",
    "selectall_arrayref",
    "selectall_hashref",
    "selectrow_array",
    "selectrow_arrayref",
    "selectrow_hashref",
    "selectcol_arrayref",
];

const HTTP_CLIENT_METHODS: &[&str] = &["get", "post", "put", "delete", "patch", "head", "request"];

const HTTP_CLIENT_RECEIVERS: &[&str] = &[
    "$ua",
    "$http",
    "$tiny",
    "$mech",
    "$client",
    "$lwp",
    "HTTP::Tiny",
    "LWP::UserAgent",
];

const ROUTE_METHODS: &[&str] = &[
    "get", "post", "put", "del", "delete", "patch", "options", "any", "under",
];

const PERL_PRAGMAS: &[&str] = &[
    "strict", "warnings", "utf8", "vars", "lib", "feature", "constant", "overload", "integer",
    "bytes", "locale", "open", "subs", "autodie", "mro", "re", "sigtrap", "fields",
];

/// Tree-sitter Perl parser (`.pl`, `.pm`, `.t`).
pub struct PerlParser;

impl LanguageParser for PerlParser {
    fn name(&self) -> &'static str {
        "perl"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["pl", "pm", "t"]
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&PERL_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();
        let is_test = is_test_file_path(ctx.file_path) || ctx.file_path.ends_with(".t");
        let project_name = ctx.project_name.unwrap_or(ctx.file_path);

        let mut walk = PerlWalk {
            k: &PERL_KINDS,
            file_path: ctx.file_path,
            file_id: &file_id,
            project_name,
            src: ctx.source,
            is_test,
            current_pkg: None,
            current_fn: None,
            seen_nodes: FxHashSet::default(),
            seen_edges: FxHashSet::default(),
            seen_imports: FxHashSet::default(),
            seen_calls: FxHashSet::default(),
            dbi_emitted: false,
            query_idx: 0,
            pf: &mut pf,
        };

        walk.visit(tree.root_node(), 0);
        Ok(pf)
    }
}

struct PerlWalk<'a, 'b> {
    k: &'static PerlKinds,
    file_path: &'a str,
    file_id: &'a str,
    project_name: &'a str,
    src: &'a str,
    is_test: bool,
    current_pkg: Option<(String, String)>,
    current_fn: Option<String>,
    seen_nodes: FxHashSet<String>,
    seen_edges: FxHashSet<(String, String, RelationshipKind)>,
    seen_imports: FxHashSet<String>,
    seen_calls: FxHashSet<(String, String)>,
    dbi_emitted: bool,
    query_idx: usize,
    pf: &'b mut ParsedFile,
}

impl<'a, 'b> PerlWalk<'a, 'b> {
    fn add_node_once(&mut self, node: ExtractedNode) -> bool {
        if self.seen_nodes.insert(node.id.clone()) {
            self.pf.add_node(node);
            true
        } else {
            false
        }
    }

    fn add_edge_once(&mut self, from: &str, to: &str, kind: RelationshipKind) {
        let key = (from.to_owned(), to.to_owned(), kind);
        if self.seen_edges.insert(key) {
            self.pf.add_edge(ExtractedEdge::new(from, to, kind));
        }
    }

    fn current_owner(&self) -> &str {
        self.current_fn
            .as_deref()
            .or_else(|| self.current_pkg.as_ref().map(|(id, _)| id.as_str()))
            .unwrap_or(self.file_id)
    }

    fn current_pkg_or_file(&self) -> &str {
        self.current_pkg
            .as_ref()
            .map(|(id, _)| id.as_str())
            .unwrap_or(self.file_id)
    }

    fn visit(&mut self, node: Node<'_>, fn_depth: usize) {
        let k = self.k;
        let kid = node.kind_id();

        if kid == k.package_statement || kid == k.class_statement || kid == k.role_statement {
            self.handle_package(node, fn_depth);
            return;
        }
        if kid == k.use_statement {
            self.handle_use(node);
            return;
        }
        if kid == k.require_expression {
            self.handle_require(node);
            return;
        }
        if kid == k.subroutine_declaration_statement || kid == k.method_declaration_statement {
            self.handle_sub(node, fn_depth);
            return;
        }
        if kid == k.variable_declaration && fn_depth == 0 {
            self.handle_top_level_var(node);
        } else if kid == k.method_call_expression {
            self.handle_method_call(node);
        } else if kid == k.function_call_expression
            || kid == k.ambiguous_function_call_expression
            || kid == k.func1op_call_expression
        {
            self.handle_function_call(node);
        }

        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.visit(child, fn_depth);
        }
    }

    fn handle_package(&mut self, node: Node<'_>, fn_depth: usize) {
        let k = self.k;
        let Some(pkg_node) = first_child_of_kind_id(node, k.package) else {
            return;
        };
        let pkg_name = node_text_trimmed(pkg_node, self.src);
        if pkg_name.is_empty() {
            return;
        }
        let (start, end) = line_range(node);
        let type_id = ids::type_id(self.file_path, pkg_name);
        let kid = node.kind_id();
        let type_kind = if kid == k.class_statement {
            "class"
        } else if kid == k.role_statement {
            "role"
        } else {
            "package"
        };
        let type_node = ExtractedNode::new(&type_id, NodeKind::Type, pkg_name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("perl")
            .with_symbol(pkg_name)
            .with_line_range(start, end)
            .with_prop("type_kind", json!(type_kind))
            .with_prop("is_test", json!(self.is_test));

        if self.add_node_once(type_node) {
            self.add_edge_once(self.file_id, &type_id, RelationshipKind::Contains);
        }

        let prev_pkg = self.current_pkg.replace((type_id, pkg_name.to_owned()));
        if let Some(block) = first_child_of_kind_id(node, k.block) {
            let mut cursor = block.walk();
            for child in block.named_children(&mut cursor) {
                self.visit(child, fn_depth);
            }
            self.current_pkg = prev_pkg;
        }
    }

    fn handle_use(&mut self, node: Node<'_>) {
        let Some(pkg_node) = first_child_of_kind_id(node, self.k.package) else {
            return;
        };
        let module = node_text_trimmed(pkg_node, self.src);
        if module.is_empty() {
            return;
        }
        let (line, _) = line_range(node);

        if module == "base" || module == "parent" {
            let mut bases = Vec::new();
            collect_string_or_qw_tokens(self.k, node, self.src, &mut bases);
            let owner = self.current_pkg_or_file().to_owned();
            for base in bases {
                if !base.starts_with('-') && !base.is_empty() {
                    self.pf.add_unresolved(
                        UnresolvedRef::new(&owner, base, RelationshipKind::InheritsFrom)
                            .with_line(line),
                    );
                }
            }
            return;
        }

        if !PERL_PRAGMAS.contains(&module) && self.seen_imports.insert(module.to_owned()) {
            self.pf.add_unresolved(
                UnresolvedRef::new(self.file_id, module, RelationshipKind::DependsOn)
                    .with_line(line),
            );
        }
    }

    fn handle_require(&mut self, node: Node<'_>) {
        let (line, _) = line_range(node);
        let mut targets = Vec::new();
        if let Some(pkg) = first_child_of_kind_id(node, self.k.package)
            .or_else(|| first_child_of_kind_id(node, self.k.bareword))
        {
            let m = node_text_trimmed(pkg, self.src);
            if !m.is_empty() {
                targets.push(m.to_owned());
            }
        } else {
            collect_string_or_qw_tokens(self.k, node, self.src, &mut targets);
        }
        for target in targets {
            if self.seen_imports.insert(target.clone()) {
                self.pf.add_unresolved(
                    UnresolvedRef::new(self.file_id, target, RelationshipKind::DependsOn)
                        .with_line(line),
                );
            }
        }
    }

    fn handle_top_level_var(&mut self, node: Node<'_>) {
        let text = node_text_trimmed(node, self.src);
        let scope_kw = if text.starts_with("our") {
            "our"
        } else if text.starts_with("my") {
            "my"
        } else {
            return;
        };
        let (start, end) = line_range(node);
        let mut vars = Vec::new();
        collect_declared_vars(self.k, node, self.src, &mut vars);
        let owner = self.current_pkg_or_file().to_owned();
        for var_name in vars {
            let member_id = ids::member_id(self.file_path, &var_name);
            let member = ExtractedNode::new(&member_id, NodeKind::Member, var_name.as_str())
                .with_path(self.file_path)
                .with_file_path(self.file_path)
                .with_language("perl")
                .with_line_range(start, end)
                .with_prop("member_kind", json!("variable"))
                .with_prop("scope", json!(scope_kw));
            if self.add_node_once(member) {
                self.add_edge_once(&owner, &member_id, RelationshipKind::HasMember);
            }
        }
    }

    fn handle_sub(&mut self, node: Node<'_>, fn_depth: usize) {
        let k = self.k;
        let Some(name_node) = first_child_of_kind_id(node, k.bareword) else {
            return;
        };
        let sub_name = node_text_trimmed(name_node, self.src);
        if sub_name.is_empty() {
            return;
        }
        let (start, end) = line_range(node);
        let pkg_info = self.current_pkg.clone();
        let qualified = match &pkg_info {
            Some((_, pkg)) => format!("{pkg}::{sub_name}"),
            None => sub_name.to_owned(),
        };
        let fn_id = ids::function_id_with_line(self.file_path, &qualified, start);
        let fn_node = ExtractedNode::new(&fn_id, NodeKind::Function, sub_name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("perl")
            .with_symbol(&qualified)
            .with_line_range(start, end)
            .with_prop("is_test", json!(self.is_test));

        if self.add_node_once(fn_node) {
            if let Some((pkg_id, _)) = &pkg_info {
                self.add_edge_once(pkg_id, &fn_id, RelationshipKind::HasMethod);
            } else {
                self.add_edge_once(self.file_id, &fn_id, RelationshipKind::Contains);
            }
        }

        // Catalyst attribute routes: `sub list_orders :Path('/api/orders')`
        if let Some(attrlist) = first_child_of_kind_id(node, k.attrlist) {
            let mut cursor = attrlist.walk();
            for attr in attrlist.named_children(&mut cursor) {
                if attr.kind_id() == k.attribute {
                    let attr_name = first_child_of_kind_id(attr, k.attribute_name)
                        .map(|n| node_text_trimmed(n, self.src))
                        .unwrap_or("");
                    if attr_name.eq_ignore_ascii_case("Path") {
                        let raw_val = first_child_of_kind_id(attr, k.attribute_value)
                            .map(|n| node_text_trimmed(n, self.src))
                            .unwrap_or("");
                        let route = raw_val
                            .trim()
                            .trim_matches(|c| c == '(' || c == ')')
                            .trim()
                            .trim_matches(|c| c == '\'' || c == '"');
                        if !route.is_empty() {
                            self.emit_endpoint("REQUEST", route, "catalyst", &fn_id, start);
                        }
                    } else if attr_name.eq_ignore_ascii_case("Local")
                        || attr_name.eq_ignore_ascii_case("Global")
                    {
                        self.emit_endpoint(
                            "REQUEST",
                            &format!("/{sub_name}"),
                            "catalyst",
                            &fn_id,
                            start,
                        );
                    }
                }
            }
        }

        let prev_fn = self.current_fn.replace(fn_id);
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            if child.kind_id() == k.block {
                self.visit(child, fn_depth + 1);
            }
        }
        self.current_fn = prev_fn;
    }

    fn handle_method_call(&mut self, node: Node<'_>) {
        let Some(method_node) = first_child_of_kind_id(node, self.k.method) else {
            return;
        };
        let method_name = node_text_trimmed(method_node, self.src);
        if method_name.is_empty() {
            return;
        }
        let (line, _) = line_range(node);
        let owner = self.current_owner().to_owned();

        let receiver = node
            .named_child(0)
            .map(|n| node_text_trimmed(n, self.src))
            .unwrap_or("");

        let mut str_args = Vec::new();
        if let Some(args_node) = node.child_by_field_name("arguments") {
            collect_string_or_qw_tokens(self.k, args_node, self.src, &mut str_args);
        } else {
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                if child.id() != method_node.id()
                    && Some(child.id()) != node.named_child(0).map(|n| n.id())
                {
                    collect_string_or_qw_tokens(self.k, child, self.src, &mut str_args);
                }
            }
        }

        let lower_method = method_name.to_ascii_lowercase();

        if DBI_SQL_METHODS.contains(&lower_method.as_str())
            && let Some(sql_text) = str_args.first()
            && looks_like_sql(sql_text)
        {
            self.emit_dbi_sql(sql_text, &owner, line);
        }

        if HTTP_CLIENT_METHODS.contains(&lower_method.as_str())
            && HTTP_CLIENT_RECEIVERS
                .iter()
                .any(|r| receiver.eq_ignore_ascii_case(r) || receiver.contains(r))
        {
            if let Some(url) = str_args.first()
                && (url.starts_with("http://") || url.starts_with("https://"))
            {
                emit_external_service_call(
                    self.pf,
                    self.file_path,
                    &owner,
                    url,
                    &lower_method.to_ascii_uppercase(),
                    url,
                    line,
                );
            }
        } else if ROUTE_METHODS.contains(&lower_method.as_str())
            && let Some(route) = str_args.first()
            && route.starts_with('/')
        {
            let verb = normalize_perl_verb(&lower_method);
            self.emit_endpoint(verb, route, "mojolicious", &owner, line);
        }

        if self.seen_calls.insert((owner.clone(), method_name.to_owned())) {
            self.pf.add_unresolved(
                UnresolvedRef::new(&owner, method_name, RelationshipKind::Calls).with_line(line),
            );
        }
    }

    fn handle_function_call(&mut self, node: Node<'_>) {
        let Some(fn_node) = first_child_of_kind_id(node, self.k.function) else {
            return;
        };
        let fn_name = node_text_trimmed(fn_node, self.src);
        let lower = fn_name.to_ascii_lowercase();
        let (line, _) = line_range(node);
        let owner = self.current_owner().to_owned();

        if ROUTE_METHODS.contains(&lower.as_str()) {
            let mut str_args = Vec::new();
            collect_string_or_qw_tokens(self.k, node, self.src, &mut str_args);
            if let Some(route) = str_args.first()
                && route.starts_with('/')
            {
                let verb = normalize_perl_verb(&lower);
                self.emit_endpoint(verb, route, "dancer", &owner, line);
                return;
            }
        }

        if !fn_name.is_empty() && self.seen_calls.insert((owner.clone(), fn_name.to_owned())) {
            self.pf.add_unresolved(
                UnresolvedRef::new(&owner, fn_name, RelationshipKind::Calls).with_line(line),
            );
        }
    }

    fn emit_endpoint(&mut self, verb: &str, raw_route: &str, framework: &str, owner: &str, line: u32) {
        let route = normalize_http_route("", raw_route);
        let ep_id = ids::endpoint_id(self.project_name, verb, &route);
        let ep_name = format!("{verb} {route}");
        let ep_node = ExtractedNode::new(&ep_id, NodeKind::Endpoint, &ep_name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("perl")
            .with_line_range(line, line)
            .with_prop("http_method", json!(verb))
            .with_prop("route", json!(route))
            .with_prop("framework", json!(framework));

        if self.add_node_once(ep_node) {
            self.add_edge_once(owner, &ep_id, RelationshipKind::ExposesEndpoint);
        }
    }

    fn emit_dbi_sql(&mut self, sql_text: &str, owner: &str, line: u32) {
        let db_id = ids::database_id("dbi", "DBI");
        if !self.dbi_emitted {
            self.dbi_emitted = true;
            self.add_node_once(
                ExtractedNode::new(&db_id, NodeKind::Database, "DBI")
                    .with_path(self.file_path)
                    .with_file_path(self.file_path)
                    .with_language("perl")
                    .with_prop("engine", json!("DBI")),
            );
            self.add_edge_once(self.file_id, &db_id, RelationshipKind::UsesDb);
        }

        self.query_idx += 1;
        let q_id = ids::symbol_id(
            self.file_path,
            NodeKind::Query,
            &format!("dbi_query_{}", self.query_idx),
        );
        let q_node = ExtractedNode::new(&q_id, NodeKind::Query, format!("DBI Query #{}", self.query_idx))
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("perl")
            .with_line_range(line, line)
            .with_prop("sql", json!(sql_text));
        if self.add_node_once(q_node) {
            self.add_edge_once(owner, &q_id, RelationshipKind::QueriesDb);
        }

        for op in extract_sql_table_ops(sql_text) {
            let table_id = ids::table_id(&op.table_name);
            self.add_node_once(
                ExtractedNode::new(&table_id, NodeKind::Table, op.table_name.as_str())
                    .with_path(self.file_path)
                    .with_file_path(self.file_path)
                    .with_language("sql"),
            );
            self.add_edge_once(&q_id, &table_id, op.rel_kind);
            self.add_edge_once(owner, &table_id, op.rel_kind);
        }
    }
}

fn normalize_perl_verb(lower: &str) -> &'static str {
    match lower {
        "get" => "GET",
        "post" => "POST",
        "put" => "PUT",
        "del" | "delete" => "DELETE",
        "patch" => "PATCH",
        "options" => "OPTIONS",
        "any" | "under" => "ANY",
        _ => "REQUEST",
    }
}

fn collect_declared_vars(k: &PerlKinds, node: Node<'_>, src: &str, out: &mut Vec<String>) {
    let kid = node.kind_id();
    if kid == k.scalar || kid == k.array || kid == k.hash {
        let v = node_text_trimmed(node, src);
        if !v.is_empty() {
            out.push(v.to_owned());
        }
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if child.kind_id() != k.assignment_expression {
            collect_declared_vars(k, child, src, out);
        }
    }
}

fn collect_string_or_qw_tokens(k: &PerlKinds, node: Node<'_>, src: &str, out: &mut Vec<String>) {
    let kid = node.kind_id();
    if kid == k.string_literal || kid == k.interpolated_string_literal {
        if let Some(content) = first_child_of_kind_id(node, k.string_content) {
            let s = node_text_trimmed(content, src);
            if !s.is_empty() {
                out.push(s.to_owned());
            }
        } else {
            let raw = node_text_trimmed(node, src);
            let trimmed = raw
                .trim_start_matches("qq")
                .trim_start_matches('q')
                .trim()
                .trim_matches(|c| matches!(c, '\'' | '"' | '(' | ')' | '{' | '}' | '[' | ']' | '/'));
            if !trimmed.is_empty() {
                out.push(trimmed.to_owned());
            }
        }
        return;
    }
    if kid == k.quoted_word_list {
        let raw = node_text_trimmed(node, src);
        let inner = raw
            .trim_start_matches("qw")
            .trim()
            .trim_matches(|c| matches!(c, '(' | ')' | '{' | '}' | '[' | ']' | '/' | '<' | '>'));
        for tok in inner.split_whitespace() {
            if !tok.is_empty() {
                out.push(tok.to_owned());
            }
        }
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        collect_string_or_qw_tokens(k, child, src, out);
    }
}

#[cfg(test)]
#[path = "perl_tests.rs"]
mod tests;
