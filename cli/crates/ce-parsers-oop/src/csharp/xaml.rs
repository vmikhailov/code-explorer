//! XAML / Avalonia AXAML parser (`.xaml`, `.axaml`) for WPF, MAUI, WinUI, UWP, and Avalonia.
//!
//! Extracts `x:Class` view types (`Type` + `InheritsFrom` code-behind), `x:DataType` /
//! `d:DataContext` ViewModel links (`DependsOn`), `clr-namespace:` XML namespaces (`DependsOn`),
//! `ResourceDictionary Source="..."` includes (`DependsOn`), namespaced UI controls (`Renders`),
//! and event/command bindings (`Click="..."`, `Command="{Binding ...}"` -> `Calls`).

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{
    extract_file_node, ids, is_test_file_path, ExtractedEdge, ExtractedNode, LanguageParser,
    ParseContext, ParseResult, ParsedFile, UnresolvedRef,
};
use rustc_hash::FxHashSet;
use serde_json::json;

/// Pure-Rust parser for `.xaml` and `.axaml` UI definitions.
#[derive(Debug, Default, Clone, Copy)]
pub struct XamlParser;

impl LanguageParser for XamlParser {
    fn name(&self) -> &'static str {
        "xaml"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["xaml", "axaml"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        is_test_file_path(rel_path)
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let file_id = ctx.file_id();
        let mut seen_nodes: FxHashSet<String> = FxHashSet::default();
        let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = FxHashSet::default();
        let mut seen_refs: FxHashSet<(String, RelationshipKind)> = FxHashSet::default();

        // Detect `x:Class="Namespace.ViewName"` if present, otherwise use filename stem
        let x_class = extract_attr_anywhere(ctx.source, "x:Class");
        let view_name = x_class
            .map(|c| c.rsplit('.').next().unwrap_or(c).to_owned())
            .unwrap_or_else(|| {
                let fname = ctx
                    .file_path
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or(ctx.file_path);
                fname.split('.').next().unwrap_or(fname).to_owned()
            });
        let qualified = x_class.unwrap_or(view_name.as_str());
        let type_id = ids::type_id(ctx.file_path, qualified);

        if seen_nodes.insert(type_id.clone()) {
            pf.add_node(
                ExtractedNode::new(&type_id, NodeKind::Type, &view_name)
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("xaml")
                    .with_symbol(qualified)
                    .with_line_range(1, ctx.source.lines().count().max(1) as u32)
                    .with_prop("type_kind", json!("xaml_view")),
            );
        }
        add_edge_once(&mut pf, &mut seen_edges, &file_id, &type_id, RelationshipKind::Contains);

        if let Some(cls) = x_class
            && seen_refs.insert((cls.to_owned(), RelationshipKind::DependsOn))
        {
            pf.add_unresolved(
                UnresolvedRef::new(&type_id, cls, RelationshipKind::DependsOn).with_line(1),
            );
        }

        for (idx, raw_line) in ctx.source.lines().enumerate() {
            let line_no = idx as u32 + 1;
            let trimmed = raw_line.trim();
            if trimmed.is_empty() || trimmed.starts_with("<!--") {
                continue;
            }

            // `clr-namespace:MyApp.ViewModels`
            if let Some(pos) = trimmed.find("clr-namespace:") {
                let rest = &trimmed[pos + "clr-namespace:".len()..];
                let ns = rest
                    .split([';', '"', '\'', ' '])
                    .next()
                    .unwrap_or("")
                    .trim();
                if !ns.is_empty() && seen_refs.insert((ns.to_owned(), RelationshipKind::DependsOn))
                {
                    pf.add_unresolved(
                        UnresolvedRef::new(&file_id, ns, RelationshipKind::DependsOn)
                            .with_line(line_no),
                    );
                }
            }

            // `x:DataType="vm:OrdersViewModel"`
            if let Some(dt) = extract_attr(trimmed, "x:DataType") {
                let vm = dt.rsplit(':').next().unwrap_or(dt).trim();
                if !vm.is_empty() && seen_refs.insert((vm.to_owned(), RelationshipKind::DependsOn))
                {
                    pf.add_unresolved(
                        UnresolvedRef::new(&type_id, vm, RelationshipKind::DependsOn)
                            .with_line(line_no),
                    );
                }
            }

            // `Source="Styles/Buttons.xaml"`
            if let Some(src_attr) = extract_attr(trimmed, "Source")
                && (src_attr.ends_with(".xaml") || src_attr.ends_with(".axaml"))
                && seen_refs.insert((src_attr.to_owned(), RelationshipKind::DependsOn))
            {
                pf.add_unresolved(
                    UnresolvedRef::new(&file_id, src_attr, RelationshipKind::DependsOn)
                        .with_line(line_no),
                );
            }

            // Event handler bindings (`Click="OnSave"`, `Loaded="OnLoaded"`, `Command="{Binding SaveCommand}"`)
            for ev_attr in ["Click", "Loaded", "Tapped", "SelectionChanged", "TextChanged"] {
                if let Some(handler) = extract_attr(trimmed, ev_attr)
                    && !handler.starts_with('{')
                    && seen_refs.insert((handler.to_owned(), RelationshipKind::Calls))
                {
                    pf.add_unresolved(
                        UnresolvedRef::new(&type_id, handler, RelationshipKind::Calls)
                            .with_line(line_no),
                    );
                }
            }
            if let Some(cmd) = extract_attr(trimmed, "Command")
                && let Some(pos) = cmd.find("Binding ")
            {
                let target = cmd[pos + "Binding ".len()..]
                    .split([',', '}', ' '])
                    .next()
                    .unwrap_or("")
                    .trim();
                if !target.is_empty()
                    && seen_refs.insert((target.to_owned(), RelationshipKind::Calls))
                {
                    pf.add_unresolved(
                        UnresolvedRef::new(&type_id, target, RelationshipKind::Calls)
                            .with_line(line_no),
                    );
                }
            }

            // Namespaced custom control tags (`<controls:OrderCard .../>`)
            scan_namespaced_xaml_tags(trimmed, line_no, &type_id, &mut seen_refs, &mut pf);
        }

        Ok(pf)
    }
}

fn extract_attr_anywhere<'a>(src: &'a str, attr: &str) -> Option<&'a str> {
    for line in src.lines().take(25) {
        if let Some(v) = extract_attr(line, attr) {
            return Some(v);
        }
    }
    None
}

fn extract_attr<'a>(line: &'a str, attr: &str) -> Option<&'a str> {
    let idx = line.find(attr)?;
    let rest = &line[idx + attr.len()..];
    let after_eq = rest.trim_start().strip_prefix('=')?.trim_start();
    let quote = after_eq.chars().next().filter(|&c| c == '"' || c == '\'')?;
    let inner = &after_eq[1..];
    let end = inner.find(quote)?;
    let val = inner[..end].trim();
    (!val.is_empty()).then_some(val)
}

fn scan_namespaced_xaml_tags(
    line: &str,
    line_no: u32,
    owner_id: &str,
    seen_refs: &mut FxHashSet<(String, RelationshipKind)>,
    pf: &mut ParsedFile,
) {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i + 3 < bytes.len() {
        if bytes[i] == b'<' && bytes[i + 1].is_ascii_alphabetic() {
            let start = i + 1;
            let mut end = start + 1;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric()
                    || bytes[end] == b'_'
                    || bytes[end] == b':'
                    || bytes[end] == b'.')
            {
                end += 1;
            }
            let tag = &line[start..end];
            if let Some((prefix, local)) = tag.split_once(':')
                && !matches!(prefix, "x" | "d" | "mc")
                && local.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                && seen_refs.insert((local.to_owned(), RelationshipKind::Renders))
            {
                pf.add_unresolved(
                    UnresolvedRef::new(owner_id, local, RelationshipKind::Renders)
                        .with_line(line_no),
                );
            }
            i = end;
            continue;
        }
        i += 1;
    }
}

fn add_edge_once(
    pf: &mut ParsedFile,
    seen: &mut FxHashSet<(String, String, RelationshipKind)>,
    from: &str,
    to: &str,
    kind: RelationshipKind,
) {
    if seen.insert((from.to_owned(), to.to_owned(), kind)) {
        pf.add_edge(ExtractedEdge::new(from, to, kind));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_xaml_class_datatype_controls_and_commands() {
        let src = r#"
<Window x:Class="Acme.Desktop.OrdersWindow"
        xmlns="https://github.com/avaloniaui"
        xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml"
        xmlns:vm="clr-namespace:Acme.Desktop.ViewModels"
        xmlns:controls="clr-namespace:Acme.Desktop.Controls"
        x:DataType="vm:OrdersViewModel">
  <StackPanel>
    <controls:OrderCard />
    <Button Click="OnRefreshClick" Command="{Binding SaveOrderCommand}" />
  </StackPanel>
</Window>
"#;
        let ctx = ParseContext::new("Views/OrdersWindow.axaml", src);
        let pf = XamlParser.parse(&ctx).expect("XAML parse");

        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "OrdersWindow"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "Acme.Desktop.OrdersWindow"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "OrdersViewModel"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "Acme.Desktop.ViewModels"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::Renders && r.target_name == "OrderCard"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::Calls && r.target_name == "OnRefreshClick"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::Calls && r.target_name == "SaveOrderCommand"));
    }
}
