use super::*;

fn parse_script(path: &str, src: &str) -> ParsedFile {
    let ctx = ParseContext::new(path, src);
    ScriptParser.parse(&ctx).expect("script parse")
}

#[test]
fn extracts_bash_http_db_and_infra_invocations() {
    let src = r#"#!/usr/bin/env bash
source ./common.sh

deploy_all() {
docker build -t app:latest .
kubectl apply -f k8s/
terraform apply -auto-approve
aws s3 cp dist/ s3://my-bucket/
curl -X POST https://hooks.example.com/deploy -d '{"ok":true}'
psql -d appdb -c "INSERT INTO deployments (tag) VALUES ('v1')"
}
"#;
    let pf = parse_script("scripts/deploy.sh", src);

    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "deploy_all"));
    assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "./common.sh"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::ExternalService && n.name == "hooks.example.com"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Database && n.name == "psql"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Query));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Table && n.name == "deployments"));
    for tool in ["docker", "kubectl", "terraform", "aws"] {
        assert!(
            pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::Calls && r.target_name == tool),
            "missing tool {tool}"
        );
    }
}

#[test]
fn extracts_powershell_invoke_rest_method_and_sqlcmd() {
    let src = r#"
Import-Module Az.Accounts

function Sync-Data {
Invoke-RestMethod -Method POST -Uri "https://api.contoso.com/sync"
sqlcmd -S localhost -Q "SELECT * FROM sync_jobs"
az storage blob upload
}
"#;
    let pf = parse_script("scripts/sync.ps1", src);

    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "Sync-Data"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::ExternalService && n.name == "api.contoso.com"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Query));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Table && n.name == "sync_jobs"));
    assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::Calls && r.target_name == "az"));
}
