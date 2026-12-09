//! Pure in-memory `&str -> (UastArena, NodeId)` fixture tests for `ce-parser-coldfusion` (zero `std::fs`).

use ce_parser_coldfusion::ColdfusionPlatform;
use ce_parser_coldfusion::files::coldfusion;
use ce_parser_coldfusion::projects::box_json;
use ce_parser_common::CommonPlatform;
use ce_parser_sdk::{FileParser, ParseContext, ParserRegistry, ProjectParser};
use ce_uast::{DependencyScope, NodePayload, ProjectRoleHint};

#[test]
fn coldfusion_emits_component_functions_queries_http_includes_and_create_object() {
    let src = r##"
<cfcomponent extends="BaseService">
<cffunction name="getOrders" access="remote">
    <cfinclude template="helpers/common.cfm">
    <cfquery name="qOrders" datasource="AppDB">
        SELECT o.id, c.name
        FROM orders o
        JOIN customers c ON c.id = o.customer_id
        WHERE o.id = <cfqueryparam value="#arguments.id#" cfsqltype="cf_sql_integer">
    </cfquery>
    <cfhttp url="https://shipping.example.com/rates" method="POST">
    <cfset svc = createObject("component", "services.BillingService")>
    <cfreturn qOrders>
</cffunction>
</cfcomponent>
"##;
    let ctx = ParseContext::new("components/OrderService.cfc", src);
    let (arena, root) = coldfusion::ColdfusionParser
        .parse_to_uast(&ctx)
        .expect("parse ColdFusion");

    assert_eq!(arena.all_types.len(), 1);
    assert_eq!(arena.all_functions.len(), 1);
    assert_eq!(arena.all_imports.len(), 1);
    assert_eq!(arena.all_calls.len(), 1);

    let mut has_cfquery = false;
    let mut has_cfhttp = false;
    let mut has_sql = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::UiElement { tag_name, .. } => {
                    let t = arena.slice_trimmed(*tag_name, src);
                    if t == "cfquery" {
                        has_cfquery = true;
                    }
                    if t == "cfhttp" {
                        has_cfhttp = true;
                    }
                }
                NodePayload::SqlStatement { .. } => {
                    has_sql = true;
                }
                _ => {}
            }
        }
        true
    });
    assert!(has_cfquery && has_cfhttp && has_sql);
}

#[test]
fn box_json_and_application_cfc_emit_project_uast() {
    let box_src = r#"{
  "name": "OrderPortal",
  "slug": "order-portal",
  "version": "1.2.0",
  "dependencies": {
    "coldbox": "^7.0.0",
    "qb": "^11.0.0"
  },
  "devDependencies": {
    "testbox": "^5.0.0"
  }
}"#;
    let (arena, root) = box_json::BoxJsonParser
        .parse_manifest_to_uast(&ParseContext::new("box.json", box_src))
        .expect("parse box.json");

    let mut found_proj = false;
    let mut found_coldbox = false;
    let mut found_testbox = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::ProjectDeclaration {
                    name, role_hint, ..
                } => {
                    assert_eq!(arena.slice_trimmed(*name, box_src), "OrderPortal");
                    assert_eq!(*role_hint, ProjectRoleHint::Service);
                    found_proj = true;
                }
                NodePayload::PackageDependency { name, scope, .. } => {
                    let pkg = arena.slice_trimmed(*name, box_src);
                    if pkg == "coldbox" && *scope == DependencyScope::Runtime {
                        found_coldbox = true;
                    }
                    if pkg == "testbox" && *scope == DependencyScope::Dev {
                        found_testbox = true;
                    }
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_proj && found_coldbox && found_testbox);

    let app_cfc = "component {\n  this.name = \"OrdersApp\";\n  this.datasource = \"OrdersDB\";\n}\n";
    let (aa, aroot) = box_json::BoxJsonParser
        .parse_manifest_to_uast(&ParseContext::new("Application.cfc", app_cfc))
        .expect("parse Application.cfc");
    let mut found_app = false;
    aa.walk_preorder_pruning(aroot, |id| {
        if let Some(n) = aa.get(id)
            && let NodePayload::ProjectDeclaration { name, .. } = &n.payload
        {
            assert_eq!(aa.slice_trimmed(*name, app_cfc), "OrdersApp");
            found_app = true;
        }
        true
    });
    assert!(found_app);
}

#[test]
fn preferred_parsers_all_resolve_in_registry() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    reg.register_platform(&ColdfusionPlatform);
    for pp in reg.all_project_parsers() {
        for &pid in pp.preferred_parsers() {
            assert!(
                reg.get_file_parser(pid).is_some(),
                "ProjectParser '{}' references unregistered preferred ParserId '{}'",
                pp.id(),
                pid
            );
        }
    }
}
