//! Tree-sitter OPA Rego parser (`*.rego`).
//!
//! Extracts `package` policy namespaces, `import` dependencies (`data.*`, `future.keywords`,
//! `rego.v1`), policy rules (`allow`, `deny`, `violation`, `warn`, `default ...`), helper
//! functions, and cross-rule / `data.*` references.

use std::sync::LazyLock;

use ce_parsers_shared::{
    define_node_kinds, extract_file_node, first_child_of_kind_id, ids, is_kind, line_range,
    node_text_trimmed, parse_tree, ExtractedEdge, ExtractedNode, LanguageParser, NodeKind,
    ParseContext, ParseResult, ParsedFile, RelationshipKind, UnresolvedRef,
};
use rustc_hash::FxHashSet;
use serde_json::json;
use tree_sitter::{Language, Node};

static REGO_LANGUAGE: LazyLock<Language> = LazyLock::new(|| arborium_rego::language().into());

define_node_kinds! {
    struct RegoKinds {
        module => "module",
        rule => "rule",
        package => "package",
        import => "import",
        policy => "policy",
        ref_node => "ref",
        rule_head => "rule_head",
        rule_args => "rule_args",
        var => "var",
        expr_call => "expr_call",
        fn_name => "fn_name",
    }
}

static REGO_KINDS: LazyLock<RegoKinds> = LazyLock::new(|| RegoKinds::from_language(&REGO_LANGUAGE));

/// Tree-sitter Open Policy Agent (Rego) policy parser (`*.rego`).
pub struct RegoParser;

impl LanguageParser for RegoParser {
    fn name(&self) -> &'static str {
        "rego"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["rego"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("_test.rego") || ce_parsers_shared::is_generic_test_dir(rel_path)
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&REGO_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();

        let mut walk = RegoWalk {
            file_path: ctx.file_path,
            file_id: &file_id,
            src: ctx.source,
            package_name: None,
            package_id: None,
            seen_nodes: FxHashSet::default(),
            pf: &mut pf,
        };

        walk.visit(tree.root_node());
        Ok(pf)
    }
}

struct RegoWalk<'a, 'b> {
    file_path: &'a str,
    file_id: &'a str,
    src: &'a str,
    package_name: Option<String>,
    package_id: Option<String>,
    seen_nodes: FxHashSet<String>,
    pf: &'b mut ParsedFile,
}

impl<'a, 'b> RegoWalk<'a, 'b> {
    fn add_node_once(&mut self, node: ExtractedNode) -> bool {
        if self.seen_nodes.insert(node.id.clone()) {
            self.pf.add_node(node);
            true
        } else {
            false
        }
    }

    fn visit(&mut self, node: Node<'_>) {
        let k = &*REGO_KINDS;
        if is_kind(node, k.module) {
            self.handle_module(node);
            return;
        } else if is_kind(node, k.rule) {
            self.handle_rule(node);
            return;
        }
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.visit(child);
        }
    }

    fn handle_module(&mut self, node: Node<'_>) {
        // In tree-sitter-rego (`arborium-rego`), `module` has flat named children:
        // `package`, `ref`, `import`, `ref`, (`as`, `var`), `policy` (containing `rule`s).
        let k = &*REGO_KINDS;
        let mut cursor = node.walk();
        let children: Vec<Node<'_>> = node.named_children(&mut cursor).collect();
        let mut i = 0;
        while i < children.len() {
            let child = children[i];
            if is_kind(child, k.package) {
                if let Some(&ref_node) = children.get(i + 1)
                    && is_kind(ref_node, k.ref_node)
                {
                    self.register_package(child, ref_node);
                    i += 2;
                    continue;
                }
            } else if is_kind(child, k.import) {
                if let Some(&ref_node) = children.get(i + 1)
                    && is_kind(ref_node, k.ref_node)
                {
                    self.register_import(ref_node);
                    i += 2;
                    continue;
                }
            } else if is_kind(child, k.policy) || is_kind(child, k.rule) {
                self.visit(child);
            }
            i += 1;
        }
    }

    fn register_package(&mut self, kw_node: Node<'_>, ref_node: Node<'_>) {
        let pkg_name = node_text_trimmed(ref_node, self.src);
        if pkg_name.is_empty() {
            return;
        }
        let (start, _) = line_range(kw_node);
        let (_, end) = line_range(ref_node);
        let pkg_id = ids::symbol_id(self.file_path, NodeKind::Policy, pkg_name);

        let pkg_node = ExtractedNode::new(&pkg_id, NodeKind::Policy, pkg_name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("rego")
            .with_symbol(pkg_name)
            .with_line_range(start, end)
            .with_prop("kind", json!("rego_package"));

        if self.add_node_once(pkg_node) {
            self.pf.add_edge(ExtractedEdge::new(
                self.file_id,
                &pkg_id,
                RelationshipKind::Contains,
            ));
        }
        self.package_name = Some(pkg_name.to_owned());
        self.package_id = Some(pkg_id);
    }

    fn register_import(&mut self, ref_node: Node<'_>) {
        let target = node_text_trimmed(ref_node, self.src);
        if target.is_empty() || target == "rego.v1" || target.starts_with("future.keywords") {
            return;
        }
        let owner = self.package_id.as_deref().unwrap_or(self.file_id);
        self.pf.add_unresolved(UnresolvedRef::new(
            owner,
            target,
            RelationshipKind::DependsOn,
        ));
    }

    fn handle_rule(&mut self, node: Node<'_>) {
        let k = &*REGO_KINDS;
        let Some(head) = first_child_of_kind_id(node, k.rule_head) else {
            return;
        };
        let rule_name = extract_rule_name(head, self.src);
        if rule_name.is_empty() {
            return;
        }

        let has_args = first_child_of_kind_id(head, k.rule_args).is_some();
        let is_default = node_text_trimmed(node, self.src).starts_with("default ");
        let is_test_rule = rule_name.starts_with("test_");

        let qualified = match self.package_name.as_deref() {
            Some(pkg) => format!("{pkg}.{rule_name}"),
            None => rule_name.clone(),
        };
        let (start, end) = line_range(node);

        let (kind, kind_label) = if is_test_rule {
            (NodeKind::Test, "rego_test")
        } else if has_args {
            (NodeKind::Function, "rego_function")
        } else {
            (NodeKind::Policy, "rego_rule")
        };

        let rule_id = ids::symbol_id(self.file_path, kind, &qualified);
        let rule_node = ExtractedNode::new(&rule_id, kind, rule_name.as_str())
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("rego")
            .with_symbol(&qualified)
            .with_line_range(start, end)
            .with_prop("kind", json!(kind_label))
            .with_prop("is_default", json!(is_default));

        if self.add_node_once(rule_node) {
            let owner = self.package_id.as_deref().unwrap_or(self.file_id);
            self.pf.add_edge(ExtractedEdge::new(
                owner,
                &rule_id,
                RelationshipKind::Contains,
            ));
        }

        // Collect function calls and `data.*` references inside the rule body.
        let mut refs = Vec::new();
        collect_rule_calls_and_data_refs(node, self.src, &mut refs);
        for (target, rel_kind) in refs {
            self.pf
                .add_unresolved(UnresolvedRef::new(&rule_id, target, rel_kind));
        }
    }
}

fn extract_rule_name(head: Node<'_>, src: &str) -> String {
    let k = &*REGO_KINDS;
    if let Some(var) = first_child_of_kind_id(head, k.var) {
        return node_text_trimmed(var, src).to_owned();
    }
    if let Some(r) = first_child_of_kind_id(head, k.ref_node) {
        let text = node_text_trimmed(r, src);
        return text.split(['.', '[']).next().unwrap_or("").to_owned();
    }
    String::new()
}

fn collect_rule_calls_and_data_refs(
    node: Node<'_>,
    src: &str,
    out: &mut Vec<(String, RelationshipKind)>,
) {
    let k = &*REGO_KINDS;
    if is_kind(node, k.expr_call) {
        if let Some(fn_name) = first_child_of_kind_id(node, k.fn_name) {
            let name = node_text_trimmed(fn_name, src);
            if !name.is_empty() && !is_rego_builtin(name) {
                out.push((name.to_owned(), RelationshipKind::Calls));
            }
        }
    } else if is_kind(node, k.ref_node) {
        let text = node_text_trimmed(node, src);
        if text.starts_with("data.") {
            let clean = text.split(['[', '(']).next().unwrap_or(text);
            if !clean.is_empty() {
                out.push((clean.to_owned(), RelationshipKind::References));
            }
        }
    }

    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        collect_rule_calls_and_data_refs(child, src, out);
    }
}

fn is_rego_builtin(name: &str) -> bool {
    matches!(
        name,
        "count"
            | "sprintf"
            | "concat"
            | "startswith"
            | "endswith"
            | "contains"
            | "lower"
            | "upper"
            | "trim"
            | "split"
            | "replace"
            | "regex.match"
            | "time.now_ns"
            | "is_string"
            | "is_number"
            | "is_boolean"
            | "is_array"
            | "is_object"
            | "is_set"
            | "to_number"
            | "json.marshal"
            | "json.unmarshal"
            | "base64.decode"
            | "base64.encode"
    )
}
