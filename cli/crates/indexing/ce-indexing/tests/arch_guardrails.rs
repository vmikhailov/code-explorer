//! Architectural guardrail tests (§10 of `docs/architecture/indexer-v2-architecture.md`)
//! plus `WorkGraph` handle/compaction and `NodeData` schema uniformity unit tests.

use std::path::Path;

use ce_indexing::graph::compact::compact_for_persistence;
use ce_indexing::{ScanProfile, WorkGraph};
use ce_ontology::{
    EdgeData, EndpointProps, EndpointProtocol, EndpointVerb, FunctionProps, GraphNode, NodeData,
    RelationshipKind,
};

fn walk_rs_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk_rs_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

#[test]
fn cargo_toml_dependency_wall_holds() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let cargo_toml =
        std::fs::read_to_string(manifest_dir.join("Cargo.toml")).expect("read Cargo.toml");

    for forbidden in ["ce-indexer-v2", "tree-sitter", "rusqlite", "ce-parser-common", "ce-parser-infra", "ce-parser-dotnet", "ce-parsers-"] {
        assert!(
            !cargo_toml.contains(forbidden),
            "ce-indexing/Cargo.toml MUST NOT depend on `{forbidden}`"
        );
    }
}

#[test]
fn rust_2024_layout_has_no_mod_rs_and_no_forbidden_io() {
    let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    walk_rs_files(&src_dir, &mut files);
    assert!(!files.is_empty());

    let io_allowed = ["discovery.rs"];
    for file in &files {
        let fname = file.file_name().and_then(|n| n.to_str()).unwrap_or("");
        assert_ne!(
            fname, "mod.rs",
            "Legacy mod.rs forbidden in ce-indexing: {}",
            file.display()
        );
        let raw_text = std::fs::read_to_string(file).expect("read rs file");
        let code_only: String = raw_text
            .lines()
            .map(|l| l.split("//").next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !code_only.contains("tree_sitter"),
            "tree_sitter import forbidden in {}",
            file.display()
        );
        assert!(
            !code_only.contains("rusqlite"),
            "rusqlite forbidden in {} (must go through ce-storage)",
            file.display()
        );
        let rel = file
            .strip_prefix(&src_dir)
            .expect("strip src_dir prefix")
            .to_string_lossy()
            .replace('\\', "/");
        if !io_allowed.contains(&rel.as_str()) {
            assert!(
                !code_only.contains("std::fs"),
                "std::fs forbidden outside discovery.rs; found in {rel}"
            );
        }
    }
}

#[test]
fn workgraph_rename_is_o1_without_edge_rewriting_and_compacts_dense_nids() {
    let mut g = WorkGraph::new();
    let (fn_idx, _) = g.add_node_or_get(GraphNode::new(
        "fn:get_order",
        "GetOrder",
        NodeData::Function(FunctionProps {
            is_async: true,
            language: Some("csharp".to_owned()),
            ..Default::default()
        }),
    ));
    let (ep_idx, _) = g.add_node_or_get(GraphNode::new(
        "ep:api:GET:/orders",
        "GET /orders",
        NodeData::Endpoint(EndpointProps {
            protocol: EndpointProtocol::Rest,
            http_method: EndpointVerb::Get,
            route: "/orders".to_owned(),
            ..Default::default()
        }),
    ));
    let (dead_idx, _) = g.add_node_or_get(GraphNode::new(
        "ext:pruned",
        "/orders",
        NodeData::ExternalService(Default::default()),
    ));
    g.add_edge(ep_idx, fn_idx, RelationshipKind::Triggers, EdgeData::None);
    g.add_edge(fn_idx, dead_idx, RelationshipKind::ServiceCall, EdgeData::None);

    // Rename endpoint ID in-place: incident edge handle remains intact with zero edge scan.
    assert!(g.rename_node_id(ep_idx, "ep:api:GET:/v1/orders".to_owned()));
    assert_eq!(g.get_by_id("ep:api:GET:/orders"), None);
    assert_eq!(g.get_by_id("ep:api:GET:/v1/orders"), Some(ep_idx));
    assert_eq!(g.out_edges(ep_idx).count(), 1);

    // Tombstone pruned node without shifting surviving handles.
    assert!(g.tombstone_node(dead_idx));
    assert_eq!(g.alive_node_count(), 2);
    assert_eq!(g.alive_edge_count(), 1);

    let compacted = compact_for_persistence(&g, ScanProfile::Full).expect("compact");
    assert_eq!(compacted.nodes.len(), 2);
    assert_eq!(compacted.nodes[0].nid, 1);
    assert_eq!(compacted.nodes[1].nid, 2);
    assert_eq!(compacted.nodes[1].id, "ep:api:GET:/v1/orders");
    assert_eq!(compacted.edges.len(), 1);
    assert_eq!(compacted.edges[0].from_nid, 2);
    assert_eq!(compacted.edges[0].to_nid, 1);

    // Uniform schema check: C# async function serializes flat `is_async: true` (no `if is_rust` quirk).
    let fn_json: serde_json::Value =
        serde_json::from_str(&compacted.nodes[0].properties_json).expect("valid json");
    assert_eq!(fn_json["is_async"], serde_json::json!(true));
    assert_eq!(fn_json["cyclomatic_complexity"], serde_json::json!(1));
    assert!(fn_json.get("line_count").is_none());
    assert!(fn_json.get("loc").is_some());
}

/// Enforces strict language & framework isolation across shared Layer 5 indexing passes:
/// production code in `ce-indexing/src/passes/*.rs` (before `#[cfg(test)]`) must operate
/// strictly on graph ontology and `ce_semantics` / `LanguageSemanticProfile` hooks —
/// never hardcoding language names, ecosystem names, or framework-specific identifiers.
#[test]
fn shared_indexing_passes_contain_no_language_or_framework_leaks() {
    const FORBIDDEN_LITERALS: &[&str] = &[
        "\"csharp\"",
        "\"dotnet\"",
        "\"go\"",
        "\"python\"",
        "\"typescript\"",
        "\"javascript\"",
        "\"rust\"",
        "\"cargo\"",
        "\"java\"",
        "\"kotlin\"",
        "\"php\"",
        "\"ruby\"",
        "\"swift\"",
        "\"INotification\"",
        "\"IRequest\"",
        "\"IBaseRequest\"",
        "\"IStreamRequest\"",
        "\"MediatR\"",
        "\"authorize\"",
        "\"Controller\"",
    ];

    let passes_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("passes");
    let entries = std::fs::read_dir(&passes_dir).expect("read src/passes directory");
    let mut violations: Vec<String> = Vec::new();

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("rs") {
            continue;
        }
        let src = std::fs::read_to_string(&path).expect("read pass source");
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown.rs");
        for (idx, line) in src.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.starts_with("#[cfg(test)]") {
                break;
            }
            if trimmed.starts_with("//") || trimmed.starts_with("///") || trimmed.starts_with("//!") {
                continue;
            }
            let code_part = match trimmed.find("//") {
                Some(pos) => &trimmed[..pos],
                None => trimmed,
            };
            for &tok in FORBIDDEN_LITERALS {
                if code_part.contains(tok) {
                    violations.push(format!("{file_name}:{}: found forbidden literal {tok}", idx + 1));
                }
            }
        }
    }

    assert!(
        violations.is_empty(),
        "Language/framework abstraction leaks found in shared ce-indexing passes \
         (move them into ce-semantics / LanguageSemanticProfile):\n{}",
        violations.join("\n")
    );
}
