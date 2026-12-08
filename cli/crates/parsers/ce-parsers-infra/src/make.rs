//! Tree-sitter Makefile parser (`Makefile`, `GNUmakefile`, `*.mk`, `*.mak`).
//!
//! Extracts build targets (including `.PHONY` annotation), target prerequisite dependency edges,
//! variable assignments, and `include` directives.

use std::sync::LazyLock;

use ce_parsers_shared::{
    define_node_kinds, extract_file_node, first_child_of_kind_id, ids, is_kind, line_range,
    node_text_trimmed, parse_tree, ExtractedEdge, ExtractedNode, LanguageParser, NodeKind,
    ParseContext, ParseResult, ParsedFile, RelationshipKind, UnresolvedRef,
};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;
use tree_sitter::{Language, Node};

static MAKE_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_make::LANGUAGE.into());

define_node_kinds! {
    struct MakeKinds {
        rule => "rule",
        variable_assignment => "variable_assignment",
        shell_assignment => "shell_assignment",
        include_directive => "include_directive",
        list => "list",
        targets => "targets",
        normal => "normal",
        prerequisites => "prerequisites",
    }
}

static MAKE_KINDS: LazyLock<MakeKinds> = LazyLock::new(|| MakeKinds::from_language(&MAKE_LANGUAGE));

/// Tree-sitter Makefile build graph parser (`Makefile`, `GNUmakefile`, `*.mk`, `*.mak`).
pub struct MakeParser;

impl LanguageParser for MakeParser {
    fn name(&self) -> &'static str {
        "make"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["mk", "mak"]
    }

    fn filenames(&self) -> &'static [&'static str] {
        &["Makefile", "GNUmakefile", "makefile"]
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&MAKE_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();

        let mut walk = MakeWalk {
            file_path: ctx.file_path,
            file_id: &file_id,
            src: ctx.source,
            seen_nodes: FxHashSet::default(),
            phony_targets: FxHashSet::default(),
            target_ids: FxHashMap::default(),
            pending_prereqs: Vec::new(),
            pf: &mut pf,
        };

        // First pass: collect `.PHONY` targets so emitted rules carry `is_phony: true`.
        walk.collect_phony(tree.root_node());
        walk.visit(tree.root_node());
        walk.wire_prerequisites();
        Ok(pf)
    }
}

struct MakeWalk<'a, 'b> {
    file_path: &'a str,
    file_id: &'a str,
    src: &'a str,
    seen_nodes: FxHashSet<String>,
    phony_targets: FxHashSet<String>,
    target_ids: FxHashMap<String, String>,
    pending_prereqs: Vec<(String, String)>,
    pf: &'b mut ParsedFile,
}

impl<'a, 'b> MakeWalk<'a, 'b> {
    fn add_node_once(&mut self, node: ExtractedNode) -> bool {
        if self.seen_nodes.insert(node.id.clone()) {
            self.pf.add_node(node);
            true
        } else {
            false
        }
    }

    fn collect_phony(&mut self, node: Node<'_>) {
        if is_kind(node, MAKE_KINDS.rule) {
            let targets = extract_rule_targets(node, self.src);
            if targets.iter().any(|t| t == ".PHONY") {
                for p in extract_rule_prereqs(node, self.src) {
                    self.phony_targets.insert(p);
                }
            }
        }
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.collect_phony(child);
        }
    }

    fn visit(&mut self, node: Node<'_>) {
        let k = &*MAKE_KINDS;
        if is_kind(node, k.rule) {
            self.handle_rule(node);
        } else if is_kind(node, k.variable_assignment) || is_kind(node, k.shell_assignment) {
            self.handle_variable(node);
        } else if is_kind(node, k.include_directive) {
            self.handle_include(node);
        }
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.visit(child);
        }
    }

    fn handle_rule(&mut self, node: Node<'_>) {
        let targets = extract_rule_targets(node, self.src);
        let prereqs = extract_rule_prereqs(node, self.src);
        let (start, end) = line_range(node);

        for target in targets {
            if target.is_empty() || target.starts_with('.') {
                continue;
            }
            let fn_id = ids::function_id(self.file_path, &target);
            let is_phony = self.phony_targets.contains(&target);
            let fn_node = ExtractedNode::new(&fn_id, NodeKind::Function, target.as_str())
                .with_path(self.file_path)
                .with_file_path(self.file_path)
                .with_language("make")
                .with_symbol(target.as_str())
                .with_line_range(start, end)
                .with_prop("kind", json!("make_target"))
                .with_prop("is_phony", json!(is_phony));

            if self.add_node_once(fn_node) {
                self.pf.add_edge(ExtractedEdge::new(
                    self.file_id,
                    &fn_id,
                    RelationshipKind::Contains,
                ));
            }
            self.target_ids.insert(target.clone(), fn_id.clone());

            for p in &prereqs {
                if !p.is_empty() && !p.starts_with('$') {
                    self.pending_prereqs.push((fn_id.clone(), p.clone()));
                }
            }
        }
    }

    fn handle_variable(&mut self, node: Node<'_>) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let var_name = node_text_trimmed(name_node, self.src);
        if var_name.is_empty() {
            return;
        }
        let (start, end) = line_range(node);
        let member_id = ids::member_id(self.file_path, var_name);
        let member_node = ExtractedNode::new(&member_id, NodeKind::Member, var_name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("make")
            .with_symbol(var_name)
            .with_line_range(start, end)
            .with_prop("kind", json!("make_variable"));

        if self.add_node_once(member_node) {
            self.pf.add_edge(ExtractedEdge::new(
                self.file_id,
                &member_id,
                RelationshipKind::Contains,
            ));
        }
    }

    fn handle_include(&mut self, node: Node<'_>) {
        if let Some(list) = first_child_of_kind_id(node, MAKE_KINDS.list) {
            let text = node_text_trimmed(list, self.src);
            for path in text.split_whitespace() {
                if !path.is_empty() && !path.starts_with('$') {
                    self.pf.add_unresolved(UnresolvedRef::new(
                        self.file_id,
                        path,
                        RelationshipKind::DependsOn,
                    ));
                }
            }
        }
    }

    fn wire_prerequisites(&mut self) {
        let items = std::mem::take(&mut self.pending_prereqs);
        for (from_id, prereq) in items {
            if let Some(local_id) = self.target_ids.get(&prereq) {
                self.pf.add_edge(ExtractedEdge::new(
                    &from_id,
                    local_id,
                    RelationshipKind::DependsOn,
                ));
            } else {
                self.pf.add_unresolved(UnresolvedRef::new(
                    &from_id,
                    prereq,
                    RelationshipKind::DependsOn,
                ));
            }
        }
    }
}

fn extract_rule_targets(rule: Node<'_>, src: &str) -> Vec<String> {
    let Some(targets_node) = first_child_of_kind_id(rule, MAKE_KINDS.targets) else {
        return Vec::new();
    };
    node_text_trimmed(targets_node, src)
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

fn extract_rule_prereqs(rule: Node<'_>, src: &str) -> Vec<String> {
    let k = &*MAKE_KINDS;
    let Some(normal) = first_child_of_kind_id(rule, k.normal)
        .or_else(|| first_child_of_kind_id(rule, k.prerequisites))
    else {
        return Vec::new();
    };
    node_text_trimmed(normal, src)
        .split_whitespace()
        .filter(|s| *s != "|")
        .map(str::to_owned)
        .collect()
}
