//! Tree-sitter CMake parser (`CMakeLists.txt`, `*.cmake`).
//!
//! Extracts `project()`, build targets (`add_executable`, `add_library`, `add_custom_target`),
//! target link dependencies (`target_link_libraries`), external packages (`find_package`),
//! `add_subdirectory` / `include` edges, and `function` / `macro` definitions.

use std::sync::LazyLock;

use ce_parsers_shared::{
    define_node_kinds, extract_file_node, first_child_of_kind_id, ids, is_kind, line_range,
    node_text_trimmed, parse_tree, ExtractedEdge, ExtractedNode, LanguageParser, NodeKind,
    ParseContext, ParseResult, ParsedFile, RelationshipKind, UnresolvedRef,
};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;
use tree_sitter::{Language, Node};

static CMAKE_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_cmake::LANGUAGE.into());

define_node_kinds! {
    struct CmakeKinds {
        normal_command => "normal_command",
        function_def => "function_def",
        macro_def => "macro_def",
        function_command => "function_command",
        macro_command => "macro_command",
        identifier => "identifier",
        argument_list => "argument_list",
        argument => "argument",
    }
}

static CMAKE_KINDS: LazyLock<CmakeKinds> = LazyLock::new(|| CmakeKinds::from_language(&CMAKE_LANGUAGE));

const LINK_KEYWORDS: &[&str] = &[
    "PUBLIC",
    "PRIVATE",
    "INTERFACE",
    "LINK_PRIVATE",
    "LINK_PUBLIC",
    "LINK_INTERFACE_LIBRARIES",
    "DEBUG",
    "OPTIMIZED",
    "GENERAL",
];

const LIB_KEYWORDS: &[&str] = &[
    "STATIC",
    "SHARED",
    "MODULE",
    "OBJECT",
    "INTERFACE",
    "IMPORTED",
    "ALIAS",
    "GLOBAL",
    "EXCLUDE_FROM_ALL",
];

const EXEC_KEYWORDS: &[&str] = &["WIN32", "MACOSX_BUNDLE", "EXCLUDE_FROM_ALL", "IMPORTED", "ALIAS"];

/// Tree-sitter CMake build graph parser (`CMakeLists.txt`, `*.cmake`).
pub struct CmakeParser;

impl LanguageParser for CmakeParser {
    fn name(&self) -> &'static str {
        "cmake"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["cmake"]
    }

    fn filenames(&self) -> &'static [&'static str] {
        &["CMakeLists.txt"]
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&CMAKE_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();

        let mut state = CmakeWalk {
            file_path: ctx.file_path,
            file_id: &file_id,
            src: ctx.source,
            seen_nodes: FxHashSet::default(),
            target_ids: FxHashMap::default(),
            pending_links: Vec::new(),
            pf: &mut pf,
        };

        state.visit(tree.root_node());
        state.resolve_local_links();
        Ok(pf)
    }
}

struct CmakeWalk<'a, 'b> {
    file_path: &'a str,
    file_id: &'a str,
    src: &'a str,
    seen_nodes: FxHashSet<String>,
    target_ids: FxHashMap<String, String>,
    pending_links: Vec<(String, String)>,
    pf: &'b mut ParsedFile,
}

impl<'a, 'b> CmakeWalk<'a, 'b> {
    fn add_node_once(&mut self, node: ExtractedNode) -> bool {
        if self.seen_nodes.insert(node.id.clone()) {
            self.pf.add_node(node);
            true
        } else {
            false
        }
    }

    fn visit(&mut self, node: Node<'_>) {
        let k = &*CMAKE_KINDS;
        if is_kind(node, k.normal_command) {
            self.handle_normal_command(node);
        } else if is_kind(node, k.function_def) {
            self.handle_fn_or_macro(node, k.function_command, "cmake_function");
        } else if is_kind(node, k.macro_def) {
            self.handle_fn_or_macro(node, k.macro_command, "cmake_macro");
        }
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.visit(child);
        }
    }

    fn handle_fn_or_macro(&mut self, node: Node<'_>, header_kind_id: u16, kind_label: &str) {
        let Some(header) = first_child_of_kind_id(node, header_kind_id) else {
            return;
        };
        let args = collect_command_args(header, self.src);
        let Some(name) = args.first() else {
            return;
        };
        if name.is_empty() {
            return;
        }
        let (start, end) = line_range(node);
        let fn_id = ids::function_id(self.file_path, name);
        let fn_node = ExtractedNode::new(&fn_id, NodeKind::Function, name.as_str())
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("cmake")
            .with_symbol(name.as_str())
            .with_line_range(start, end)
            .with_prop("kind", json!(kind_label));

        if self.add_node_once(fn_node) {
            self.pf.add_edge(ExtractedEdge::new(
                self.file_id,
                &fn_id,
                RelationshipKind::Contains,
            ));
        }
    }

    fn handle_normal_command(&mut self, node: Node<'_>) {
        let Some(ident) = first_child_of_kind_id(node, CMAKE_KINDS.identifier) else {
            return;
        };
        let cmd = node_text_trimmed(ident, self.src).to_ascii_lowercase();
        let args = collect_command_args(node, self.src);
        if args.is_empty() {
            return;
        }
        let (start, end) = line_range(node);

        match cmd.as_str() {
            "project" => {
                let name = &args[0];
                let mod_id = ids::symbol_id(self.file_path, NodeKind::Module, name);
                let mod_node = ExtractedNode::new(&mod_id, NodeKind::Module, name.as_str())
                    .with_path(self.file_path)
                    .with_file_path(self.file_path)
                    .with_language("cmake")
                    .with_symbol(name.as_str())
                    .with_line_range(start, end)
                    .with_prop("kind", json!("cmake_project"));
                if self.add_node_once(mod_node) {
                    self.pf.add_edge(ExtractedEdge::new(
                        self.file_id,
                        &mod_id,
                        RelationshipKind::Contains,
                    ));
                }
            }
            "add_executable" => {
                self.register_target(&args[0], "executable", start, end, &args[1..], EXEC_KEYWORDS);
            }
            "add_library" => {
                self.register_target(&args[0], "library", start, end, &args[1..], LIB_KEYWORDS);
            }
            "add_custom_target" => {
                self.register_target(&args[0], "custom_target", start, end, &[], &[]);
            }
            "target_link_libraries" if args.len() >= 2 => {
                let target = args[0].clone();
                for dep in &args[1..] {
                    if LINK_KEYWORDS.iter().any(|k| k.eq_ignore_ascii_case(dep))
                        || dep.starts_with('$')
                        || dep.starts_with('-')
                    {
                        continue;
                    }
                    self.pending_links.push((target.clone(), dep.clone()));
                }
            }
            "find_package" => {
                let pkg = &args[0];
                let pkg_id = ids::package_id("cmake", pkg);
                let pkg_node = ExtractedNode::new(&pkg_id, NodeKind::Package, pkg.as_str())
                    .with_path(self.file_path)
                    .with_file_path(self.file_path)
                    .with_language("cmake")
                    .with_line_range(start, end)
                    .with_prop("ecosystem", json!("cmake"));
                self.add_node_once(pkg_node);
                self.pf.add_edge(ExtractedEdge::new(
                    self.file_id,
                    &pkg_id,
                    RelationshipKind::DependsOn,
                ));
            }
            "add_subdirectory" | "include" => {
                let target = &args[0];
                if !target.is_empty() && !target.starts_with('$') {
                    self.pf.add_unresolved(UnresolvedRef::new(
                        self.file_id,
                        target.as_str(),
                        RelationshipKind::DependsOn,
                    ));
                }
            }
            _ => {}
        }
    }

    fn register_target(
        &mut self,
        name: &str,
        target_kind: &str,
        start: u32,
        end: u32,
        rest_args: &[String],
        skip_keywords: &[&str],
    ) {
        if name.is_empty() || name.starts_with('$') {
            return;
        }
        let target_id = ids::symbol_id(self.file_path, NodeKind::Module, name);
        let node = ExtractedNode::new(&target_id, NodeKind::Module, name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("cmake")
            .with_symbol(name)
            .with_line_range(start, end)
            .with_prop("kind", json!(target_kind));

        if self.add_node_once(node) {
            self.pf.add_edge(ExtractedEdge::new(
                self.file_id,
                &target_id,
                RelationshipKind::Contains,
            ));
        }
        self.target_ids.insert(name.to_owned(), target_id.clone());

        for arg in rest_args {
            if skip_keywords.iter().any(|k| k.eq_ignore_ascii_case(arg))
                || arg.starts_with('$')
                || arg.starts_with('-')
            {
                continue;
            }
            if looks_like_source_file(arg) {
                self.pf.add_unresolved(UnresolvedRef::new(
                    &target_id,
                    arg.as_str(),
                    RelationshipKind::DependsOn,
                ));
            }
        }
    }

    fn resolve_local_links(&mut self) {
        let links = std::mem::take(&mut self.pending_links);
        for (target, dep) in links {
            let from_id = self
                .target_ids
                .get(&target)
                .cloned()
                .unwrap_or_else(|| self.file_id.to_owned());
            if let Some(local_dep_id) = self.target_ids.get(&dep) {
                self.pf.add_edge(ExtractedEdge::new(
                    &from_id,
                    local_dep_id,
                    RelationshipKind::DependsOn,
                ));
            } else {
                self.pf.add_unresolved(UnresolvedRef::new(
                    &from_id,
                    dep,
                    RelationshipKind::DependsOn,
                ));
            }
        }
    }
}

fn collect_command_args(node: Node<'_>, src: &str) -> Vec<String> {
    let k = &*CMAKE_KINDS;
    let mut out = Vec::new();
    let Some(arg_list) = first_child_of_kind_id(node, k.argument_list) else {
        return out;
    };
    let mut cursor = arg_list.walk();
    for child in arg_list.named_children(&mut cursor) {
        if is_kind(child, k.argument) {
            let raw = node_text_trimmed(child, src);
            let cleaned = raw.trim_matches('"').trim_matches('\'');
            if !cleaned.is_empty() {
                out.push(cleaned.to_owned());
            }
        }
    }
    out
}

fn looks_like_source_file(arg: &str) -> bool {
    matches!(
        arg.rsplit('.').next().map(str::to_ascii_lowercase).as_deref(),
        Some("c" | "cc" | "cpp" | "cxx" | "h" | "hh" | "hpp" | "hxx" | "m" | "mm" | "s" | "asm" | "cu" | "proto")
    )
}
