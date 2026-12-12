//! Tier-2 PHP, Perl, ColdFusion, and ScriptProject tests ported from:
//! - `PhpAndPerlParserTests.cs` (7)
//! - `ColdFusionParserTests.cs` (6)
//! - `ScriptProjectTests.cs` (1)

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use ce_analysis::{AnalysisService, ContextPackRequest, OutputFormat, format_report};
use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_coldfusion::ColdfusionPlatform;
use ce_parser_coldfusion::projects::box_json::BoxJsonParser;
use ce_parser_common::CommonPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_perl::PerlPlatform;
use ce_parser_php::PhpPlatform;
use ce_parser_python::PythonPlatform;
use ce_parser_sdk::{ParseContext as SdkParseContext, ParserRegistry, ProjectParser};
use ce_semantics::coldfusion::ColdfusionSemantics;
use ce_semantics::perl::PerlSemantics;
use ce_semantics::php::PhpSemantics;
use ce_semantics::{
    SemanticFileContext, SemanticsRegistry as CeSemanticsRegistry, parse_file_via_uast,
};
use ce_storage::GraphStore;
use ce_uast::NodePayload;

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
    ce_sem: CeSemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&CommonPlatform);
    parsers.register_platform(&PhpPlatform);
    parsers.register_platform(&PerlPlatform);
    parsers.register_platform(&ColdfusionPlatform);
    parsers.register_platform(&PythonPlatform);
    parsers.register_platform(&JsPlatform);
    let semantics = SemanticsRegistry::with_all_platforms();
    let mut ce_sem = CeSemanticsRegistry::new();
    ce_sem.register_platform(&PhpSemantics);
    ce_sem.register_platform(&PerlSemantics);
    ce_sem.register_platform(&ColdfusionSemantics);
    SharedEnv {
        parsers,
        semantics,
        ce_sem,
    }
});

struct TempWorkspace {
    root: PathBuf,
    db: PathBuf,
}

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        let base = std::env::temp_dir().join(format!(
            "ce2_cs_t2_ppc_{tag}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).expect("create temp ws");
        let db = base.join(".ce_test_graph.db");
        Self { root: base, db }
    }

    fn write(&self, rel: &str, content: &str) {
        let full = self.root.join(rel);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).expect("create parent dirs");
        }
        std::fs::write(full, content).expect("write fixture file");
    }

    fn scan(&self) -> GraphStore {
        let env = &*ENV;
        let mut opts = IndexOptions::new(&self.root, &self.db);
        opts.clear = true;
        IndexerV2::new(&env.parsers, &env.semantics)
            .scan(&opts)
            .unwrap_or_else(|e| panic!("scan failed for {}: {e}", self.root.display()));
        GraphStore::open_read_only(&self.db).expect("open db")
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

struct TempDbFile {
    path: PathBuf,
}

impl TempDbFile {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "ce2_cs_t2_ppc_db_{tag}_{}_{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        Self { path }
    }
}

impl Drop for TempDbFile {
    fn drop(&mut self) {
        for suf in ["", "-wal", "-shm"] {
            let p = PathBuf::from(format!("{}{suf}", self.path.display()));
            let _ = std::fs::remove_file(p);
        }
    }
}

fn scan_dir_to_temp(dir: &Path, tag: &str) -> (TempDbFile, GraphStore) {
    let env = &*ENV;
    let tmp = TempDbFile::new(tag);
    let mut opts = IndexOptions::new(dir, &tmp.path);
    opts.clear = true;
    IndexerV2::new(&env.parsers, &env.semantics)
        .scan(&opts)
        .unwrap_or_else(|e| panic!("scan failed for {}: {e}", dir.display()));
    let store = GraphStore::open_read_only(&tmp.path).expect("open db");
    (tmp, store)
}

fn sample_projects_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .expect("cli root")
        .join("tests")
        .join("SampleProjects")
}

fn str_cell(val: &serde_json::Value) -> String {
    match val {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn query_strings(store: &GraphStore, cypher: &str) -> Vec<String> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect()
}

fn query_pairs(store: &GraphStore, cypher: &str) -> Vec<(String, String)> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
        .iter()
        .map(|r| (str_cell(&r[0]), str_cell(&r[1])))
        .collect()
}

fn query_rows(store: &GraphStore, cypher: &str) -> Vec<Vec<serde_json::Value>> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
}

fn parse_via_uast(rel_path: &str, code: &str) -> ce_semantics::ParsedFile {
    let env = &*ENV;
    let parser = env
        .parsers
        .get_for_path(rel_path)
        .unwrap_or_else(|| panic!("no parser for {rel_path}"));
    let ctx = SdkParseContext::new(rel_path, code).with_registry(&env.parsers);
    let sem_ctx = SemanticFileContext::new(rel_path, code);
    let sem = env.ce_sem.get_or_default(parser.id());
    parse_file_via_uast(parser.as_ref(), sem.as_ref(), &ctx, &sem_ctx).expect("parse via uast")
}

// ============================================================================
// PhpAndPerlParserTests.cs (7)
// ============================================================================

#[test]
fn test_php_file_parser_symfony_doctrine_and_mreg_extracts_endpoints_tables_and_upgrade_risks() {
    let entity_code = r#"<?php
namespace AppBundle\Entity;

use Doctrine\ORM\Mapping as ORM;

/**
 * @ORM\Entity
 * @ORM\Table(name="customer_invoices")
 */
class CustomerInvoice
{
    private $id;
    public function getId() { return $this->id; }
}
"#;
    let controller_code = r#"<?php
namespace AppBundle\Controller;

use Symfony\Bundle\FrameworkBundle\Controller\Controller;
use Symfony\Component\Routing\Annotation\Route;
use Mreg\Request as MregRequest;

/**
 * @Route("/billing")
 */
class BillingController extends Controller
{
    /**
     * @Route("/pay", name="billing_pay", methods={"POST"})
     */
    public function payAction($invoiceItems, $conn, $smarty)
    {
        if (count($invoiceItems) > 0) {
            while (list($k, $v) = each($invoiceItems)) {
                $amount = round($v['price'], 2);
            }
        }

        $rows = $conn->fetchAll("SELECT id, total FROM customer_invoices WHERE status = 'OPEN' GROUP BY account_id");
        $conn->update('customer_payments', array('status' => 'PAID'), array('id' => 1));

        $mreg = new MregRequest();
        $mreg->sendCommand('PayCustomerInvoice');

        return $smarty->display('billing/receipt.tpl');
    }
}
"#;

    let entity = parse_via_uast("CustomerInvoice.php", entity_code);
    assert!(
        entity
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Table && n.name == "customer_invoices"),
        "expected Table customer_invoices, got {:?}",
        entity.nodes
    );

    let ctrl = parse_via_uast("BillingController.php", controller_code);
    let eps: Vec<_> = ctrl
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Endpoint)
        .collect();
    assert!(
        eps.iter().any(|e| {
            e.prop("http_method").and_then(|v| v.as_str()) == Some("POST")
                && e.prop("route").and_then(|v| v.as_str()) == Some("/billing/pay")
        }),
        "expected POST /billing/pay endpoint, got {eps:?}"
    );

    let pay_fn = ctrl
        .nodes
        .iter()
        .find(|n| n.kind == NodeKind::Function && n.name == "payAction")
        .expect("payAction function");
    let complexity = pay_fn
        .prop("cyclomatic_complexity")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    assert!(complexity >= 3, "expected complexity >= 3, got {complexity}");

    let queries: Vec<_> = ctrl
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Query)
        .collect();
    assert!(
        queries.iter().any(|q| {
            q.name.starts_with("SELECT")
                || q.prop("operation").and_then(|v| v.as_str()) == Some("SELECT")
        }),
        "expected SELECT query, got {queries:?}"
    );
    assert!(
        queries.iter().any(|q| {
            q.name.starts_with("UPDATE")
                || q.prop("operation").and_then(|v| v.as_str()) == Some("UPDATE")
        }),
        "expected UPDATE query, got {queries:?}"
    );

    assert!(
        ctrl.unresolved_refs
            .iter()
            .any(|r| r.target_name == "billing/receipt.tpl"),
        "expected Smarty template import billing/receipt.tpl, got {:?}",
        ctrl.unresolved_refs
    );
}

#[test]
fn test_php_file_parser_zend_framework1_and_nette_database_extracts_psr0_and_lineage() {
    let zf_code = r#"<?php
require_once 'Library/Mreg/Request.php';

class Billsys_Model_DbTable_Domains extends Zend_Db_Table_Abstract
{
    protected $_name = 'domains';
}

class Billsys_DomainController extends Zend_Controller_Action
{
    public function renewAction()
    {
        $this->db->table('domain_renewals')->insert(array('domain' => 'example.de'));
        mysql_query("DELETE FROM expired_locks WHERE domain_id = 42");
    }
}
"#;
    let parsed = parse_via_uast("DomainController.php", zf_code);
    let tables: BTreeSet<&str> = parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Table)
        .map(|n| n.name.as_str())
        .collect();
    for expected in ["domains", "domain_renewals", "expired_locks"] {
        assert!(
            tables.contains(expected),
            "expected table `{expected}`, got {tables:?}"
        );
    }

    let eps: Vec<_> = parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Endpoint)
        .collect();
    assert!(
        eps.iter().any(|e| {
            e.prop("route")
                .and_then(|v| v.as_str())
                .is_some_and(|r| r == "/billsys/domain/renew")
        }),
        "expected ZF1 endpoint /billsys/domain/renew, got {eps:?}"
    );
    assert!(
        parsed
            .unresolved_refs
            .iter()
            .any(|r| r.target_name == "Library/Mreg/Request.php"),
        "expected require_once import ref, got {:?}",
        parsed.unresolved_refs
    );
}

#[test]
fn test_perl_file_parser_cron_script_and_package_extracts_dbi_switch_and_ptf_xclient() {
    let perl_code = r#"#!/usr/bin/perl
package DD24::Cron::BillingRenew;

use strict;
use warnings;
use DBI;
use Switch;
use PTF::XClient;
use Mail::Sendmail;

sub process_due_renewals {
    my ($dbh, $mode) = @_;
    switch ($mode) {
        case 'live' {
            my $rows = $dbh->selectall_arrayref(<<SQL);
SELECT subscription_id, customer_id
FROM billing_subscriptions
WHERE next_renewal_date <= NOW()
GROUP BY customer_id
SQL
            $dbh->do("UPDATE billing_subscriptions SET renewal_state = 'LOCKED' WHERE renewal_state = 'DUE'");
            my $xclient = PTF::XClient->new();
            $xclient->send('RenewDomainCommand');
            sendmail(To => 'billing@example.com');
        }
    }
}

1;
"#;
    let parsed = parse_via_uast("cronjobs/billing_renew.pl", perl_code);
    let eps: Vec<_> = parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Endpoint)
        .collect();
    assert!(
        eps.iter().any(|e| {
            e.prop("route")
                .and_then(|v| v.as_str())
                .is_some_and(|r| r.contains("billing_renew.pl"))
        }),
        "expected cron/CLI script endpoint for billing_renew.pl, got {eps:?}"
    );

    let tables: BTreeSet<&str> = parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Table)
        .map(|n| n.name.as_str())
        .collect();
    assert!(
        tables.contains("billing_subscriptions"),
        "expected billing_subscriptions table, got {tables:?}"
    );

    let queries: Vec<_> = parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Query)
        .collect();
    assert!(
        queries.iter().any(|q| {
            q.name.starts_with("SELECT")
                || q.prop("operation").and_then(|v| v.as_str()) == Some("SELECT")
        }),
        "expected SELECT query, got {queries:?}"
    );
    assert!(
        queries.iter().any(|q| {
            q.name.starts_with("UPDATE")
                || q.prop("operation").and_then(|v| v.as_str()) == Some("UPDATE")
        }),
        "expected UPDATE query, got {queries:?}"
    );

    let exts: Vec<_> = parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::ExternalService)
        .collect();
    assert!(
        exts.iter().any(|e| e.name.contains("RenewDomainCommand")),
        "expected MREG/XClient RenewDomainCommand, got {exts:?}"
    );
    assert!(
        exts.iter().any(|e| {
            e.prop("protocol")
                .and_then(|v| v.as_str())
                .is_some_and(|p| p.eq_ignore_ascii_case("SMTP"))
                || e.name.to_ascii_lowercase().contains("smtp")
        }),
        "expected SMTP ExternalService, got {exts:?}"
    );
}

#[test]
fn test_full_workspace_scan_and_context_pack_on_polyglot_php_and_perl() {
    let ws = TempWorkspace::new("polyglot_php_perl");
    ws.write(
        "login/composer.json",
        r#"{
  "name": "rtldev/dd24-login",
  "require": {
    "symfony/symfony": "3.4.49",
    "doctrine/orm": "2.7.5"
  }
}
"#,
    );
    ws.write(
        "login/PaymentService.php",
        r#"<?php
namespace AppBundle\Service;

class PaymentService
{
    public function chargeInvoice($db, $invoiceId)
    {
        $db->update('customer_invoices', array('status' => 'CHARGED'), array('id' => $invoiceId));
    }
}
"#,
    );
    ws.write(
        "login/PaymentController.php",
        r#"<?php
namespace AppBundle\Controller;

use AppBundle\Service\PaymentService;
use Symfony\Component\Routing\Annotation\Route;

class PaymentController
{
    /**
     * @Route("/payment/checkout", methods={"POST"})
     */
    public function checkoutAction($db, $invoiceId)
    {
        $svc = new PaymentService();
        $svc->chargeInvoice($db, $invoiceId);
    }
}
"#,
    );
    ws.write(
        "cronjobs/settle_invoices.pl",
        r#"#!/usr/bin/perl
package DD24::Cron::SettleInvoices;
use strict;
use DBI;

sub run_settlement {
    my ($dbh) = @_;
    my $rows = $dbh->selectall_arrayref("SELECT id FROM customer_invoices WHERE status = 'CHARGED'");
}
"#,
    );

    let store = ws.scan();
    let svc = AnalysisService::new(&store);
    let pack = svc
        .build_task_context_pack(&ContextPackRequest {
            query: "checkoutAction chargeInvoice customer_invoices".to_string(),
            max_anchors: 8,
            include_gates: false,
            gate_rules: Vec::new(),
        })
        .expect("build_task_context_pack");
    let yaml = format_report(&pack, OutputFormat::Yaml).expect("format yaml");
    assert!(yaml.contains("checkoutAction"), "{yaml}");
    assert!(yaml.contains("chargeInvoice"), "{yaml}");
    assert!(yaml.contains("customer_invoices"), "{yaml}");
}

#[test]
fn sample_projects_php_and_perl_full_scan_extracts_projects_endpoints_tables_and_mreg_calls() {
    let root = sample_projects_root();
    let (_tmp_php, php_store) = scan_dir_to_temp(&root.join("php"), "sample_php");
    let php_projects = query_strings(&php_store, "MATCH (p:Project) RETURN p.name");
    assert_eq!(php_projects.len(), 3, "got {php_projects:?}");
    let php_eps = query_strings(&php_store, "MATCH (e:Endpoint) RETURN e.name");
    assert!(php_eps.iter().any(|e| e.contains("/billing/pay")), "{php_eps:?}");
    assert!(
        php_eps.iter().any(|e| e.contains("/billsys/domain/renew")),
        "{php_eps:?}"
    );
    let php_tables: BTreeSet<String> = query_strings(&php_store, "MATCH (t:Table) RETURN t.name")
        .into_iter()
        .collect();
    for t in [
        "customer_invoices",
        "customer_payments",
        "domains",
        "domain_renewals",
        "expired_locks",
    ] {
        assert!(php_tables.contains(t), "missing php table `{t}`, got {php_tables:?}");
    }

    let (_tmp_perl, perl_store) = scan_dir_to_temp(&root.join("perl"), "sample_perl");
    let perl_projects = query_strings(&perl_store, "MATCH (p:Project) RETURN p.name");
    assert_eq!(perl_projects.len(), 2, "got {perl_projects:?}");
    let perl_eps = query_strings(&perl_store, "MATCH (e:Endpoint) RETURN e.name");
    assert!(
        perl_eps.iter().any(|e| e.contains("billing_renew.pl")),
        "{perl_eps:?}"
    );
    let perl_tables: BTreeSet<String> = query_strings(&perl_store, "MATCH (t:Table) RETURN t.name")
        .into_iter()
        .collect();
    for t in ["billing_subscriptions", "mreg_audit_log"] {
        assert!(
            perl_tables.contains(t),
            "missing perl table `{t}`, got {perl_tables:?}"
        );
    }
}

#[test]
fn dd24_monorepo_layout_collapses_deep_mvc_views_perl_modules_and_requirements_subfolder() {
    let ws = TempWorkspace::new("dd24_monorepo");
    ws.write("MANIFEST.md", "# DD24 Repositories\n");
    ws.write(".gitignore", ".DS_Store\n");

    ws.write("rtldev-dd24-login/public/index.php", "<?php echo 'login';");
    ws.write(
        "rtldev-dd24-login/Oauth/Oauth.php",
        "<?php class OauthClient {}",
    );
    ws.write(
        "rtldev-dd24-login/application/modules/v1/views/scripts/dnsrecords/index.phtml",
        "<?php echo $this->domain;",
    );

    ws.write(
        "rtldev-dd24-library-wl/WlHelper.php",
        "<?php class WlHelper {}",
    );
    ws.write(
        "rtldev-dd24-library-wl/3rdParty/Retail/composer.json",
        r#"{"name": "dd24/retail-sdk"}"#,
    );
    ws.write(
        "rtldev-dd24-library-wl/3rdParty/Retail/RetailClient.php",
        "<?php class RetailClient {}",
    );

    ws.write(
        "rtldev-dd24-library-www/WwwRequest.php",
        "<?php class WwwRequest {}",
    );
    ws.write(
        "rtldev-dd24-library-www/js/jquery-ui-1.12.1.custom/package.json",
        r#"{"name": "jquery-ui", "version": "1.12.1"}"#,
    );
    ws.write(
        "rtldev-dd24-library-www/js/jquery-ui-1.12.1.custom/jquery-ui.js",
        "function initUi() {}",
    );

    ws.write(
        "rtldev-dd24-kirby-docker/public/index.php",
        "<?php echo 'kirby';",
    );
    ws.write(
        "rtldev-dd24-kirby-docker/site/controllers/home.php",
        "<?php return function () {};",
    );
    ws.write(
        "rtldev-dd24-kirby-docker/kirby-3.7.1/composer.json",
        r#"{"name": "getkirby/cms"}"#,
    );
    ws.write(
        "rtldev-dd24-kirby-docker/kirby-3.7.1/bootstrap.php",
        "<?php class KirbyApp {}",
    );

    ws.write(
        "rtldev-dd24-cron-docker/requirements/requirements.txt",
        "requests==2.31.0\n",
    );
    ws.write(
        "rtldev-dd24-cron-docker/cronjobs_old/billing/maintain_pos_ek.py",
        "# -*- coding: ISO-8859-1 -*-\rfrom common.CMailHandler import CMailHandler\rfrom db.CDBHandle import CDBHandle\rdef run_pos_ek():\r    return 1\r",
    );
    ws.write(
        "rtldev-dd24-cron-docker/db/CDBHandle.pm",
        "package db::CDBHandle;\n1;\n",
    );
    ws.write(
        "rtldev-dd24-cron-docker/billing/CBilling.pm",
        "package billing::CBilling;\n1;\n",
    );

    ws.write("rtldev-dd24-backend/Dockerfile", "FROM python:3.11\n");
    ws.write(
        "rtldev-dd24-backend/api/handler.py",
        "def handle_backend_api():\n    return True\n",
    );
    ws.write(
        "rtldev-dd24-backend/wsb/worker.py",
        "def work():\n    return True\n",
    );
    ws.write(
        "rtldev-dd24-backend/order/process.py",
        "def process():\n    return True\n",
    );
    ws.write(
        "rtldev-dd24-backend/libs/db/BackendDb.pm",
        "package db::BackendDb;\n1;\n",
    );

    let store = ws.scan();
    let proj_names: BTreeSet<String> = query_strings(&store, "MATCH (p:Project) RETURN p.name")
        .into_iter()
        .collect();
    for expected in [
        "rtldev-dd24-login",
        "rtldev-dd24-library-wl",
        "rtldev-dd24-library-www",
        "rtldev-dd24-kirby-docker",
        "rtldev-dd24-cron-docker",
        "rtldev-dd24-backend",
    ] {
        assert!(
            proj_names.contains(expected),
            "missing project `{expected}`, got {proj_names:?}"
        );
    }
    for noise in [
        "Oauth",
        "public",
        "dnsrecords",
        "requirements",
        "db",
        "billing",
        "Retail",
        "dd24/retail-sdk",
        "kirby-3.7.1",
        "getkirby/cms",
        "site",
        "jquery-ui-1.12.1.custom",
        "jquery-ui",
    ] {
        assert!(
            !proj_names.contains(noise),
            "noise subproject `{noise}` should be collapsed, got {proj_names:?}"
        );
    }

    let fn_names: BTreeSet<String> = query_strings(&store, "MATCH (f:Function) RETURN f.name")
        .into_iter()
        .collect();
    assert!(fn_names.contains("run_pos_ek"), "got {fn_names:?}");
    assert!(fn_names.contains("handle_backend_api"), "got {fn_names:?}");
}

#[test]
fn audit_feedback_ten_points_resolves_factory_calls_constants_lineage_concrete_callers_and_drift() {
    let ws = TempWorkspace::new("audit_10pts");
    ws.write("billing-admin/.git/HEAD", "ref: refs/heads/main\n");
    ws.write(
        "billing-admin/custom_classes/Orders.php",
        r#"<?php
class Orders
{
    const QUERY_ACCOUNT_LIST = 'QueryAccountList';

    public function markPaidByIds($db, $ids)
    {
        $db->query("UPDATE user_balance SET status = 'PAID'");
        WL_Socket_Request::sendCommand(WL_Socket_Request::MREG, self::QUERY_ACCOUNT_LIST);
    }
}
"#,
    );
    ws.write(
        "billing-admin/custom_classes/WL_Db_Pos.php",
        r#"<?php
class WL_Db_Pos
{
    public function updatePosition($db, $id)
    {
        $db->query("UPDATE positions SET state = 'ACTIVE'");
    }
}
"#,
    );
    ws.write(
        "billing-admin/custom_classes/OrderController.php",
        r#"<?php
require_once 'custom_classes/WL_Db_Pos.php';
class OrderController
{
    private $posDb;

    public function init()
    {
        $this->posDb = $this->datasource('dbPos');
    }

    public function approveOrderAction($ids)
    {
        $this->datasource('orders')->markPaidByIds($this->db, $ids);
        $this->posDb->updatePosition($this->db, $ids);
    }
}
"#,
    );
    ws.write(
        "billing-admin/workers/lilith_client.py",
        r#"class LilithClient:
    def dispatch_py2(self, cursor):
        cursor.execute("INSERT INTO command_dispatcher (cmd) VALUES ('py2')")
"#,
    );
    ws.write("socket-daemon/.git/HEAD", "ref: refs/heads/main\n");
    ws.write(
        "socket-daemon/workers/balance_writer.py",
        r#"def sync_balances(cursor):
    cursor.execute("INSERT INTO user_balance (user_id, amount) VALUES (1, 100)")

class LilithClient:
    def dispatch_py3(self, cursor):
        cursor.execute("INSERT INTO command_dispatcher (cmd) VALUES ('py3')")

cursor.execute("UPDATE command_dispatcher SET status = 'DONE'")
"#,
    );

    let store = ws.scan();
    let projs: BTreeSet<String> = query_strings(&store, "MATCH (p:Project) RETURN p.name")
        .into_iter()
        .collect();
    assert!(
        projs.contains("billing-admin") && projs.contains("socket-daemon"),
        "got {projs:?}"
    );

    let svc = AnalysisService::new(&store);
    let lineage = svc
        .inspect_data_lineage("user_balance")
        .expect("inspect_data_lineage user_balance");
    let lineage_yaml = format_report(&lineage, OutputFormat::Yaml).expect("yaml");
    assert!(lineage_yaml.contains("markPaidByIds"), "{lineage_yaml}");
    assert!(lineage_yaml.contains("sync_balances"), "{lineage_yaml}");

    let q_writes = query_rows(
        &store,
        "MATCH (q:Query)-[:WRITES_TO]->(t:Table {name: 'user_balance'}) RETURN count(q)",
    )[0][0]
        .as_i64()
        .unwrap_or(0);
    assert!(q_writes >= 2, "expected >=2 Query WRITES_TO user_balance, got {q_writes}");

    let callers = svc
        .callers("Orders.markPaidByIds", false, 20)
        .expect("callers Orders.markPaidByIds");
    let callers_yaml = format_report(&callers, OutputFormat::Yaml).expect("yaml");
    assert!(callers_yaml.contains("approveOrderAction"), "{callers_yaml}");

    let cmd_lineage = svc
        .inspect_data_lineage("command_dispatcher")
        .expect("inspect_data_lineage command_dispatcher");
    let cmd_yaml = format_report(&cmd_lineage, OutputFormat::Yaml).expect("yaml");
    assert!(cmd_yaml.contains("dispatch_py2"), "{cmd_yaml}");
    assert!(cmd_yaml.contains("dispatch_py3"), "{cmd_yaml}");
}

// ============================================================================
// ColdFusionParserTests.cs (6)
// ============================================================================

#[test]
fn test_coldfusion_project_parser_application_cfc_detection() {
    let app_cfc = r#"component {
    this.name = "NSAProd v2.0";
    this.datasource = 'NSA_Integrated';
    this.sessionManagement = true;
}
"#;
    let parser = BoxJsonParser;
    let ctx = SdkParseContext::new("Application.cfc", app_cfc);
    let (arena, root) = parser
        .parse_manifest_to_uast(&ctx)
        .expect("parse Application.cfc");
    let mut proj_name = String::new();
    let mut props = Vec::new();
    arena.walk_preorder_pruning(root, |id| {
        if let Some(node) = arena.get(id) {
            match &node.payload {
                NodePayload::ProjectDeclaration { name, .. } => {
                    proj_name = arena.slice_trimmed(*name, app_cfc).to_owned();
                }
                NodePayload::BuildProperty { key, value } => {
                    props.push((
                        arena.slice_trimmed(*key, app_cfc).to_owned(),
                        arena.slice_trimmed(*value, app_cfc).to_owned(),
                    ));
                }
                _ => {}
            }
        }
        true
    });
    assert_eq!(proj_name, "NSAProd");
    assert!(
        props
            .iter()
            .any(|(k, v)| k == "datasource" && v == "NSA_Integrated"),
        "expected datasource NSA_Integrated, got {props:?}"
    );
}

#[test]
fn test_coldfusion_project_parser_application_cfm_detection() {
    let app_cfm = r#"<cfapplication name="LegacyColdFusionApp" sessionmanagement="Yes" />"#;
    let parser = BoxJsonParser;
    let ctx = SdkParseContext::new("Application.cfm", app_cfm);
    let (arena, root) = parser
        .parse_manifest_to_uast(&ctx)
        .expect("parse Application.cfm");
    let mut proj_name = String::new();
    arena.walk_preorder_pruning(root, |id| {
        if let Some(node) = arena.get(id)
            && let NodePayload::ProjectDeclaration { name, .. } = &node.payload
        {
            proj_name = arena.slice_trimmed(*name, app_cfm).to_owned();
        }
        true
    });
    assert_eq!(proj_name, "LegacyColdFusionApp");
}

#[test]
fn test_coldfusion_project_parser_directory_fallback() {
    let ws = TempWorkspace::new("cf_fallback");
    ws.write("legacy-cf-app/index.cfm", "<h1>Hello World</h1>");
    let store = ws.scan();
    let projs = query_strings(&store, "MATCH (p:Project) RETURN p.name");
    assert!(
        projs.iter().any(|p| p == "legacy-cf-app"),
        "expected legacy-cf-app project, got {projs:?}"
    );
}

#[test]
fn test_coldfusion_file_parser_tag_based_components_endpoints_and_queries() {
    let code = r##"<cfcomponent name="UserService" extends="BaseService">
    <cffunction name="getUser" access="remote" returntype="struct">
        <cfargument name="id" type="numeric" required="true">
        <cfquery name="qUser" datasource="NSA_Integrated">
            SELECT id, username, email FROM Users WHERE id = <cfqueryparam value="#arguments.id#" cfsqltype="cf_sql_integer">
        </cfquery>
        <cfreturn qUser>
    </cffunction>

    <cffunction name="notifyUser" access="public">
        <cfhttp url="https://api.notifications.com/v1/send" method="POST">
            <cfhttpparam type="body" value="{'msg':'hello'}">
        </cfhttp>
    </cffunction>
</cfcomponent>
"##;
    let parsed = parse_via_uast("UserService.cfc", code);
    let comp = parsed
        .nodes
        .iter()
        .find(|n| n.kind == NodeKind::Type && n.name == "UserService")
        .expect("UserService Type");
    assert!(
        parsed.unresolved_refs.iter().any(|r| {
            r.from_id == comp.id
                && r.kind == RelationshipKind::InheritsFrom
                && r.target_name == "BaseService"
        }),
        "expected BaseService inheritance, got {:?}",
        parsed.unresolved_refs
    );
    assert!(
        parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Function && n.name == "getUser")
    );
    assert!(parsed.nodes.iter().any(|n| {
        n.kind == NodeKind::Endpoint
            && n.prop("route")
                .and_then(|v| v.as_str())
                .is_some_and(|r| r.eq_ignore_ascii_case("/UserService/getUser"))
    }));
    assert!(parsed.nodes.iter().any(|n| {
        n.kind == NodeKind::Database && n.name == "NSA_Integrated"
    }));
    assert!(parsed.nodes.iter().any(|n| {
        n.kind == NodeKind::Table && n.name.eq_ignore_ascii_case("Users")
    }));
    assert!(parsed.nodes.iter().any(|n| {
        n.kind == NodeKind::ExternalService
            && n.name.contains("api.notifications.com")
    }));
}

#[test]
fn test_coldfusion_file_parser_script_based_components_and_soap() {
    let code = r#"component extends="BaseService" {
    remote function getOrder(numeric orderId) {
        var q = queryExecute("SELECT order_id, total, status FROM orders WHERE order_id = :orderId", { orderId: arguments.orderId }, { datasource: "OrdersDb" });
        return q;
    }

    public function syncShipping() {
        var ws = createObject("webservice", "https://soap.shipping.com/v2/service?wsdl");
        return ws.getStatus();
    }
}
"#;
    let parsed = parse_via_uast("OrderService.cfc", code);
    assert!(
        parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Type && n.name == "OrderService")
    );
    assert!(parsed.nodes.iter().any(|n| {
        n.kind == NodeKind::Endpoint
            && n.prop("route")
                .and_then(|v| v.as_str())
                .is_some_and(|r| r.eq_ignore_ascii_case("/OrderService/getOrder"))
    }));
    assert!(
        parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Database && n.name == "OrdersDb")
    );
    assert!(
        parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Table && n.name.eq_ignore_ascii_case("orders"))
    );
    assert!(parsed.nodes.iter().any(|n| {
        n.kind == NodeKind::ExternalService && n.name.contains("soap.shipping.com")
    }));
}

#[test]
fn test_coldfusion_file_parser_stored_procedures_and_inclusions() {
    let code = r#"<cfinclude template="shared/header.cfm">
<cfstoredproc procedure="usp_CalculateTaxes" datasource="TaxDb">
    <cfprocparam type="in" value="123">
</cfstoredproc>
<cfset auditObj = createObject("component", "cfc.AuditLogger")>
"#;
    let parsed = parse_via_uast("process.cfm", code);
    assert!(parsed.nodes.iter().any(|n| {
        n.kind == NodeKind::Endpoint
            && n.prop("http_method").and_then(|v| v.as_str()) == Some("GET")
    }));
    assert!(
        parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Database && n.name == "TaxDb")
    );
    assert!(
        parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Procedure && n.name == "usp_CalculateTaxes")
    );
    assert!(
        parsed
            .unresolved_refs
            .iter()
            .any(|r| r.target_name == "shared/header.cfm"),
        "expected cfinclude ref, got {:?}",
        parsed.unresolved_refs
    );
    assert!(
        parsed
            .var_bindings
            .iter()
            .any(|(_, ty)| ty == "cfc.AuditLogger")
            || parsed
                .unresolved_refs
                .iter()
                .any(|r| r.target_name == "cfc.AuditLogger"),
        "expected cfc.AuditLogger binding/ref"
    );
}

// ============================================================================
// ScriptProjectTests.cs (1)
// ============================================================================

#[test]
fn test_script_project_loose_scripts_detected_and_functions_have_valid_declared_in() {
    let ws = TempWorkspace::new("script_proj");
    ws.write(
        "scripts/lineage_viewer.py",
        "\ndef render_graph(data):\n    pass\n\ndef export_json(graph):\n    pass\n",
    );
    ws.write(
        "scripts/helpers/util.py",
        "\ndef format_table(name):\n    pass\n\ndef sanitize_input(val):\n    pass\n",
    );

    let store = ws.scan();
    let projs = query_pairs(
        &store,
        "MATCH (p:Project) RETURN p.name, p.project_type",
    );
    assert_eq!(projs.len(), 1, "expected 1 ScriptProject, got {projs:?}");
    assert_eq!(projs[0].0, "scripts");

    let fn_rows = query_pairs(
        &store,
        "MATCH (fn:Function)-[:DECLARED_IN]->(f:File) RETURN fn.name, f.path",
    );
    assert_eq!(fn_rows.len(), 4, "expected 4 functions with DECLARED_IN, got {fn_rows:?}");
    assert!(
        fn_rows
            .iter()
            .any(|(fn_name, fpath)| fn_name == "format_table"
                && fpath == "scripts/helpers/util.py"),
        "got {fn_rows:?}"
    );

    let paths = ce_server::workspace::WorkspacePaths {
        root: ws.root.clone(),
        db_path: ws.db.clone(),
    };
    let outline_res = ce_server::handlers_extended::get_file_outline(
        &store,
        &paths,
        "scripts/helpers/util.py",
    );
    let outline_yaml = outline_res
        .content
        .iter()
        .map(|c| match c {
            ce_server::protocol::ContentBlock::Text { text } => text.as_str(),
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(outline_yaml.contains("format_table"), "{outline_yaml}");
    assert!(outline_yaml.contains("sanitize_input"), "{outline_yaml}");
}
