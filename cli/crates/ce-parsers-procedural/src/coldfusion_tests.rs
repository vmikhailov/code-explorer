use super::*;

fn parse_cf(path: &str, src: &str) -> ParsedFile {
    let ctx = ParseContext::new(path, src).with_project("cf-app", "ws:p:cf-app:");
    ColdFusionParser.parse(&ctx).expect("coldfusion parse")
}

#[test]
fn extracts_component_functions_cfquery_cfhttp_cfinclude_and_create_object() {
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
    <cfquery name="qAudit" datasource="AppDB">
        INSERT INTO audit_log (action) VALUES ('read')
    </cfquery>
    <cfhttp url="https://shipping.example.com/rates" method="POST">
    <cfset svc = createObject("component", "services.BillingService")>
    <cfreturn qOrders>
</cffunction>
</cfcomponent>
"##;
    let pf = parse_cf("components/OrderService.cfc", src);

    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "OrderService"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "getOrders"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint && n.name == "POST /OrderService/getOrders"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Query && n.name == "qOrders"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Table && n.name == "orders"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Table && n.name == "customers"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Table && n.name == "audit_log"));
    assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::ReadsFrom));
    assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::WritesTo));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::ExternalService && n.name == "shipping.example.com"));
    assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "helpers/common.cfm"));
    assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::Instantiates && r.target_name == "services.BillingService"));
}
