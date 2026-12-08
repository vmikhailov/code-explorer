//! Maps parsed HCL2 ASTs into CodeExplorer graph nodes, edges, and unresolved references
//! (ports `TerraformDeclarationMapper.cs`, `TerraformSemanticEnricher.cs`, `TerraformFileParser.cs`,
//! `TerraformProjectParser.cs` provider extraction, and `TerraformSymbol.cs`).

use ce_parsers_shared::{
    extract_file_node, ids, ExtractedEdge, ExtractedNode, NodeKind, ParseContext, ParsedFile,
    RelationshipKind, UnresolvedRef,
};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;

use super::catalog::{
    classify_resource, infer_database_engine, is_local_module_source, resolve_cloud_provider,
    InfraCategory,
};
use super::hcl_ast::{HclAttribute, HclBlock, HclExpr, HclFile, HclRefKind, HclReference};

const DATABASE_NAME_ATTRS: &[&str] = &[
    "db_name",
    "database_name",
    "identifier",
    "cluster_identifier",
    "name",
    "cluster_id",
    "cluster_name",
    "title",
];

const TOPIC_NAME_ATTRS: &[&str] = &["name", "queue_name", "topic_name", "cluster_id", "cluster_name"];
const DATASET_NAME_ATTRS: &[&str] = &["dataset_id", "friendly_name", "name"];
const TABLE_NAME_ATTRS: &[&str] = &["table_id", "name"];
const ENDPOINT_NAME_ATTRS: &[&str] = &["pattern", "route_key", "hostname", "domain", "path_part", "name"];

struct PendingSymbol {
    node_id: String,
    references: Vec<HclReference>,
}

pub fn map_hcl_file(ctx: &ParseContext<'_>, hcl: &HclFile) -> ParsedFile {
    let mut pf = ParsedFile::new(ctx.file_path, "terraform");
    pf.add_node(extract_file_node(ctx, "terraform"));

    let lower_path = ctx.file_path.to_ascii_lowercase();
    if lower_path.ends_with(".terraform.lock.hcl") || lower_path.ends_with(".tflint.hcl") {
        return pf;
    }

    let mut state = MapperState {
        ctx,
        file_id: ctx.file_id(),
        pf: &mut pf,
        seen_nodes: FxHashSet::default(),
        seen_edges: FxHashSet::default(),
        seen_unresolved: FxHashSet::default(),
        symbols_by_canonical: FxHashMap::default(),
        pending_symbols: Vec::new(),
    };

    for block in &hcl.blocks {
        match block.header.as_str() {
            "resource" if block.labels.len() >= 2 => state.map_resource_block(block),
            "data" if block.labels.len() >= 2 => state.map_data_block(block),
            "module" if !block.labels.is_empty() => state.map_module_block(block),
            "provider" if !block.labels.is_empty() => state.map_provider_block(block),
            "variable" if !block.labels.is_empty() => state.map_variable_block(block),
            "output" if !block.labels.is_empty() => state.map_output_block(block),
            "locals" => state.map_locals_block(block),
            "dependency" if !block.labels.is_empty() => state.map_dependency_block(block),
            "include" => state.map_include_block(block),
            "terraform" => state.map_terraform_block(block),
            _ => state.map_config_block(block),
        }
    }

    if !hcl.attributes.is_empty() {
        state.map_top_level_attributes(&hcl.attributes);
    }

    state.wire_references();

    pf
}

struct MapperState<'a, 'b> {
    ctx: &'a ParseContext<'a>,
    file_id: String,
    pf: &'b mut ParsedFile,
    seen_nodes: FxHashSet<String>,
    seen_edges: FxHashSet<(String, String, RelationshipKind)>,
    seen_unresolved: FxHashSet<(String, String, RelationshipKind)>,
    symbols_by_canonical: FxHashMap<String, String>,
    pending_symbols: Vec<PendingSymbol>,
}

impl<'a, 'b> MapperState<'a, 'b> {
    fn add_node_once(&mut self, node: ExtractedNode) -> bool {
        if self.seen_nodes.insert(node.id.clone()) {
            self.pf.add_node(node);
            true
        } else {
            false
        }
    }

    fn add_edge_once(&mut self, edge: ExtractedEdge) {
        let key = (edge.from_id.clone(), edge.to_id.clone(), edge.kind);
        if self.seen_edges.insert(key) {
            self.pf.add_edge(edge);
        }
    }

    fn add_unresolved_once(&mut self, uref: UnresolvedRef) {
        let key = (uref.from_id.clone(), uref.target_name.clone(), uref.kind);
        if self.seen_unresolved.insert(key) {
            self.pf.add_unresolved(uref);
        }
    }

    fn ensure_cloud_node(&mut self, raw_provider: &str, region: Option<&str>, alias: Option<&str>) -> String {
        let info = resolve_cloud_provider(raw_provider);
        let cloud_id = format!("ws:cloud:{}", info.provider_id);
        let mut node = ExtractedNode::new(&cloud_id, NodeKind::Cloud, &info.display_name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language("terraform")
            .with_prop("provider", json!(info.provider_id))
            .with_prop("category", json!(info.category));
        if let Some(r) = region {
            node = node.with_prop("region", json!(r));
        }
        if let Some(a) = alias {
            node = node.with_prop("alias", json!(a));
        }
        self.add_node_once(node);
        cloud_id
    }

    fn map_resource_block(&mut self, block: &HclBlock) {
        let res_type = block.labels[0].as_str();
        let res_name = block.labels[1].as_str();
        if res_type.is_empty() || res_name.is_empty() {
            return;
        }

        let canonical = format!("{res_type}.{res_name}");
        let node_id = ids::symbol_id(self.ctx.file_path, NodeKind::CloudResource, &canonical);
        let classification = classify_resource(res_type);

        let node = ExtractedNode::new(&node_id, NodeKind::CloudResource, &canonical)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language("terraform")
            .with_symbol(&canonical)
            .with_line_range(block.start_line, block.end_line)
            .with_prop("line", json!(block.start_line))
            .with_prop("hcl_block", json!("resource"))
            .with_prop("resource_type", json!(res_type))
            .with_prop("provider", json!(classification.provider))
            .with_prop("resource_role", json!(classification.resource_role))
            .with_prop("mode", json!("managed"));

        self.add_node_once(node);
        self.add_edge_once(ExtractedEdge::new(
            self.file_id.clone(),
            &node_id,
            RelationshipKind::Contains,
        ));
        self.symbols_by_canonical
            .insert(canonical.clone(), node_id.clone());

        // Link CloudResource -> Cloud
        let cloud_id = self.ensure_cloud_node(&classification.provider, None, None);
        self.add_edge_once(
            ExtractedEdge::new(&node_id, &cloud_id, RelationshipKind::HostedIn)
                .with_prop("provider", json!(classification.provider))
                .with_prop("line", json!(block.start_line)),
        );

        // Emit specialized semantic node when applicable
        self.emit_specialized_resource_node(block, res_type, res_name, &node_id, &cloud_id, &classification);

        // Extract nested `environment` block variables (e.g. AWS Lambda / Cloud Run / Workers)
        self.map_resource_environment_variables(block, &canonical, &node_id);

        self.pending_symbols.push(PendingSymbol {
            node_id,
            references: block.collect_references(),
        });
    }

    fn emit_specialized_resource_node(
        &mut self,
        block: &HclBlock,
        res_type: &str,
        res_name: &str,
        resource_node_id: &str,
        cloud_id: &str,
        classification: &super::catalog::InfraClassification,
    ) {
        match classification.category {
            InfraCategory::CloudResource => {}
            InfraCategory::Database => {
                let db_system = classification.db_system.unwrap_or("relational");
                let explicit_engine = find_first_string_attr(block, &["engine", "database_version"]);
                let engine = infer_database_engine(res_type, explicit_engine)
                    .map(|c| c.into_owned())
                    .unwrap_or_else(|| db_system.to_owned());
                let db_name = find_first_string_attr(block, DATABASE_NAME_ATTRS).unwrap_or(res_name);
                let db_id = ids::database_id(&engine, db_name);

                let db_node = ExtractedNode::new(&db_id, NodeKind::Database, db_name)
                    .with_path(self.ctx.file_path)
                    .with_file_path(self.ctx.file_path)
                    .with_language("terraform")
                    .with_line_range(block.start_line, block.end_line)
                    .with_prop("db_system", json!(db_system))
                    .with_prop("engine", json!(engine))
                    .with_prop("provider", json!(classification.provider))
                    .with_prop("resource_type", json!(res_type))
                    .with_prop("provisioned_by", json!("terraform"));
                self.add_node_once(db_node);
                self.link_semantic_resource(resource_node_id, &db_id, cloud_id, &classification.provider, block.start_line);
            }
            InfraCategory::Topic => {
                let broker = classification.broker_engine.unwrap_or("messaging");
                let topic_name = find_first_string_attr(block, TOPIC_NAME_ATTRS).unwrap_or(res_name);
                let topic_id = ids::topic_id(broker, topic_name);

                let topic_node = ExtractedNode::new(&topic_id, NodeKind::Topic, topic_name)
                    .with_path(self.ctx.file_path)
                    .with_file_path(self.ctx.file_path)
                    .with_language("terraform")
                    .with_line_range(block.start_line, block.end_line)
                    .with_prop("broker_engine", json!(broker))
                    .with_prop("provider", json!(classification.provider))
                    .with_prop("resource_type", json!(res_type))
                    .with_prop("provisioned_by", json!("terraform"));
                self.add_node_once(topic_node);
                self.link_semantic_resource(resource_node_id, &topic_id, cloud_id, &classification.provider, block.start_line);
            }
            InfraCategory::DataSet => {
                let ds_name = find_first_string_attr(block, DATASET_NAME_ATTRS).unwrap_or(res_name);
                let ds_id = ids::symbol_id(self.ctx.file_path, NodeKind::DataSet, ds_name);

                let ds_node = ExtractedNode::new(&ds_id, NodeKind::DataSet, ds_name)
                    .with_path(self.ctx.file_path)
                    .with_file_path(self.ctx.file_path)
                    .with_language("terraform")
                    .with_line_range(block.start_line, block.end_line)
                    .with_prop("provider", json!(classification.provider))
                    .with_prop("resource_type", json!(res_type))
                    .with_prop("provisioned_by", json!("terraform"));
                self.add_node_once(ds_node);
                self.link_semantic_resource(resource_node_id, &ds_id, cloud_id, &classification.provider, block.start_line);
            }
            InfraCategory::Table => {
                let tbl_name = find_first_string_attr(block, TABLE_NAME_ATTRS).unwrap_or(res_name);
                let tbl_id = ids::table_id(tbl_name);

                let tbl_node = ExtractedNode::new(&tbl_id, NodeKind::Table, tbl_name)
                    .with_path(self.ctx.file_path)
                    .with_file_path(self.ctx.file_path)
                    .with_language("terraform")
                    .with_line_range(block.start_line, block.end_line)
                    .with_prop("provider", json!(classification.provider))
                    .with_prop("resource_type", json!(res_type))
                    .with_prop("provisioned_by", json!("terraform"));
                self.add_node_once(tbl_node);
                self.link_semantic_resource(resource_node_id, &tbl_id, cloud_id, &classification.provider, block.start_line);
            }
            InfraCategory::Endpoint => {
                let ep_name = find_first_string_attr(block, ENDPOINT_NAME_ATTRS).unwrap_or(res_name);
                let ep_id = ids::symbol_id(self.ctx.file_path, NodeKind::Endpoint, ep_name);

                let ep_node = ExtractedNode::new(&ep_id, NodeKind::Endpoint, ep_name)
                    .with_path(self.ctx.file_path)
                    .with_file_path(self.ctx.file_path)
                    .with_language("terraform")
                    .with_line_range(block.start_line, block.end_line)
                    .with_prop("provider", json!(classification.provider))
                    .with_prop("resource_type", json!(res_type))
                    .with_prop("provisioned_by", json!("terraform"));
                self.add_node_once(ep_node);
                self.link_semantic_resource(resource_node_id, &ep_id, cloud_id, &classification.provider, block.start_line);
            }
            InfraCategory::Job => {
                let job_name = find_first_string_attr(block, &["name", "script_name", "schedule"]).unwrap_or(res_name);
                let job_id = ids::symbol_id(self.ctx.file_path, NodeKind::Job, job_name);

                let job_node = ExtractedNode::new(&job_id, NodeKind::Job, job_name)
                    .with_path(self.ctx.file_path)
                    .with_file_path(self.ctx.file_path)
                    .with_language("terraform")
                    .with_line_range(block.start_line, block.end_line)
                    .with_prop("provider", json!(classification.provider))
                    .with_prop("resource_type", json!(res_type))
                    .with_prop("provisioned_by", json!("terraform"));
                self.add_node_once(job_node);
                self.link_semantic_resource(resource_node_id, &job_id, cloud_id, &classification.provider, block.start_line);
            }
            InfraCategory::Policy => {
                let pol_name = find_first_string_attr(block, &["name", "role", "decision"]).unwrap_or(res_name);
                let pol_id = ids::symbol_id(self.ctx.file_path, NodeKind::Policy, pol_name);

                let pol_node = ExtractedNode::new(&pol_id, NodeKind::Policy, pol_name)
                    .with_path(self.ctx.file_path)
                    .with_file_path(self.ctx.file_path)
                    .with_language("terraform")
                    .with_line_range(block.start_line, block.end_line)
                    .with_prop("provider", json!(classification.provider))
                    .with_prop("resource_type", json!(res_type))
                    .with_prop("provisioned_by", json!("terraform"));
                self.add_node_once(pol_node);
                self.link_semantic_resource(resource_node_id, &pol_id, cloud_id, &classification.provider, block.start_line);
            }
        }
    }

    fn link_semantic_resource(
        &mut self,
        resource_node_id: &str,
        semantic_node_id: &str,
        cloud_id: &str,
        provider: &str,
        line: u32,
    ) {
        self.add_edge_once(
            ExtractedEdge::new(resource_node_id, semantic_node_id, RelationshipKind::Deploys)
                .with_prop("line", json!(line)),
        );
        self.add_edge_once(
            ExtractedEdge::new(
                semantic_node_id,
                resource_node_id,
                RelationshipKind::ImplementedBy,
            )
            .with_prop("line", json!(line)),
        );
        self.add_edge_once(
            ExtractedEdge::new(semantic_node_id, cloud_id, RelationshipKind::HostedIn)
                .with_prop("provider", json!(provider))
                .with_prop("line", json!(line)),
        );
    }

    fn map_resource_environment_variables(
        &mut self,
        resource_block: &HclBlock,
        resource_canonical: &str,
        resource_node_id: &str,
    ) {
        for nested in &resource_block.nested_blocks {
            if nested.header != "environment" {
                continue;
            }
            if let Some(vars_attr) = nested.find_attribute("variables") {
                let mut entries = Vec::new();
                vars_attr.value.collect_object_entries(&mut entries);
                for entry in entries {
                    self.emit_env_var_member(
                        &entry.name,
                        &entry.value,
                        entry.line,
                        resource_canonical,
                        resource_node_id,
                    );
                }
            } else {
                for attr in &nested.attributes {
                    self.emit_env_var_member(
                        &attr.name,
                        &attr.value,
                        attr.line,
                        resource_canonical,
                        resource_node_id,
                    );
                }
            }
        }
    }

    fn emit_env_var_member(
        &mut self,
        env_key: &str,
        env_val: &HclExpr,
        line: u32,
        resource_canonical: &str,
        resource_node_id: &str,
    ) {
        if env_key.is_empty() {
            return;
        }
        let short_name = format!("env.{env_key}");
        let full_canonical = format!("{resource_canonical}.{short_name}");
        let member_id = ids::symbol_id(self.ctx.file_path, NodeKind::Member, &full_canonical);

        let mut node = ExtractedNode::new(&member_id, NodeKind::Member, &short_name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language("terraform")
            .with_symbol(&full_canonical)
            .with_line_range(line, line)
            .with_prop("hcl_block", json!("environment"))
            .with_prop("member_kind", json!("env_var"));
        if let Some(init) = env_val.format_value_summary() {
            node = node.with_prop("initializer", json!(init));
        }

        self.add_node_once(node);
        self.add_edge_once(ExtractedEdge::new(
            self.file_id.clone(),
            &member_id,
            RelationshipKind::Contains,
        ));
        self.add_edge_once(
            ExtractedEdge::new(resource_node_id, &member_id, RelationshipKind::DependsOn)
                .with_prop("via", json!("environment.variables"))
                .with_prop("line", json!(line)),
        );
        self.pending_symbols.push(PendingSymbol {
            node_id: member_id,
            references: env_val.collect_references(&short_name),
        });
    }

    fn map_data_block(&mut self, block: &HclBlock) {
        let data_type = block.labels[0].as_str();
        let data_name = block.labels[1].as_str();
        if data_type.is_empty() || data_name.is_empty() {
            return;
        }

        let canonical = format!("data.{data_type}.{data_name}");
        let node_id = ids::symbol_id(self.ctx.file_path, NodeKind::CloudResource, &canonical);
        let classification = classify_resource(data_type);

        let node = ExtractedNode::new(&node_id, NodeKind::CloudResource, &canonical)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language("terraform")
            .with_symbol(&canonical)
            .with_line_range(block.start_line, block.end_line)
            .with_prop("hcl_block", json!("data"))
            .with_prop("resource_type", json!(data_type))
            .with_prop("provider", json!(classification.provider))
            .with_prop("resource_role", json!(classification.resource_role))
            .with_prop("mode", json!("data"));

        self.add_node_once(node);
        self.add_edge_once(ExtractedEdge::new(
            self.file_id.clone(),
            &node_id,
            RelationshipKind::Contains,
        ));
        self.symbols_by_canonical.insert(canonical, node_id.clone());

        let cloud_id = self.ensure_cloud_node(&classification.provider, None, None);
        self.add_edge_once(
            ExtractedEdge::new(&node_id, &cloud_id, RelationshipKind::HostedIn)
                .with_prop("provider", json!(classification.provider))
                .with_prop("line", json!(block.start_line)),
        );

        self.pending_symbols.push(PendingSymbol {
            node_id,
            references: block.collect_references(),
        });
    }

    fn map_provider_block(&mut self, block: &HclBlock) {
        let provider_name = block.labels[0].as_str();
        if provider_name.is_empty() {
            return;
        }
        let region = block
            .find_attribute("region")
            .and_then(|a| a.value.try_get_string_literal());
        let alias = block
            .find_attribute("alias")
            .and_then(|a| a.value.try_get_string_literal());

        let cloud_id = self.ensure_cloud_node(provider_name, region, alias);
        self.add_edge_once(
            ExtractedEdge::new(self.file_id.clone(), &cloud_id, RelationshipKind::UsesCloud)
                .with_prop("provider", json!(provider_name))
                .with_prop("line", json!(block.start_line)),
        );

        let refs = block.collect_references();
        if !refs.is_empty() {
            self.pending_symbols.push(PendingSymbol {
                node_id: cloud_id,
                references: refs,
            });
        }
    }

    fn map_module_block(&mut self, block: &HclBlock) {
        let mod_name = block.labels[0].as_str();
        if mod_name.is_empty() {
            return;
        }
        let canonical = format!("module.{mod_name}");
        let node_id = ids::symbol_id(self.ctx.file_path, NodeKind::Module, mod_name);

        let source = block
            .find_attribute("source")
            .and_then(|a| a.value.try_get_string_literal());
        let version = block
            .find_attribute("version")
            .and_then(|a| a.value.try_get_string_literal());

        let mut node = ExtractedNode::new(&node_id, NodeKind::Module, mod_name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language("terraform")
            .with_symbol(&canonical)
            .with_line_range(block.start_line, block.end_line)
            .with_prop("hcl_block", json!("module"));

        if let Some(src) = source {
            node = node
                .with_prop("source", json!(src))
                .with_prop("is_local_source", json!(is_local_module_source(src)));
            self.add_unresolved_once(
                UnresolvedRef::new(&node_id, src, RelationshipKind::DependsOn)
                    .with_line(block.start_line)
                    .with_prop("via", json!("module.source")),
            );
        }
        if let Some(ver) = version {
            node = node.with_prop("version", json!(ver));
        }

        self.add_node_once(node);
        self.add_edge_once(ExtractedEdge::new(
            self.file_id.clone(),
            &node_id,
            RelationshipKind::Contains,
        ));
        self.symbols_by_canonical.insert(canonical, node_id.clone());

        self.pending_symbols.push(PendingSymbol {
            node_id,
            references: block.collect_references(),
        });
    }

    fn map_variable_block(&mut self, block: &HclBlock) {
        let var_name = block.labels[0].as_str();
        if var_name.is_empty() {
            return;
        }
        let canonical = format!("var.{var_name}");
        let node_id = ids::symbol_id(self.ctx.file_path, NodeKind::Member, var_name);
        let type_text = block
            .find_attribute("type")
            .map(|a| a.value.format_variable_type())
            .unwrap_or_else(|| "any".to_owned());
        let default_summary = block
            .find_attribute("default")
            .and_then(|a| a.value.format_value_summary());

        let mut node = ExtractedNode::new(&node_id, NodeKind::Member, var_name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language("terraform")
            .with_symbol(&canonical)
            .with_line_range(block.start_line, block.end_line)
            .with_prop("hcl_block", json!("variable"))
            .with_prop("member_kind", json!("variable"))
            .with_prop("type", json!(type_text));
        if let Some(def) = default_summary {
            node = node.with_prop("default", json!(def));
        }

        self.add_node_once(node);
        self.add_edge_once(ExtractedEdge::new(
            self.file_id.clone(),
            &node_id,
            RelationshipKind::Contains,
        ));
        self.symbols_by_canonical.insert(canonical, node_id.clone());

        self.pending_symbols.push(PendingSymbol {
            node_id,
            references: block.collect_references(),
        });
    }

    fn map_output_block(&mut self, block: &HclBlock) {
        let out_name = block.labels[0].as_str();
        if out_name.is_empty() {
            return;
        }
        let canonical = format!("output.{out_name}");
        let node_id = ids::symbol_id(self.ctx.file_path, NodeKind::Member, out_name);
        let value_summary = block
            .find_attribute("value")
            .and_then(|a| a.value.format_value_summary());

        let mut node = ExtractedNode::new(&node_id, NodeKind::Member, out_name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language("terraform")
            .with_symbol(&canonical)
            .with_line_range(block.start_line, block.end_line)
            .with_prop("hcl_block", json!("output"))
            .with_prop("member_kind", json!("output"));
        if let Some(val) = value_summary {
            node = node.with_prop("initializer", json!(val));
        }

        self.add_node_once(node);
        self.add_edge_once(ExtractedEdge::new(
            self.file_id.clone(),
            &node_id,
            RelationshipKind::Contains,
        ));
        self.symbols_by_canonical.insert(canonical, node_id.clone());

        self.pending_symbols.push(PendingSymbol {
            node_id,
            references: block.collect_references(),
        });
    }

    fn map_locals_block(&mut self, block: &HclBlock) {
        for attr in &block.attributes {
            if attr.name.is_empty() {
                continue;
            }
            let canonical = format!("local.{}", attr.name);
            let node_id = ids::symbol_id(self.ctx.file_path, NodeKind::Member, &canonical);

            let mut node = ExtractedNode::new(&node_id, NodeKind::Member, &canonical)
                .with_path(self.ctx.file_path)
                .with_file_path(self.ctx.file_path)
                .with_language("terraform")
                .with_symbol(&canonical)
                .with_line_range(attr.line, attr.line)
                .with_prop("hcl_block", json!("locals"))
                .with_prop("member_kind", json!("local"));
            if let Some(init) = attr.value.format_value_summary() {
                node = node.with_prop("initializer", json!(init));
            }

            self.add_node_once(node);
            self.add_edge_once(ExtractedEdge::new(
                self.file_id.clone(),
                &node_id,
                RelationshipKind::Contains,
            ));
            self.symbols_by_canonical.insert(canonical, node_id.clone());

            self.pending_symbols.push(PendingSymbol {
                node_id,
                references: attr.value.collect_references(&attr.name),
            });
        }
    }

    fn map_dependency_block(&mut self, block: &HclBlock) {
        let dep_name = block.labels[0].as_str();
        let canonical = format!("dependency.{dep_name}");
        let node_id = ids::symbol_id(self.ctx.file_path, NodeKind::Type, &canonical);
        let config_path = block
            .find_attribute("config_path")
            .and_then(|a| a.value.try_get_string_literal());

        let mut node = ExtractedNode::new(&node_id, NodeKind::Type, &canonical)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language("terraform")
            .with_symbol(&canonical)
            .with_line_range(block.start_line, block.end_line)
            .with_prop("hcl_block", json!("dependency"));
        if let Some(cp) = config_path {
            node = node.with_prop("config_path", json!(cp));
            self.add_unresolved_once(
                UnresolvedRef::new(&node_id, cp, RelationshipKind::DependsOn)
                    .with_line(block.start_line)
                    .with_prop("via", json!("terragrunt.dependency")),
            );
        }

        self.add_node_once(node);
        self.add_edge_once(ExtractedEdge::new(
            self.file_id.clone(),
            &node_id,
            RelationshipKind::Contains,
        ));
        self.symbols_by_canonical.insert(canonical, node_id.clone());
        self.pending_symbols.push(PendingSymbol {
            node_id,
            references: block.collect_references(),
        });
    }

    fn map_include_block(&mut self, block: &HclBlock) {
        let inc_name = block.labels.first().map_or("root", String::as_str);
        let canonical = format!("include.{inc_name}");
        let node_id = ids::symbol_id(self.ctx.file_path, NodeKind::Type, &canonical);
        let path_summary = block
            .find_attribute("path")
            .and_then(|a| a.value.format_value_summary());

        let mut node = ExtractedNode::new(&node_id, NodeKind::Type, &canonical)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language("terraform")
            .with_symbol(&canonical)
            .with_line_range(block.start_line, block.end_line)
            .with_prop("hcl_block", json!("include"));
        if let Some(p) = path_summary {
            node = node.with_prop("include_path", json!(&p));
            self.add_unresolved_once(
                UnresolvedRef::new(&node_id, p, RelationshipKind::DependsOn)
                    .with_line(block.start_line)
                    .with_prop("via", json!("terragrunt.include")),
            );
        }

        self.add_node_once(node);
        self.add_edge_once(ExtractedEdge::new(
            self.file_id.clone(),
            &node_id,
            RelationshipKind::Contains,
        ));
        self.symbols_by_canonical.insert(canonical, node_id.clone());
        self.pending_symbols.push(PendingSymbol {
            node_id,
            references: block.collect_references(),
        });
    }

    fn map_terraform_block(&mut self, block: &HclBlock) {
        for nested in &block.nested_blocks {
            if nested.header == "required_providers" {
                for attr in &nested.attributes {
                    let mut entries = Vec::new();
                    attr.value.collect_object_entries(&mut entries);
                    let source = entries
                        .iter()
                        .find(|e| e.name == "source")
                        .and_then(|e| e.value.try_get_string_literal())
                        .unwrap_or(&attr.name);
                    let version = entries
                        .iter()
                        .find(|e| e.name == "version")
                        .and_then(|e| e.value.try_get_string_literal());

                    let pkg_id = ids::package_id("terraform", source);
                    let mut pkg_node = ExtractedNode::new(&pkg_id, NodeKind::Package, source)
                        .with_path(self.ctx.file_path)
                        .with_file_path(self.ctx.file_path)
                        .with_language("terraform")
                        .with_prop("ecosystem", json!("terraform"))
                        .with_prop("provider_local_name", json!(attr.name));
                    if let Some(v) = version {
                        pkg_node = pkg_node.with_prop("version", json!(v));
                    }
                    self.add_node_once(pkg_node);
                    self.add_edge_once(
                        ExtractedEdge::new(self.file_id.clone(), &pkg_id, RelationshipKind::DependsOn)
                            .with_prop("via", json!("required_providers"))
                            .with_prop("line", json!(attr.line)),
                    );

                    // Also ensure Cloud node for recognized required providers
                    let cloud_id = self.ensure_cloud_node(&attr.name, None, None);
                    self.add_edge_once(
                        ExtractedEdge::new(self.file_id.clone(), &cloud_id, RelationshipKind::UsesCloud)
                            .with_prop("via", json!("required_providers"))
                            .with_prop("line", json!(attr.line)),
                    );
                }
            }
        }

        let refs = block.collect_references();
        if !refs.is_empty() {
            self.pending_symbols.push(PendingSymbol {
                node_id: self.file_id.clone(),
                references: refs,
            });
        }
    }

    fn map_config_block(&mut self, block: &HclBlock) {
        let refs = block.collect_references();
        if refs.is_empty() {
            return;
        }
        let base_canonical = if block.labels.is_empty() {
            block.header.clone()
        } else {
            format!("{}.{}", block.header, block.labels.join("."))
        };
        let mut canonical = base_canonical.clone();
        let mut node_id = ids::symbol_id(self.ctx.file_path, NodeKind::Member, &canonical);
        if self.seen_nodes.contains(&node_id) {
            canonical = format!("{base_canonical}.L{}", block.start_line);
            node_id = ids::symbol_id(self.ctx.file_path, NodeKind::Member, &canonical);
        }

        let node = ExtractedNode::new(&node_id, NodeKind::Member, &canonical)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language("terraform")
            .with_symbol(&canonical)
            .with_line_range(block.start_line, block.end_line)
            .with_prop("hcl_block", json!(block.header));
        self.add_node_once(node);
        self.add_edge_once(ExtractedEdge::new(
            self.file_id.clone(),
            &node_id,
            RelationshipKind::Contains,
        ));
        self.pending_symbols.push(PendingSymbol {
            node_id,
            references: refs,
        });
    }

    fn map_top_level_attributes(&mut self, attrs: &[HclAttribute]) {
        let lower_path = self.ctx.file_path.to_ascii_lowercase();
        let is_tfvars = lower_path.ends_with(".tfvars") || lower_path.ends_with(".tfvars.json");

        for attr in attrs {
            if !is_tfvars && attr.name == "inputs" {
                let mut entries = Vec::new();
                attr.value.collect_object_entries(&mut entries);
                for entry in entries {
                    let canonical = format!("inputs.{}", entry.name);
                    let node_id = ids::symbol_id(self.ctx.file_path, NodeKind::Member, &canonical);
                    let mut node = ExtractedNode::new(&node_id, NodeKind::Member, &canonical)
                        .with_path(self.ctx.file_path)
                        .with_file_path(self.ctx.file_path)
                        .with_language("terraform")
                        .with_symbol(&canonical)
                        .with_line_range(entry.line, entry.line)
                        .with_prop("hcl_block", json!("inputs"));
                    if let Some(init) = entry.value.format_value_summary() {
                        node = node.with_prop("initializer", json!(init));
                    }
                    self.add_node_once(node);
                    self.add_edge_once(ExtractedEdge::new(
                        self.file_id.clone(),
                        &node_id,
                        RelationshipKind::Contains,
                    ));
                    self.pending_symbols.push(PendingSymbol {
                        node_id,
                        references: entry.value.collect_references(&canonical),
                    });
                }
            }

            let mut refs = attr.value.collect_references(&attr.name);
            if is_tfvars {
                refs.push(HclReference {
                    kind: HclRefKind::Var,
                    target_scope: "var".to_owned(),
                    target_name: attr.name.clone(),
                    attribute: None,
                    line: attr.line,
                    via: "tfvars".to_owned(),
                });
            }
            if refs.is_empty() {
                continue;
            }

            let canonical = if is_tfvars {
                format!("tfvars.{}", attr.name)
            } else {
                attr.name.clone()
            };
            let node_id = ids::symbol_id(self.ctx.file_path, NodeKind::Member, &canonical);
            let mut node = ExtractedNode::new(&node_id, NodeKind::Member, &canonical)
                .with_path(self.ctx.file_path)
                .with_file_path(self.ctx.file_path)
                .with_language("terraform")
                .with_symbol(&canonical)
                .with_line_range(attr.line, attr.line)
                .with_prop("hcl_block", json!(if is_tfvars { "tfvars" } else { "attribute" }));
            if let Some(init) = attr.value.format_value_summary() {
                node = node.with_prop("initializer", json!(init));
            }
            self.add_node_once(node);
            self.add_edge_once(ExtractedEdge::new(
                self.file_id.clone(),
                &node_id,
                RelationshipKind::Contains,
            ));
            self.pending_symbols.push(PendingSymbol {
                node_id,
                references: refs,
            });
        }
    }

    fn wire_references(&mut self) {
        let pending = std::mem::take(&mut self.pending_symbols);
        for sym in pending {
            for r in sym.references {
                if r.is_meta_reference() {
                    continue;
                }

                let canonical = r.canonical_target();
                let rel_kind = if r.via == "tfvars" {
                    RelationshipKind::Configures
                } else if r.via == "depends_on"
                    || matches!(
                        r.kind,
                        HclRefKind::Resource
                            | HclRefKind::Data
                            | HclRefKind::Module
                            | HclRefKind::Dependency
                            | HclRefKind::Include
                    )
                {
                    RelationshipKind::DependsOn
                } else {
                    RelationshipKind::References
                };

                let full_expr = r.full_expression();

                if let Some(target_id) = self.symbols_by_canonical.get(&canonical).cloned() {
                    if target_id != sym.node_id {
                        let mut edge = ExtractedEdge::new(&sym.node_id, &target_id, rel_kind)
                            .with_prop("via", json!(r.via))
                            .with_prop("reference_expression", json!(full_expr))
                            .with_prop("line", json!(r.line));
                        if let Some(attr) = &r.attribute {
                            edge = edge.with_prop("attribute", json!(attr));
                        }
                        self.add_edge_once(edge);
                    }
                } else {
                    let mut uref = UnresolvedRef::new(&sym.node_id, &canonical, rel_kind)
                        .with_line(r.line)
                        .with_prop("via", json!(r.via))
                        .with_prop("reference_expression", json!(full_expr));
                    if let Some(attr) = &r.attribute {
                        uref = uref.with_prop("attribute", json!(attr));
                    }
                    self.add_unresolved_once(uref);
                }
            }
        }
    }
}

fn find_first_string_attr<'a>(block: &'a HclBlock, names: &[&str]) -> Option<&'a str> {
    for &name in names {
        if let Some(val) = block
            .find_attribute(name)
            .and_then(|a| a.value.try_get_string_literal())
            && !val.trim().is_empty() {
                return Some(val);
            }
    }
    None
}
