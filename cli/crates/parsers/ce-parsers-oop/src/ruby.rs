//! Tree-sitter Ruby parser (`.rb`, `.rake`, `Rakefile`) powered by `tree-sitter-ruby`.
//!
//! Uses pre-resolved `u16` `kind_id()` tables (`define_node_kinds!`, `SIG-RS-C-001`) to extract
//! `module`/`class` types (with `< SuperClass` inheritance and `include`/`extend` mixins),
//! `def` / `self.def` methods, `require`/`require_relative` dependencies, Rails routes (`get`,
//! `post`, `put`, `patch`, `delete`, `resources`, `resource` -> `Endpoint`), ActiveRecord
//! models (`ApplicationRecord` / `ActiveRecord::Base` / `self.table_name` -> `Table`),
//! Sidekiq jobs (`Sidekiq::Worker` / `Sidekiq::Job` -> `Job`), and method calls.

use std::sync::LazyLock;

use ce_parsers_shared::{
    define_node_kinds, emit_external_service_call, extract_file_node, first_child_of_kind_id, ids,
    is_test_file_path, line_range, node_text_trimmed, normalize_http_route, parse_tree,
    ExtractedEdge, ExtractedNode, LanguageParser, NodeKind, ParseContext, ParseResult, ParsedFile,
    RelationshipKind, UnresolvedRef,
};
use rustc_hash::FxHashSet;
use serde_json::json;
use tree_sitter::{Language, Node};

static RUBY_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_ruby::LANGUAGE.into());

define_node_kinds! {
    struct RubyKinds {
        argument_list => "argument_list",
        body_statement => "body_statement",
        call => "call",
        class => "class",
        constant => "constant",
        identifier => "identifier",
        method => "method",
        module => "module",
        simple_symbol => "simple_symbol",
        singleton_method => "singleton_method",
        string => "string",
        string_content => "string_content",
        superclass => "superclass",
    }
}

static RUBY_KINDS: LazyLock<RubyKinds> = LazyLock::new(|| RubyKinds::from_language(&RUBY_LANGUAGE));

const RAILS_HTTP_VERBS: &[&str] = &["get", "post", "put", "patch", "delete", "match"];
const HTTP_CLIENT_METHODS: &[&str] = &["get", "post", "put", "patch", "delete", "head"];

/// Tree-sitter Ruby parser (`.rb`, `.rake`, `Rakefile`).
pub struct RubyParser;

impl LanguageParser for RubyParser {
    fn name(&self) -> &'static str {
        "ruby"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["rb", "rake"]
    }

    fn filenames(&self) -> &'static [&'static str] {
        &["Rakefile"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("_spec.rb")
            || lower.ends_with("_test.rb")
            || lower.starts_with("spec/")
            || lower.contains("/spec/")
            || is_test_file_path(rel_path)
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&RUBY_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();
        let is_test = self.is_test_file(ctx.file_path);
        let project_name = ctx.project_name.unwrap_or(ctx.file_path);

        let mut walk = RubyWalk {
            k: &RUBY_KINDS,
            file_path: ctx.file_path,
            file_id: &file_id,
            project_name,
            src: ctx.source,
            is_test,
            type_stack: Vec::new(),
            current_fn: None,
            seen_nodes: FxHashSet::default(),
            seen_edges: FxHashSet::default(),
            seen_requires: FxHashSet::default(),
            seen_calls: FxHashSet::default(),
            pf: &mut pf,
        };

        walk.visit(tree.root_node());
        Ok(pf)
    }
}

struct RubyWalk<'a, 'b> {
    k: &'static RubyKinds,
    file_path: &'a str,
    file_id: &'a str,
    project_name: &'a str,
    src: &'a str,
    is_test: bool,
    type_stack: Vec<(String, String)>, // (type_id, qualified_name)
    current_fn: Option<String>,
    seen_nodes: FxHashSet<String>,
    seen_edges: FxHashSet<(String, String, RelationshipKind)>,
    seen_requires: FxHashSet<String>,
    seen_calls: FxHashSet<(String, String)>,
    pf: &'b mut ParsedFile,
}

impl<'a, 'b> RubyWalk<'a, 'b> {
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

    fn qualify(&self, name: &str) -> String {
        if let Some((_, parent_q)) = self.type_stack.last() {
            format!("{parent_q}::{name}")
        } else {
            name.to_owned()
        }
    }

    fn current_owner(&self) -> String {
        self.current_fn
            .clone()
            .or_else(|| self.type_stack.last().map(|(id, _)| id.clone()))
            .unwrap_or_else(|| self.file_id.to_owned())
    }

    fn visit(&mut self, node: Node<'_>) {
        let k = self.k;
        let kid = node.kind_id();

        if kid == k.module || kid == k.class {
            self.handle_module_or_class(node);
            return;
        }
        if kid == k.method || kid == k.singleton_method {
            self.handle_method(node);
            return;
        }
        if kid == k.call {
            self.handle_call(node);
        } else if kid == k.identifier
            && self.current_fn.is_some()
            && node.parent().is_some_and(|p| p.kind_id() == k.body_statement)
        {
            let name = node_text_trimmed(node, self.src);
            if !name.is_empty() {
                let owner = self.current_owner();
                if self.seen_calls.insert((owner.clone(), name.to_owned())) {
                    let (line, _) = line_range(node);
                    self.pf.add_unresolved(
                        UnresolvedRef::new(&owner, name, RelationshipKind::Calls).with_line(line),
                    );
                }
            }
        }

        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.visit(child);
        }
    }

    fn handle_module_or_class(&mut self, node: Node<'_>) {
        let k = self.k;
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let raw_name = node_text_trimmed(name_node, self.src);
        if raw_name.is_empty() {
            return;
        }
        let short_name = raw_name.rsplit("::").next().unwrap_or(raw_name);
        let qualified = self.qualify(raw_name);
        let (start, end) = line_range(node);
        let type_id = ids::type_id(self.file_path, &qualified);
        let is_class = node.kind_id() == k.class;

        let tnode = ExtractedNode::new(&type_id, NodeKind::Type, short_name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("ruby")
            .with_symbol(&qualified)
            .with_line_range(start, end)
            .with_prop("type_kind", json!(if is_class { "class" } else { "module" }))
            .with_prop("is_test", json!(self.is_test));

        if self.add_node_once(tnode) {
            let owner = self
                .type_stack
                .last()
                .map(|(id, _)| id.as_str())
                .unwrap_or(self.file_id)
                .to_owned();
            self.add_edge_once(&owner, &type_id, RelationshipKind::Contains);
        }

        // Superclass `< ApplicationRecord` / `< ActiveRecord::Base` / `< ApplicationJob`
        if let Some(sup_node) = node
            .child_by_field_name("superclass")
            .or_else(|| first_child_of_kind_id(node, k.superclass))
        {
            let sup_text = node_text_trimmed(sup_node, self.src)
                .trim_start_matches('<')
                .trim();
            if !sup_text.is_empty() {
                self.pf.add_unresolved(
                    UnresolvedRef::new(&type_id, sup_text, RelationshipKind::InheritsFrom)
                        .with_line(start),
                );
                // ActiveRecord model -> infer snake_case plural Table
                if sup_text.ends_with("ApplicationRecord")
                    || sup_text.ends_with("ActiveRecord::Base")
                {
                    let table_name = ruby_model_to_table(short_name);
                    let table_id = ids::table_id(&table_name);
                    self.add_node_once(
                        ExtractedNode::new(&table_id, NodeKind::Table, table_name.as_str())
                            .with_path(self.file_path)
                            .with_file_path(self.file_path)
                            .with_language("sql")
                            .with_prop("source", json!("activerecord")),
                    );
                    self.add_edge_once(&type_id, &table_id, RelationshipKind::PersistedIn);
                } else if sup_text.ends_with("ApplicationJob")
                    || sup_text.ends_with("ActiveJob::Base")
                {
                    self.emit_job(short_name, &type_id, "activejob", start);
                }
            }
        }

        self.type_stack.push((type_id, qualified));
        if let Some(body) = node.child_by_field_name("body") {
            self.visit(body);
        }
        self.type_stack.pop();
    }

    fn handle_method(&mut self, node: Node<'_>) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let method_name = node_text_trimmed(name_node, self.src);
        if method_name.is_empty() {
            return;
        }
        let qualified = self.qualify(method_name);
        let (start, end) = line_range(node);
        let fn_id = ids::function_id_with_line(self.file_path, &qualified, start);
        let fn_node = ExtractedNode::new(&fn_id, NodeKind::Function, method_name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("ruby")
            .with_symbol(&qualified)
            .with_line_range(start, end)
            .with_prop("is_test", json!(self.is_test));

        if self.add_node_once(fn_node) {
            if let Some((type_id, _)) = self.type_stack.last() {
                let owner = type_id.clone();
                self.add_edge_once(&owner, &fn_id, RelationshipKind::HasMethod);
            } else {
                self.add_edge_once(self.file_id, &fn_id, RelationshipKind::Contains);
            }
        }

        let prev = self.current_fn.replace(fn_id);
        if let Some(body) = node.child_by_field_name("body") {
            self.visit(body);
        }
        self.current_fn = prev;
    }

    fn handle_call(&mut self, node: Node<'_>) {
        let k = self.k;
        let Some(method_node) = node.child_by_field_name("method") else {
            return;
        };
        let method_name = node_text_trimmed(method_node, self.src);
        if method_name.is_empty() {
            return;
        }
        let (line, _) = line_range(node);
        let owner = self.current_owner();
        let receiver = node
            .child_by_field_name("receiver")
            .map(|n| node_text_trimmed(n, self.src))
            .unwrap_or("");
        let args_node = node
            .child_by_field_name("arguments")
            .or_else(|| first_child_of_kind_id(node, k.argument_list));
        let first_str = args_node.and_then(|a| extract_first_ruby_string_or_sym(k, a, self.src));

        // 1. `require` / `require_relative`
        if receiver.is_empty() && (method_name == "require" || method_name == "require_relative") {
            if let Some(target) = first_str
                && self.seen_requires.insert(target.clone())
            {
                self.pf.add_unresolved(
                    UnresolvedRef::new(self.file_id, target, RelationshipKind::DependsOn)
                        .with_line(line),
                );
            }
            return;
        }

        // 2. Mixins (`include Sidekiq::Worker`, `include Foo`, `extend Bar`)
        if receiver.is_empty() && (method_name == "include" || method_name == "extend") {
            if let Some(args) = args_node {
                let mixin = node_text_trimmed(args, self.src).trim();
                if !mixin.is_empty() {
                    let target_owner = self
                        .type_stack
                        .last()
                        .map(|(id, _)| id.clone())
                        .unwrap_or_else(|| owner.clone());
                    self.pf.add_unresolved(
                        UnresolvedRef::new(&target_owner, mixin, RelationshipKind::InheritsFrom)
                            .with_line(line),
                    );
                    if mixin.contains("Sidekiq::Worker") || mixin.contains("Sidekiq::Job") {
                        let job_name = self
                            .type_stack
                            .last()
                            .map(|(_, q)| q.as_str())
                            .unwrap_or("SidekiqJob")
                            .to_owned();
                        self.emit_job(&job_name, &target_owner, "sidekiq", line);
                    }
                }
            }
            return;
        }

        // 3. Rails routes (`get '/users'`, `post '/orders'`, `resources :invoices`)
        if receiver.is_empty() && RAILS_HTTP_VERBS.contains(&method_name) {
            if let Some(route) = first_str.as_deref()
                && (route.starts_with('/') || self.file_path.ends_with("routes.rb"))
            {
                let verb = if method_name == "match" {
                    "ANY"
                } else {
                    match method_name {
                        "post" => "POST",
                        "put" => "PUT",
                        "patch" => "PATCH",
                        "delete" => "DELETE",
                        _ => "GET",
                    }
                };
                self.emit_endpoint(verb, route, "rails", &owner, line);
                return;
            }
        } else if receiver.is_empty()
            && (method_name == "resources" || method_name == "resource")
            && let Some(res_name) = first_str.as_deref()
        {
            self.emit_endpoint("ANY", &format!("/{res_name}"), "rails", &owner, line);
            return;
        }

        // 4. Outbound HTTP client calls (`Faraday.get('https://...')`, `HTTParty.post(...)`)
        if HTTP_CLIENT_METHODS.contains(&method_name)
            && !receiver.is_empty()
            && let Some(url) = first_str.as_deref()
            && (url.starts_with("http://") || url.starts_with("https://"))
        {
            emit_external_service_call(
                self.pf,
                self.file_path,
                &owner,
                url,
                &method_name.to_ascii_uppercase(),
                url,
                line,
            );
        }

        // 5. Generic method call
        if self.seen_calls.insert((owner.clone(), method_name.to_owned())) {
            self.pf.add_unresolved(
                UnresolvedRef::new(&owner, method_name, RelationshipKind::Calls).with_line(line),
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
            .with_language("ruby")
            .with_line_range(line, line)
            .with_prop("http_method", json!(verb))
            .with_prop("route", json!(route))
            .with_prop("framework", json!(framework));

        if self.add_node_once(ep_node) {
            self.add_edge_once(owner, &ep_id, RelationshipKind::ExposesEndpoint);
        }
    }

    fn emit_job(&mut self, name: &str, owner: &str, provider: &str, line: u32) {
        let job_id = ids::symbol_id(self.file_path, NodeKind::Job, name);
        let job_node = ExtractedNode::new(&job_id, NodeKind::Job, name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("ruby")
            .with_line_range(line, line)
            .with_prop("provider", json!(provider));
        if self.add_node_once(job_node) {
            self.add_edge_once(owner, &job_id, RelationshipKind::Implements);
        }
    }
}

fn extract_first_ruby_string_or_sym(k: &RubyKinds, node: Node<'_>, src: &str) -> Option<String> {
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        let kid = child.kind_id();
        if kid == k.string {
            if let Some(sc) = first_child_of_kind_id(child, k.string_content) {
                let s = node_text_trimmed(sc, src);
                if !s.is_empty() {
                    return Some(s.to_owned());
                }
            }
            let raw = node_text_trimmed(child, src).trim_matches(|c| c == '"' || c == '\'');
            if !raw.is_empty() {
                return Some(raw.to_owned());
            }
        } else if kid == k.simple_symbol {
            let s = node_text_trimmed(child, src).trim_start_matches(':');
            if !s.is_empty() {
                return Some(s.to_owned());
            }
        }
    }
    None
}

fn ruby_model_to_table(pascal: &str) -> String {
    let mut snake = String::with_capacity(pascal.len() + 4);
    for (i, ch) in pascal.chars().enumerate() {
        if ch.is_uppercase() {
            if i > 0 {
                snake.push('_');
            }
            for lc in ch.to_lowercase() {
                snake.push(lc);
            }
        } else {
            snake.push(ch);
        }
    }
    if snake.ends_with('s') {
        snake
    } else if let Some(stem) = snake.strip_suffix('y') {
        format!("{stem}ies")
    } else {
        format!("{snake}s")
    }
}
