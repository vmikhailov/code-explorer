//! Pure-Rust parser for AWS CloudFormation & AWS SAM templates (YAML / JSON).
//!
//! Recognizes templates containing `AWSTemplateFormatVersion` or `Transform: AWS::Serverless`
//! and extracts `Resources` (`CloudResource`), DynamoDB tables (`Table`), RDS/Aurora databases
//! (`Database`), SQS/SNS/EventBridge messaging (`Topic`), and SAM/API Gateway HTTP events
//! (`Endpoint`).

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{
    extract_file_node, ids, normalize_http_route, ExtractedEdge, ExtractedNode, LanguageParser,
    ParseContext, ParseResult, ParsedFile,
};
use rustc_hash::FxHashSet;
use serde_json::json;
use serde_yaml::Value;

/// Pure-Rust AWS CloudFormation / SAM parser.
#[derive(Debug, Default, Clone, Copy)]
pub struct CloudFormationParser;

fn is_cfn_path(rel_path: &str) -> bool {
    let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
    let fname = lower.rsplit('/').next().unwrap_or(&lower);
    if fname.ends_with(".template")
        || fname.ends_with(".yaml")
        || fname.ends_with(".yml")
    {
        return true;
    }
    if fname.ends_with(".json") {
        return fname == "template.json"
            || fname.contains("cloudformation")
            || lower.contains("/cloudformation/")
            || lower.contains("/cfn/");
    }
    false
}

impl LanguageParser for CloudFormationParser {
    fn name(&self) -> &'static str {
        "cloudformation"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["template"]
    }

    fn has_path_matcher(&self) -> bool {
        true
    }

    fn matches_path(&self, rel_path: &str) -> bool {
        is_cfn_path(rel_path)
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        // Guard: must look like a CloudFormation / SAM template
        if !ctx.source.contains("AWSTemplateFormatVersion")
            && !ctx.source.contains("AWS::Serverless")
        {
            return Ok(pf);
        }

        let Ok(doc) = serde_yaml::from_str::<Value>(ctx.source) else {
            return Ok(pf);
        };
        let Some(resources) = doc.get("Resources").and_then(Value::as_mapping) else {
            return Ok(pf);
        };

        let file_id = ctx.file_id();
        let project_name = ctx.project_name.unwrap_or(ctx.file_path);
        let mut seen_nodes: FxHashSet<String> = FxHashSet::default();
        let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = FxHashSet::default();

        for (logical_key, res_val) in resources {
            let Some(logical_id) = logical_key.as_str() else {
                continue;
            };
            let Some(res_type) = res_val.get("Type").and_then(Value::as_str) else {
                continue;
            };
            if !res_type.contains("::") {
                continue;
            }

            let props = res_val.get("Properties");
            let cr_id = ids::symbol_id(ctx.file_path, NodeKind::CloudResource, logical_id);
            if seen_nodes.insert(cr_id.clone()) {
                pf.add_node(
                    ExtractedNode::new(&cr_id, NodeKind::CloudResource, logical_id)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language("cloudformation")
                        .with_prop("provider", json!("aws"))
                        .with_prop("resource_type", json!(res_type)),
                );
            }
            add_edge_once(
                &mut pf,
                &mut seen_edges,
                &file_id,
                &cr_id,
                RelationshipKind::Contains,
            );

            // Semantic specialization for well-known AWS resource types
            match res_type {
                "AWS::DynamoDB::Table" | "AWS::DynamoDB::GlobalTable" | "AWS::Serverless::SimpleTable" => {
                    let tbl_name = props
                        .and_then(|p| p.get("TableName"))
                        .and_then(Value::as_str)
                        .unwrap_or(logical_id);
                    let tbl_id = ids::table_id(tbl_name);
                    if seen_nodes.insert(tbl_id.clone()) {
                        pf.add_node(
                            ExtractedNode::new(&tbl_id, NodeKind::Table, tbl_name)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("cloudformation")
                                .with_prop("engine", json!("dynamodb")),
                        );
                    }
                    add_edge_once(&mut pf, &mut seen_edges, &cr_id, &tbl_id, RelationshipKind::Contains);
                }
                "AWS::RDS::DBInstance" | "AWS::RDS::DBCluster" => {
                    let db_name = props
                        .and_then(|p| p.get("DBName").or_else(|| p.get("DBClusterIdentifier")))
                        .and_then(Value::as_str)
                        .unwrap_or(logical_id);
                    let db_id = ids::database_id("rds", db_name);
                    if seen_nodes.insert(db_id.clone()) {
                        pf.add_node(
                            ExtractedNode::new(&db_id, NodeKind::Database, db_name)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("cloudformation"),
                        );
                    }
                    add_edge_once(&mut pf, &mut seen_edges, &cr_id, &db_id, RelationshipKind::Contains);
                }
                "AWS::SQS::Queue" | "AWS::SNS::Topic" | "AWS::Events::EventBus" => {
                    let topic_name = props
                        .and_then(|p| {
                            p.get("QueueName")
                                .or_else(|| p.get("TopicName"))
                                .or_else(|| p.get("Name"))
                        })
                        .and_then(Value::as_str)
                        .unwrap_or(logical_id);
                    let topic_id = ids::topic_id("aws", topic_name);
                    if seen_nodes.insert(topic_id.clone()) {
                        pf.add_node(
                            ExtractedNode::new(&topic_id, NodeKind::Topic, topic_name)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("cloudformation"),
                        );
                    }
                    add_edge_once(&mut pf, &mut seen_edges, &cr_id, &topic_id, RelationshipKind::Contains);
                }
                "AWS::Serverless::Function" => {
                    if let Some(events) = props.and_then(|p| p.get("Events")).and_then(Value::as_mapping) {
                        for (_, ev) in events {
                            let ev_type = ev.get("Type").and_then(Value::as_str).unwrap_or("");
                            if matches!(ev_type, "Api" | "HttpApi")
                                && let Some(ev_props) = ev.get("Properties")
                                && let Some(path) = ev_props.get("Path").and_then(Value::as_str)
                            {
                                let verb = ev_props
                                    .get("Method")
                                    .and_then(Value::as_str)
                                    .unwrap_or("ANY")
                                    .to_ascii_uppercase();
                                let norm = normalize_http_route("", path);
                                let ep_id = ids::endpoint_id(project_name, &verb, &norm);
                                if seen_nodes.insert(ep_id.clone()) {
                                    pf.add_node(
                                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{verb} {norm}"))
                                            .with_path(ctx.file_path)
                                            .with_file_path(ctx.file_path)
                                            .with_language("cloudformation")
                                            .with_prop("http_method", json!(verb))
                                            .with_prop("route", json!(norm)),
                                    );
                                }
                                add_edge_once(&mut pf, &mut seen_edges, &cr_id, &ep_id, RelationshipKind::Exposes);
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        Ok(pf)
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
    fn parses_aws_sam_cloudformation_template() {
        let src = r#"
AWSTemplateFormatVersion: '2010-09-09'
Transform: AWS::Serverless-2016-10-31
Resources:
  OrdersTable:
    Type: AWS::DynamoDB::Table
    Properties:
      TableName: orders-prod
  OrdersQueue:
    Type: AWS::SQS::Queue
    Properties:
      QueueName: orders-events
  GetOrdersFn:
    Type: AWS::Serverless::Function
    Properties:
      Runtime: nodejs20.x
      Events:
        GetApi:
          Type: HttpApi
          Properties:
            Path: /api/orders
            Method: get
"#;
        let ctx = ParseContext::new("infra/template.yaml", src);
        let pf = CloudFormationParser.parse(&ctx).expect("CFN parse");

        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::CloudResource && n.name == "GetOrdersFn"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Table && n.name == "orders-prod"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Topic && n.name == "orders-events"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint && n.name == "GET /api/orders"));
    }
}
