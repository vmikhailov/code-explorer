//! Tree-sitter Bazel / Starlark parser (`BUILD`, `BUILD.bazel`, `WORKSPACE`, `WORKSPACE.bazel`,
//! `MODULE.bazel`, `*.bzl`, `*.bazel`, `*.star`).
//!
//! Extracts `load()` imports, Starlark `def` functions, Bazel build targets (any rule call
//! carrying a `name = "..."` keyword argument such as `cc_library`, `go_library`, `rust_binary`,
//! `py_test`, `proto_library`, `http_archive`, `bazel_dep`), and `deps`/`srcs`/`data` edges.

use std::sync::LazyLock;

use ce_parsers_shared::{
    define_node_kinds, extract_file_node, ids, is_kind, line_range, node_text_trimmed, parse_tree,
    ExtractedEdge, ExtractedNode, LanguageParser, NodeKind, ParseContext, ParseResult, ParsedFile,
    RelationshipKind, UnresolvedRef,
};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;
use tree_sitter::{Language, Node};

static STARLARK_LANGUAGE: LazyLock<Language> =
    LazyLock::new(|| tree_sitter_starlark::LANGUAGE.into());

define_node_kinds! {
    struct StarlarkKinds {
        function_definition => "function_definition",
        call => "call",
        keyword_argument => "keyword_argument",
        string => "string",
    }
}

static STARLARK_KINDS: LazyLock<StarlarkKinds> =
    LazyLock::new(|| StarlarkKinds::from_language(&STARLARK_LANGUAGE));

/// Tree-sitter Bazel / Starlark build graph parser.
pub struct StarlarkParser;

impl LanguageParser for StarlarkParser {
    fn name(&self) -> &'static str {
        "starlark"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["bzl", "bazel", "star"]
    }

    fn filenames(&self) -> &'static [&'static str] {
        &[
            "BUILD",
            "BUILD.bazel",
            "WORKSPACE",
            "WORKSPACE.bazel",
            "MODULE.bazel",
        ]
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&STARLARK_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();

        let mut walk = StarlarkWalk {
            file_path: ctx.file_path,
            file_id: &file_id,
            src: ctx.source,
            seen_nodes: FxHashSet::default(),
            target_ids: FxHashMap::default(),
            pending_deps: Vec::new(),
            pf: &mut pf,
        };

        walk.visit(tree.root_node());
        walk.wire_local_deps();
        Ok(pf)
    }
}

struct StarlarkWalk<'a, 'b> {
    file_path: &'a str,
    file_id: &'a str,
    src: &'a str,
    seen_nodes: FxHashSet<String>,
    target_ids: FxHashMap<String, String>,
    pending_deps: Vec<(String, String)>,
    pf: &'b mut ParsedFile,
}

impl<'a, 'b> StarlarkWalk<'a, 'b> {
    fn add_node_once(&mut self, node: ExtractedNode) -> bool {
        if self.seen_nodes.insert(node.id.clone()) {
            self.pf.add_node(node);
            true
        } else {
            false
        }
    }

    fn visit(&mut self, node: Node<'_>) {
        let k = &*STARLARK_KINDS;
        if is_kind(node, k.function_definition) {
            self.handle_function(node);
            return;
        } else if is_kind(node, k.call) {
            self.handle_call(node);
            return;
        }
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.visit(child);
        }
    }

    fn handle_function(&mut self, node: Node<'_>) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let fn_name = node_text_trimmed(name_node, self.src);
        if fn_name.is_empty() {
            return;
        }
        let (start, end) = line_range(node);
        let fn_id = ids::function_id(self.file_path, fn_name);
        let fn_node = ExtractedNode::new(&fn_id, NodeKind::Function, fn_name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("starlark")
            .with_symbol(fn_name)
            .with_line_range(start, end)
            .with_prop("kind", json!("starlark_function"));

        if self.add_node_once(fn_node) {
            self.pf.add_edge(ExtractedEdge::new(
                self.file_id,
                &fn_id,
                RelationshipKind::Contains,
            ));
        }
    }

    fn handle_call(&mut self, node: Node<'_>) {
        let Some(fn_node) = node.child_by_field_name("function") else {
            return;
        };
        let callee = node_text_trimmed(fn_node, self.src);
        let Some(args) = node.child_by_field_name("arguments") else {
            return;
        };

        if callee == "load" {
            self.handle_load(args);
            return;
        }

        if callee == "bazel_dep" {
            self.handle_bazel_dep(node, args);
            return;
        }

        // Check for a Bazel rule invocation with `name = "..."`.
        let mut target_name: Option<String> = None;
        let mut deps: Vec<String> = Vec::new();
        let mut srcs: Vec<String> = Vec::new();

        let mut cursor = args.walk();
        for arg in args.named_children(&mut cursor) {
            if is_kind(arg, STARLARK_KINDS.keyword_argument) {
                let Some(key_node) = arg.child_by_field_name("name") else {
                    continue;
                };
                let Some(val_node) = arg.child_by_field_name("value") else {
                    continue;
                };
                let key = node_text_trimmed(key_node, self.src);
                match key {
                    "name" => {
                        if let Some(s) = extract_string_literal(val_node, self.src) {
                            target_name = Some(s);
                        }
                    }
                    "deps" | "runtime_deps" | "exports" | "implementation_deps" | "proc_macro_deps" => {
                        collect_string_literals(val_node, self.src, &mut deps);
                    }
                    "srcs" | "hdrs" | "data" => {
                        collect_string_literals(val_node, self.src, &mut srcs);
                    }
                    _ => {}
                }
            }
        }

        if let Some(name) = target_name {
            let (start, end) = line_range(node);
            let target_id = ids::symbol_id(self.file_path, NodeKind::Module, &name);
            let is_test_rule = callee.ends_with("_test");
            let kind = if is_test_rule {
                NodeKind::TestSuite
            } else {
                NodeKind::Module
            };

            let target_node = ExtractedNode::new(&target_id, kind, name.as_str())
                .with_path(self.file_path)
                .with_file_path(self.file_path)
                .with_language("starlark")
                .with_symbol(name.as_str())
                .with_line_range(start, end)
                .with_prop("rule", json!(callee));

            if self.add_node_once(target_node) {
                self.pf.add_edge(ExtractedEdge::new(
                    self.file_id,
                    &target_id,
                    RelationshipKind::Contains,
                ));
            }
            self.target_ids.insert(name.clone(), target_id.clone());

            for dep in deps {
                self.pending_deps.push((target_id.clone(), dep));
            }
            for src_file in srcs {
                self.pf.add_unresolved(UnresolvedRef::new(
                    &target_id,
                    src_file,
                    RelationshipKind::DependsOn,
                ));
            }
        }
    }

    fn handle_load(&mut self, args: Node<'_>) {
        let mut cursor = args.walk();
        for arg in args.named_children(&mut cursor) {
            if let Some(label) = extract_string_literal(arg, self.src) {
                if !label.is_empty() {
                    self.pf.add_unresolved(UnresolvedRef::new(
                        self.file_id,
                        label,
                        RelationshipKind::DependsOn,
                    ));
                }
                break;
            }
        }
    }

    fn handle_bazel_dep(&mut self, call_node: Node<'_>, args: Node<'_>) {
        let mut dep_name = None;
        let mut version = None;
        let mut cursor = args.walk();
        for arg in args.named_children(&mut cursor) {
            if is_kind(arg, STARLARK_KINDS.keyword_argument) {
                let key = arg
                    .child_by_field_name("name")
                    .map(|n| node_text_trimmed(n, self.src))
                    .unwrap_or("");
                let val = arg
                    .child_by_field_name("value")
                    .and_then(|v| extract_string_literal(v, self.src));
                match key {
                    "name" => dep_name = val,
                    "version" => version = val,
                    _ => {}
                }
            }
        }
        if let Some(name) = dep_name {
            let (start, end) = line_range(call_node);
            let pkg_id = ids::package_id("bazel", &name);
            let mut pkg_node = ExtractedNode::new(&pkg_id, NodeKind::Package, name.as_str())
                .with_path(self.file_path)
                .with_file_path(self.file_path)
                .with_language("starlark")
                .with_line_range(start, end)
                .with_prop("ecosystem", json!("bazel"));
            if let Some(v) = version {
                pkg_node = pkg_node.with_prop("version", json!(v));
            }
            self.add_node_once(pkg_node);
            self.pf.add_edge(ExtractedEdge::new(
                self.file_id,
                &pkg_id,
                RelationshipKind::DependsOn,
            ));
        }
    }

    fn wire_local_deps(&mut self) {
        let items = std::mem::take(&mut self.pending_deps);
        for (from_id, dep_label) in items {
            let local_name = dep_label.strip_prefix(':');
            if let Some(local) = local_name
                && let Some(target_id) = self.target_ids.get(local) {
                    self.pf.add_edge(ExtractedEdge::new(
                        &from_id,
                        target_id,
                        RelationshipKind::DependsOn,
                    ));
                    continue;
                }
            self.pf.add_unresolved(UnresolvedRef::new(
                &from_id,
                dep_label,
                RelationshipKind::DependsOn,
            ));
        }
    }
}

fn extract_string_literal(node: Node<'_>, src: &str) -> Option<String> {
    if is_kind(node, STARLARK_KINDS.string) {
        let raw = node_text_trimmed(node, src);
        let stripped = raw
            .trim_start_matches(['r', 'b', 'f', 'u'])
            .trim_matches('"')
            .trim_matches('\'');
        if !stripped.is_empty() {
            return Some(stripped.to_owned());
        }
    }
    None
}

fn collect_string_literals(node: Node<'_>, src: &str, out: &mut Vec<String>) {
    if let Some(s) = extract_string_literal(node, src) {
        out.push(s);
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        collect_string_literals(child, src, out);
    }
}
