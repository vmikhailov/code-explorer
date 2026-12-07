//! Tree-sitter Nix parser (`*.nix`, `flake.nix`, `default.nix`, `shell.nix`).
//!
//! Extracts Flake inputs (`inputs.<name>.url`), Flake/module outputs (`packages`, `devShells`,
//! `nixosConfigurations`, `apps`, `overlays`, `checks`), NixOS `imports = [ ... ]`, `import ./path`,
//! `callPackage ./path`, and derivation/function bindings.

use std::sync::LazyLock;

use ce_parsers_shared::{
    define_node_kinds, extract_file_node, ids, is_kind, line_range, node_text_trimmed, parse_tree,
    ExtractedEdge, ExtractedNode, LanguageParser, NodeKind, ParseContext, ParseResult, ParsedFile,
    RelationshipKind, UnresolvedRef,
};
use rustc_hash::FxHashSet;
use serde_json::json;
use tree_sitter::{Language, Node};

static NIX_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_nix::LANGUAGE.into());

define_node_kinds! {
    struct NixKinds {
        binding => "binding",
        apply_expression => "apply_expression",
        list_expression => "list_expression",
        attrset_expression => "attrset_expression",
        rec_attrset_expression => "rec_attrset_expression",
        let_attrset_expression => "let_attrset_expression",
        function_expression => "function_expression",
        path_expression => "path_expression",
        hpath_expression => "hpath_expression",
        spath_expression => "spath_expression",
        string_expression => "string_expression",
    }
}

static NIX_KINDS: LazyLock<NixKinds> = LazyLock::new(|| NixKinds::from_language(&NIX_LANGUAGE));

const DERIVATION_BUILDERS: &[&str] = &[
    "mkDerivation",
    "buildRustPackage",
    "buildGoModule",
    "buildPythonPackage",
    "buildPythonApplication",
    "buildNpmPackage",
    "mkShell",
    "buildImage",
    "buildLayeredImage",
    "nixosSystem",
    "homeManagerConfiguration",
];

/// Tree-sitter Nix expression & Flake parser (`*.nix`).
pub struct NixParser;

impl LanguageParser for NixParser {
    fn name(&self) -> &'static str {
        "nix"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["nix"]
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&NIX_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();

        let mut walk = NixWalk {
            file_path: ctx.file_path,
            file_id: &file_id,
            src: ctx.source,
            seen_nodes: FxHashSet::default(),
            pf: &mut pf,
        };

        walk.visit(tree.root_node(), None);
        Ok(pf)
    }
}

struct NixWalk<'a, 'b> {
    file_path: &'a str,
    file_id: &'a str,
    src: &'a str,
    seen_nodes: FxHashSet<String>,
    pf: &'b mut ParsedFile,
}

impl<'a, 'b> NixWalk<'a, 'b> {
    fn add_node_once(&mut self, node: ExtractedNode) -> bool {
        if self.seen_nodes.insert(node.id.clone()) {
            self.pf.add_node(node);
            true
        } else {
            false
        }
    }

    fn visit(&mut self, node: Node<'_>, scope_prefix: Option<&str>) {
        let k = &*NIX_KINDS;
        if is_kind(node, k.binding) {
            self.handle_binding(node, scope_prefix);
            return;
        } else if is_kind(node, k.apply_expression) {
            self.handle_apply(node);
        }

        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.visit(child, scope_prefix);
        }
    }

    fn handle_binding(&mut self, node: Node<'_>, scope_prefix: Option<&str>) {
        let Some(attrpath) = node.child_by_field_name("attrpath") else {
            return;
        };
        let Some(expr) = node.child_by_field_name("expression") else {
            return;
        };

        let raw_attr = node_text_trimmed(attrpath, self.src);
        if raw_attr.is_empty() {
            return;
        }
        let full_attr = match scope_prefix {
            Some(prefix) if !prefix.is_empty() => format!("{prefix}.{raw_attr}"),
            _ => raw_attr.to_owned(),
        };
        let (start, end) = line_range(node);

        // 1. Flake input: `inputs.<name>.url = "..."` or inside `inputs = { <name>.url = "..."; }`
        if let Some(rest) = full_attr.strip_prefix("inputs.") {
            let input_name = rest.split('.').next().unwrap_or("");
            if !input_name.is_empty() {
                let pkg_id = ids::package_id("nix", input_name);
                let mut pkg_node = ExtractedNode::new(&pkg_id, NodeKind::Package, input_name)
                    .with_path(self.file_path)
                    .with_file_path(self.file_path)
                    .with_language("nix")
                    .with_line_range(start, end)
                    .with_prop("ecosystem", json!("nix"))
                    .with_prop("kind", json!("flake_input"));
                if rest.ends_with(".url")
                    && let Some(url) = extract_string(expr, self.src) {
                        pkg_node = pkg_node.with_prop("url", json!(url));
                    }
                if self.add_node_once(pkg_node) {
                    self.pf.add_edge(ExtractedEdge::new(
                        self.file_id,
                        &pkg_id,
                        RelationshipKind::DependsOn,
                    ));
                }
            }
            return;
        }

        let k = &*NIX_KINDS;
        // 2. NixOS module `imports = [ ./a.nix ./b.nix ];`
        if raw_attr == "imports" && is_kind(expr, k.list_expression) {
            let mut paths = Vec::new();
            collect_paths(expr, self.src, &mut paths);
            for p in paths {
                self.pf.add_unresolved(UnresolvedRef::new(
                    self.file_id,
                    p,
                    RelationshipKind::DependsOn,
                ));
            }
            return;
        }

        // 3. Nested attrsets (`inputs`, `packages`, `devShells`, `nixosConfigurations`, `apps`, `overlays`)
        if (is_kind(expr, k.attrset_expression)
            || is_kind(expr, k.rec_attrset_expression)
            || is_kind(expr, k.let_attrset_expression))
            && (raw_attr == "inputs"
                || matches!(
                    raw_attr,
                    "packages" | "devShells" | "nixosConfigurations" | "apps" | "overlays" | "checks"
                ))
        {
            let mut cursor = expr.walk();
            for child in expr.named_children(&mut cursor) {
                self.visit(child, Some(&full_attr));
            }
            return;
        }

        // 4. Function or top-level/output binding
        let is_fn = is_kind(expr, k.function_expression);
        let is_output_leaf = is_nix_output_path(&full_attr)
            || scope_prefix.is_some_and(is_nix_output_path);

        if is_fn || is_output_leaf || scope_prefix.is_none() {
            let (kind, kind_label) = if is_output_leaf {
                (NodeKind::Module, "nix_output")
            } else if is_fn {
                (NodeKind::Function, "nix_function")
            } else {
                (NodeKind::Member, "nix_binding")
            };

            let display_name = if is_output_leaf {
                raw_attr.rsplit('.').next().unwrap_or(raw_attr)
            } else {
                raw_attr
            };
            let node_id = ids::symbol_id(self.file_path, kind, &full_attr);
            let extracted = ExtractedNode::new(&node_id, kind, display_name)
                .with_path(self.file_path)
                .with_file_path(self.file_path)
                .with_language("nix")
                .with_symbol(&full_attr)
                .with_line_range(start, end)
                .with_prop("kind", json!(kind_label));

            if self.add_node_once(extracted) {
                self.pf.add_edge(ExtractedEdge::new(
                    self.file_id,
                    &node_id,
                    RelationshipKind::Contains,
                ));
            }
        }

        // Continue walking expression for `import`, `callPackage`, and derivation builders.
        self.visit(expr, Some(&full_attr));
    }

    fn handle_apply(&mut self, node: Node<'_>) {
        let Some(func) = node.child_by_field_name("function") else {
            return;
        };
        let Some(arg) = node.child_by_field_name("argument") else {
            return;
        };
        let fn_text = node_text_trimmed(func, self.src);
        let tail = fn_text.rsplit('.').next().unwrap_or(fn_text);

        if tail == "import" || tail == "callPackage" {
            let k = &*NIX_KINDS;
            if is_kind(arg, k.path_expression)
                || is_kind(arg, k.hpath_expression)
                || is_kind(arg, k.spath_expression)
            {
                let path_str = node_text_trimmed(arg, self.src);
                if !path_str.is_empty() {
                    self.pf.add_unresolved(UnresolvedRef::new(
                        self.file_id,
                        path_str,
                        RelationshipKind::DependsOn,
                    ));
                }
            }
        } else if DERIVATION_BUILDERS.contains(&tail) {
            self.pf.add_unresolved(UnresolvedRef::new(
                self.file_id,
                tail,
                RelationshipKind::Calls,
            ));
        }
    }
}

fn is_nix_output_path(path: &str) -> bool {
    const OUTPUT_SEGMENTS: &[&str] = &[
        "packages",
        "devShells",
        "nixosConfigurations",
        "apps",
        "overlays",
        "checks",
    ];
    path.split('.').any(|seg| OUTPUT_SEGMENTS.contains(&seg))
}

fn extract_string(node: Node<'_>, src: &str) -> Option<String> {
    if is_kind(node, NIX_KINDS.string_expression) {
        let raw = node_text_trimmed(node, src);
        let cleaned = raw.trim_matches('"');
        if !cleaned.is_empty() {
            return Some(cleaned.to_owned());
        }
    }
    None
}

fn collect_paths(node: Node<'_>, src: &str, out: &mut Vec<String>) {
    let k = &*NIX_KINDS;
    if is_kind(node, k.path_expression)
        || is_kind(node, k.hpath_expression)
        || is_kind(node, k.spath_expression)
    {
        let p = node_text_trimmed(node, src);
        if !p.is_empty() {
            out.push(p.to_owned());
        }
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        collect_paths(child, src, out);
    }
}
