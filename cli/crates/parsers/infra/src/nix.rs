//! Pure UAST Tree-sitter Nix parser (`*.nix`, `flake.nix`, `default.nix`, `shell.nix`).

use std::sync::LazyLock;

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, define_node_kinds, is_kind,
    node_text_trimmed, parse_tree, ts_node_slice, ts_node_span,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, MemberSyntaxKind, NodeId, NodePayload,
    NodeRange, SourceSlice, SyntaxModifiers, UastArena,
};
use tree_sitter::{Language, Node};

use crate::uast_util::make_tag_ann;

pub const ID: ParserId = ParserId("nix");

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

/// Pure UAST Tree-sitter Nix expression & Flake parser (`*.nix`).
#[derive(Debug, Default, Clone, Copy)]
pub struct NixParser;

impl FileParser for NixParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["nix"]
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let tree = parse_tree(&NIX_LANGUAGE, ctx.source, "nix")?;
        let mut arena = UastArena::with_capacity((ctx.source.len() / 24).max(32));
        let mut children = Vec::new();
        visit_nix(&mut arena, tree.root_node(), ctx.source, None, &mut children);
        let range = arena.push_children(&children);
        let root = arena.alloc(
            ts_node_span(tree.root_node()),
            NodePayload::Document { children: range },
        );
        arena.set_parents(range, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
}

fn visit_nix(
    arena: &mut UastArena,
    node: Node<'_>,
    src: &str,
    scope_prefix: Option<&str>,
    out: &mut Vec<NodeId>,
) {
    let k = &*NIX_KINDS;
    if is_kind(node, k.binding) {
        lower_binding(arena, node, src, scope_prefix, out);
        return;
    } else if is_kind(node, k.apply_expression) {
        lower_apply(arena, node, src, out);
    }

    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        visit_nix(arena, child, src, scope_prefix, out);
    }
}

fn lower_binding(
    arena: &mut UastArena,
    node: Node<'_>,
    src: &str,
    scope_prefix: Option<&str>,
    out: &mut Vec<NodeId>,
) {
    let Some(attrpath) = node.child_by_field_name("attrpath") else {
        return;
    };
    let Some(expr) = node.child_by_field_name("expression") else {
        return;
    };
    let raw_attr = node_text_trimmed(attrpath, src);
    if raw_attr.is_empty() {
        return;
    }
    let full_attr = match scope_prefix {
        Some(prefix) if !prefix.is_empty() => format!("{prefix}.{raw_attr}"),
        _ => raw_attr.to_owned(),
    };
    let span = ts_node_span(node);

    // 1. Flake input: `inputs.<name>.url = "..."`
    if let Some(rest) = full_attr.strip_prefix("inputs.") {
        let input_name = rest.split('.').next().unwrap_or("");
        if !input_name.is_empty() {
            let url = if rest.ends_with(".url") {
                extract_string(expr, src).unwrap_or("")
            } else {
                ""
            };
            let ann = make_tag_ann(arena, span, "nix:flake_input", &[input_name, url]);
            let annotations = arena.push_children(&[ann]);
            let name_slice = arena.intern_str(input_name);
            let mid = arena.alloc(
                span,
                NodePayload::MemberDeclaration {
                    kind: MemberSyntaxKind::Field,
                    name: name_slice,
                    modifiers: SyntaxModifiers::PUBLIC,
                    type_ref: None,
                    initializer: None,
                    annotations,
                },
            );
            arena.set_parents(annotations, mid);
            out.push(mid);
        }
        return;
    }

    let k = &*NIX_KINDS;
    // 2. NixOS module `imports = [ ./a.nix ./b.nix ];`
    if raw_attr == "imports" && is_kind(expr, k.list_expression) {
        let mut path_nodes = Vec::new();
        collect_path_nodes(expr, &mut path_nodes);
        for pn in path_nodes {
            if !node_text_trimmed(pn, src).is_empty() {
                out.push(arena.alloc(
                    ts_node_span(pn),
                    NodePayload::ImportDeclaration {
                        source: ts_node_slice(pn),
                        alias: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::NONE,
                        is_reexport: false,
                        is_wildcard: false,
                        specifiers: NodeRange::EMPTY,
                    },
                ));
            }
        }
        return;
    }

    // 3. Nested attrsets (`inputs`, `packages`, `devShells`, `nixosConfigurations`, `apps`, `overlays`)
    if (is_kind(expr, k.attrset_expression)
        || is_kind(expr, k.rec_attrset_expression)
        || is_kind(expr, k.let_attrset_expression))
        && matches!(
            raw_attr,
            "inputs" | "packages" | "devShells" | "nixosConfigurations" | "apps" | "overlays" | "checks"
        )
    {
        let mut cursor = expr.walk();
        for child in expr.named_children(&mut cursor) {
            visit_nix(arena, child, src, Some(&full_attr), out);
        }
        return;
    }

    // 4. Function or output/top-level binding
    let is_fn = is_kind(expr, k.function_expression);
    let is_output_leaf =
        is_nix_output_path(&full_attr) || scope_prefix.is_some_and(is_nix_output_path);

    if is_output_leaf {
        let display_name = raw_attr.rsplit('.').next().unwrap_or(raw_attr);
        let ann = make_tag_ann(arena, span, "nix:output", &[&full_attr, display_name]);
        let annotations = arena.push_children(&[ann]);
        let mid = arena.alloc(
            span,
            NodePayload::MemberDeclaration {
                kind: MemberSyntaxKind::Property,
                name: ts_node_slice(attrpath),
                modifiers: SyntaxModifiers::PUBLIC,
                type_ref: None,
                initializer: None,
                annotations,
            },
        );
        arena.set_parents(annotations, mid);
        out.push(mid);
    } else if is_fn {
        let ann = make_tag_ann(arena, span, "nix:function", &[&full_attr]);
        let annotations = arena.push_children(&[ann]);
        let fid = arena.alloc(
            span,
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Function,
                name: ts_node_slice(attrpath),
                receiver_type: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations,
                parameters: NodeRange::EMPTY,
                return_type: None,
                body: None,
            },
        );
        arena.set_parents(annotations, fid);
        out.push(fid);
    } else if scope_prefix.is_none() {
        let ann = make_tag_ann(arena, span, "nix:binding", &[&full_attr]);
        let annotations = arena.push_children(&[ann]);
        let mid = arena.alloc(
            span,
            NodePayload::MemberDeclaration {
                kind: MemberSyntaxKind::Field,
                name: ts_node_slice(attrpath),
                modifiers: SyntaxModifiers::PUBLIC,
                type_ref: None,
                initializer: None,
                annotations,
            },
        );
        arena.set_parents(annotations, mid);
        out.push(mid);
    }

    visit_nix(arena, expr, src, Some(&full_attr), out);
}

fn lower_apply(arena: &mut UastArena, node: Node<'_>, src: &str, out: &mut Vec<NodeId>) {
    let Some(func) = node.child_by_field_name("function") else {
        return;
    };
    let Some(arg) = node.child_by_field_name("argument") else {
        return;
    };
    let fn_text = node_text_trimmed(func, src);
    let tail = fn_text.rsplit('.').next().unwrap_or(fn_text);

    if tail == "import" || tail == "callPackage" {
        let k = &*NIX_KINDS;
        if (is_kind(arg, k.path_expression)
            || is_kind(arg, k.hpath_expression)
            || is_kind(arg, k.spath_expression))
            && !node_text_trimmed(arg, src).is_empty()
        {
            out.push(arena.alloc(
                ts_node_span(node),
                NodePayload::ImportDeclaration {
                    source: ts_node_slice(arg),
                    alias: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::NONE,
                    is_reexport: false,
                    is_wildcard: false,
                    specifiers: NodeRange::EMPTY,
                },
            ));
        }
    } else if DERIVATION_BUILDERS.contains(&tail) {
        let off = ce_parser_sdk::subslice_offset(src, tail);
        out.push(arena.alloc(
            ts_node_span(node),
            NodePayload::CallExpression {
                kind: CallSyntaxKind::Function,
                semantics: CallValueSemantics::None,
                callee: None,
                receiver: SourceSlice::EMPTY,
                method: SourceSlice::new(off, off + tail.len()),
                arguments: NodeRange::EMPTY,
            },
        ));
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

fn extract_string<'a>(node: Node<'_>, src: &'a str) -> Option<&'a str> {
    if is_kind(node, NIX_KINDS.string_expression) {
        let cleaned = node_text_trimmed(node, src).trim_matches('"');
        if !cleaned.is_empty() {
            return Some(cleaned);
        }
    }
    None
}

fn collect_path_nodes<'a>(node: Node<'a>, out: &mut Vec<Node<'a>>) {
    let k = &*NIX_KINDS;
    if is_kind(node, k.path_expression)
        || is_kind(node, k.hpath_expression)
        || is_kind(node, k.spath_expression)
    {
        out.push(node);
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        collect_path_nodes(child, out);
    }
}
