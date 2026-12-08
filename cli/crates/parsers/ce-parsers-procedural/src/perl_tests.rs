use super::*;

fn parse_perl(path: &str, src: &str) -> ParsedFile {
    let ctx = ParseContext::new(path, src).with_project("perl-app", "ws:p:perl-app:");
    PerlParser.parse(&ctx).expect("perl parse")
}

#[test]
fn extracts_globals_routes_dbi_and_http_clients() {
    let src = r#"
package MyApp::Controller::Orders;
use strict;
use warnings;
use base 'MyApp::Controller::Base';
use DBI;
use HTTP::Tiny;

our $VERSION = '1.0';
my %CACHE;

sub list_orders :Path('/api/orders') {
my ($self, $dbh) = @_;
my $rows = $dbh->selectall_arrayref("SELECT id, total FROM orders WHERE active = 1");
$dbh->do("INSERT INTO order_audit (event) VALUES ('listed')");
my $http = HTTP::Tiny->new();
$http->get('https://billing.example.com/status');
return $rows;
}

$r->post('/mojo/checkout');
get '/dancer/health' => sub { return 'ok'; };
"#;
    let pf = parse_perl("lib/MyApp/Controller/Orders.pm", src);

    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "MyApp::Controller::Orders"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Member && n.name == "$VERSION"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Member && n.name == "%CACHE"));
    assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::InheritsFrom && r.target_name == "MyApp::Controller::Base"));
    // Catalyst, Mojolicious, Dancer endpoints
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint && n.name == "REQUEST /api/orders"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint && n.name == "POST /mojo/checkout"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint && n.name == "GET /dancer/health"));
    // DBI Query + Tables
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Database && n.name == "DBI"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Query));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Table && n.name == "orders"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Table && n.name == "order_audit"));
    assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::ReadsFrom));
    assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::WritesTo));
    // HTTP::Tiny ExternalService
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::ExternalService && n.name == "billing.example.com"));
}
