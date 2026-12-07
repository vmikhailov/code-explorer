//! Tree-sitter Azure Bicep IaC parser (`*.bicep`, `*.bicepparam`).
//!
//! Mirrors `TerraformParser` conventions for Azure IaC: extracts `resource` declarations as
//! `CloudResource` (plus semantic `Database` / `Topic` promotion for Azure SQL, PostgreSQL,
//! MySQL, Cosmos DB, Redis, Service Bus, Event Hubs, Event Grid), links to `ws:cloud:azure`,
//! extracts `module` dependencies, `param` / `var` / `output` members, custom `type` / `func`
//! definitions, and explicit `dependsOn` edges.

use std::sync::LazyLock;

use ce_parsers_shared::{
    define_node_kinds, extract_file_node, ids, is_kind, line_range, node_text_trimmed, parse_tree,
    ExtractedEdge, ExtractedNode, LanguageParser, NodeKind, ParseContext, ParseResult, ParsedFile,
    RelationshipKind, UnresolvedRef,
};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;
use tree_sitter::{Language, Node};

static BICEP_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_bicep::LANGUAGE.into());

define_node_kinds! {
    struct BicepKinds {
        resource_declaration => "resource_declaration",
        module_declaration => "module_declaration",
        parameter_declaration => "parameter_declaration",
        variable_declaration => "variable_declaration",
        output_declaration => "output_declaration",
        type_declaration => "type_declaration",
        user_defined_function => "user_defined_function",
        using_statement => "using_statement",
        identifier => "identifier",
        compatible_identifier => "compatible_identifier",
        string => "string",
        object_property => "object_property",
    }
}

static BICEP_KINDS: LazyLock<BicepKinds> = LazyLock::new(|| BicepKinds::from_language(&BICEP_LANGUAGE));

/// Tree-sitter Azure Bicep IaC parser (`*.bicep`, `*.bicepparam`).
pub struct BicepParser;

impl LanguageParser for BicepParser {
    fn name(&self) -> &'static str {
        "bicep"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["bicep", "bicepparam"]
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&BICEP_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();

        let mut walk = BicepWalk {
            file_path: ctx.file_path,
            file_id: &file_id,
            src: ctx.source,
            seen_nodes: FxHashSet::default(),
            symbol_ids: FxHashMap::default(),
            pending_deps: Vec::new(),
            pf: &mut pf,
        };

        walk.visit(tree.root_node());
        walk.wire_depends_on();
        Ok(pf)
    }
}

struct BicepWalk<'a, 'b> {
    file_path: &'a str,
    file_id: &'a str,
    src: &'a str,
    seen_nodes: FxHashSet<String>,
    symbol_ids: FxHashMap<String, String>,
    pending_deps: Vec<(String, String)>,
    pf: &'b mut ParsedFile,
}

impl<'a, 'b> BicepWalk<'a, 'b> {
    fn add_node_once(&mut self, node: ExtractedNode) -> bool {
        if self.seen_nodes.insert(node.id.clone()) {
            self.pf.add_node(node);
            true
        } else {
            false
        }
    }

    fn ensure_azure_cloud(&mut self) -> String {
        let cloud_id = "ws:cloud:azure".to_owned();
        let cloud_node = ExtractedNode::new(&cloud_id, NodeKind::Cloud, "Azure")
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("bicep")
            .with_prop("provider", json!("azure"))
            .with_prop("category", json!("cloud"));
        self.add_node_once(cloud_node);
        cloud_id
    }

    fn visit(&mut self, node: Node<'_>) {
        let k = &*BICEP_KINDS;
        if is_kind(node, k.resource_declaration) {
            self.handle_resource(node);
            return;
        } else if is_kind(node, k.module_declaration) {
            self.handle_module(node);
            return;
        } else if is_kind(node, k.parameter_declaration) {
            self.handle_member(node, "param");
            return;
        } else if is_kind(node, k.variable_declaration) {
            self.handle_member(node, "var");
            return;
        } else if is_kind(node, k.output_declaration) {
            self.handle_member(node, "output");
            return;
        } else if is_kind(node, k.type_declaration) {
            self.handle_type(node);
            return;
        } else if is_kind(node, k.user_defined_function) {
            self.handle_func(node);
            return;
        } else if is_kind(node, k.using_statement) {
            if let Some(s) = find_first_string(node, self.src) {
                self.pf.add_unresolved(UnresolvedRef::new(
                    self.file_id,
                    s,
                    RelationshipKind::DependsOn,
                ));
            }
            return;
        }

        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.visit(child);
        }
    }

    fn handle_resource(&mut self, node: Node<'_>) {
        let Some(sym_name) = find_first_ident(node, self.src) else {
            return;
        };
        let raw_type = find_first_string(node, self.src).unwrap_or_default();
        let (resource_type, api_version) = match raw_type.split_once('@') {
            Some((rt, ver)) => (rt, Some(ver)),
            None => (raw_type.as_str(), None),
        };

        let (start, end) = line_range(node);
        let res_id = ids::symbol_id(self.file_path, NodeKind::CloudResource, &sym_name);
        let mut res_node = ExtractedNode::new(&res_id, NodeKind::CloudResource, sym_name.as_str())
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("bicep")
            .with_symbol(sym_name.as_str())
            .with_line_range(start, end)
            .with_prop("provider", json!("azure"))
            .with_prop("resource_type", json!(resource_type));
        if let Some(ver) = api_version {
            res_node = res_node.with_prop("api_version", json!(ver));
        }

        if self.add_node_once(res_node) {
            self.pf.add_edge(ExtractedEdge::new(
                self.file_id,
                &res_id,
                RelationshipKind::Contains,
            ));
        }

        let cloud_id = self.ensure_azure_cloud();
        self.pf.add_edge(ExtractedEdge::new(
            &res_id,
            &cloud_id,
            RelationshipKind::UsesCloud,
        ));
        self.symbol_ids.insert(sym_name.clone(), res_id.clone());

        // Semantic promotion for Azure data stores and messaging topics/queues.
        if let Some(semantic_kind) = classify_azure_resource(resource_type) {
            let sem_id = ids::symbol_id(self.file_path, semantic_kind, &sym_name);
            let sem_node = ExtractedNode::new(&sem_id, semantic_kind, sym_name.as_str())
                .with_path(self.file_path)
                .with_file_path(self.file_path)
                .with_language("bicep")
                .with_line_range(start, end)
                .with_prop("provider", json!("azure"))
                .with_prop("resource_type", json!(resource_type));
            if self.add_node_once(sem_node) {
                self.pf.add_edge(ExtractedEdge::new(
                    &res_id,
                    &sem_id,
                    RelationshipKind::Deploys,
                ));
            }
        }

        // Extract `dependsOn: [ sym1, sym2 ]` inside the resource body.
        collect_depends_on(node, self.src, &res_id, &mut self.pending_deps);
    }

    fn handle_module(&mut self, node: Node<'_>) {
        let Some(mod_name) = find_first_ident(node, self.src) else {
            return;
        };
        let source_path = find_first_string(node, self.src).unwrap_or_default();
        let (start, end) = line_range(node);
        let mod_id = ids::symbol_id(self.file_path, NodeKind::Module, &mod_name);

        let mut mod_node = ExtractedNode::new(&mod_id, NodeKind::Module, mod_name.as_str())
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("bicep")
            .with_symbol(mod_name.as_str())
            .with_line_range(start, end)
            .with_prop("kind", json!("bicep_module"));
        if !source_path.is_empty() {
            mod_node = mod_node.with_prop("source", json!(&source_path));
        }

        if self.add_node_once(mod_node) {
            self.pf.add_edge(ExtractedEdge::new(
                self.file_id,
                &mod_id,
                RelationshipKind::Contains,
            ));
        }
        self.symbol_ids.insert(mod_name, mod_id.clone());

        if !source_path.is_empty() {
            self.pf.add_unresolved(UnresolvedRef::new(
                &mod_id,
                source_path,
                RelationshipKind::DependsOn,
            ));
        }

        collect_depends_on(node, self.src, &mod_id, &mut self.pending_deps);
    }

    fn handle_member(&mut self, node: Node<'_>, kind_label: &str) {
        let Some(name) = find_first_ident(node, self.src) else {
            return;
        };
        let (start, end) = line_range(node);
        let member_id = ids::member_id(self.file_path, &name);
        let member_node = ExtractedNode::new(&member_id, NodeKind::Member, name.as_str())
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("bicep")
            .with_symbol(name.as_str())
            .with_line_range(start, end)
            .with_prop("kind", json!(kind_label));

        if self.add_node_once(member_node) {
            self.pf.add_edge(ExtractedEdge::new(
                self.file_id,
                &member_id,
                RelationshipKind::Contains,
            ));
        }
    }

    fn handle_type(&mut self, node: Node<'_>) {
        let Some(name) = find_first_ident(node, self.src) else {
            return;
        };
        let (start, end) = line_range(node);
        let type_id = ids::type_id(self.file_path, &name);
        let type_node = ExtractedNode::new(&type_id, NodeKind::Type, name.as_str())
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("bicep")
            .with_symbol(name.as_str())
            .with_line_range(start, end)
            .with_prop("kind", json!("bicep_type"));

        if self.add_node_once(type_node) {
            self.pf.add_edge(ExtractedEdge::new(
                self.file_id,
                &type_id,
                RelationshipKind::Contains,
            ));
        }
    }

    fn handle_func(&mut self, node: Node<'_>) {
        let Some(name) = find_first_ident(node, self.src) else {
            return;
        };
        let (start, end) = line_range(node);
        let fn_id = ids::function_id(self.file_path, &name);
        let fn_node = ExtractedNode::new(&fn_id, NodeKind::Function, name.as_str())
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("bicep")
            .with_symbol(name.as_str())
            .with_line_range(start, end)
            .with_prop("kind", json!("bicep_function"));

        if self.add_node_once(fn_node) {
            self.pf.add_edge(ExtractedEdge::new(
                self.file_id,
                &fn_id,
                RelationshipKind::Contains,
            ));
        }
    }

    fn wire_depends_on(&mut self) {
        let deps = std::mem::take(&mut self.pending_deps);
        for (from_id, target_sym) in deps {
            if let Some(to_id) = self.symbol_ids.get(&target_sym) {
                self.pf.add_edge(ExtractedEdge::new(
                    &from_id,
                    to_id,
                    RelationshipKind::DependsOn,
                ));
            } else {
                self.pf.add_unresolved(UnresolvedRef::new(
                    &from_id,
                    target_sym,
                    RelationshipKind::DependsOn,
                ));
            }
        }
    }
}

fn find_first_ident(node: Node<'_>, src: &str) -> Option<String> {
    let k = &*BICEP_KINDS;
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if is_kind(child, k.identifier) || is_kind(child, k.compatible_identifier) {
            let s = node_text_trimmed(child, src);
            if !s.is_empty() {
                return Some(s.to_owned());
            }
        }
    }
    None
}

fn find_first_string(node: Node<'_>, src: &str) -> Option<String> {
    let k = &*BICEP_KINDS;
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if is_kind(child, k.string) {
            let s = node_text_trimmed(child, src).trim_matches('\'').trim_matches('"');
            if !s.is_empty() {
                return Some(s.to_owned());
            }
        }
    }
    None
}

fn collect_depends_on(
    node: Node<'_>,
    src: &str,
    owner_id: &str,
    out: &mut Vec<(String, String)>,
) {
    let k = &*BICEP_KINDS;
    if is_kind(node, k.object_property) {
        let mut cursor = node.walk();
        let mut children = node.named_children(&mut cursor);
        if let Some(key_node) = children.next() {
            let key = node_text_trimmed(key_node, src);
            if key == "dependsOn" {
                if let Some(val_node) = children.next() {
                    collect_array_idents(val_node, src, owner_id, out);
                }
                return;
            }
        }
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        collect_depends_on(child, src, owner_id, out);
    }
}

fn collect_array_idents(
    node: Node<'_>,
    src: &str,
    owner_id: &str,
    out: &mut Vec<(String, String)>,
) {
    let k = &*BICEP_KINDS;
    if is_kind(node, k.identifier) {
        let sym = node_text_trimmed(node, src);
        if !sym.is_empty() {
            out.push((owner_id.to_owned(), sym.to_owned()));
        }
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        collect_array_idents(child, src, owner_id, out);
    }
}

fn classify_azure_resource(resource_type: &str) -> Option<NodeKind> {
    let lower = resource_type.to_ascii_lowercase();
    if lower.starts_with("microsoft.sql/")
        || lower.starts_with("microsoft.dbforpostgresql/")
        || lower.starts_with("microsoft.dbformysql/")
        || lower.starts_with("microsoft.documentdb/")
    {
        Some(NodeKind::Database)
    } else if lower.starts_with("microsoft.cache/") {
        Some(NodeKind::Cache)
    } else if lower.starts_with("microsoft.servicebus/")
        || lower.starts_with("microsoft.eventhub/")
        || lower.starts_with("microsoft.eventgrid/")
    {
        Some(NodeKind::Topic)
    } else {
        None
    }
}
