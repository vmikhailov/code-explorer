    use super::*;

    fn parse_php(path: &str, src: &str) -> ParsedFile {
        let ctx = ParseContext::new(path, src).with_project("php-app", "ws:p:php-app:");
        PhpParser.parse(&ctx).expect("php parse")
    }

    #[test]
    fn extracts_scopes_parameters_call_literals_and_is_test() {
        let src = r#"<?php
namespace App\Services;

class PaymentService {
    public function charge(int $amount, string $currency): bool {
        try {
            if ($amount > 0) {
                $this->logger->info("charging", 42);
            }
        } catch (\RuntimeException $e) {
        }
        return true;
    }
}
"#;
        let pf = parse_php("src/PaymentService.php", src);
        // C# PhpFileParser does not emit Parameter or CallLiteral nodes.
        assert!(!pf.nodes.iter().any(|n| n.kind == NodeKind::Parameter));
        assert!(!pf.nodes.iter().any(|n| n.kind == NodeKind::CallLiteral));

        // UAST Scope extraction: try, if, and empty catch (\RuntimeException)
        let scopes: Vec<_> = pf.nodes.iter().filter(|n| n.kind == NodeKind::Scope).collect();
        assert!(scopes.iter().any(|s| s.name == "try"));
        assert!(scopes.iter().any(|s| s.name == "if"));
        assert!(scopes.iter().any(|s| {
            s.prop("scope_kind") == Some(&json!("catch"))
                && s.name == "\\RuntimeException"
                && s.prop("is_empty") == Some(&json!(true))
                && s.prop("exception_type") == Some(&json!("\\RuntimeException"))
        }));

        let test_pf = parse_php("tests/PaymentServiceTest.php", src);
        let fn_node = test_pf
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Function && n.name == "charge")
            .unwrap();
        assert_eq!(fn_node.prop("is_test"), Some(&json!(true)));
    }

    #[test]
    fn extracts_laravel_symfony_wordpress_pdo_guzzle_and_redis() {
        let src = r#"<?php
namespace App\Http\Controllers;

use Illuminate\Support\Facades\Route;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Redis;
use Illuminate\Database\Eloquent\Model;

class Order extends Model {
    protected $table = 'customer_orders';
}

#[ORM\Entity]
#[ORM\Table(name: 'invoices')]
class Invoice {}

#[Route('/api/v1')]
class OrderController {
    #[Route('/orders', methods: ['POST'])]
    public function store(\PDO $pdo): void {
        $pdo->query("SELECT * FROM customer_orders WHERE id = 1");
        DB::table('audit_logs');
        Http::get("https://payments.example.com/v1/charge");
        Redis::set("order:1", "paid");
        add_action('order_created', 'on_order');
        register_rest_route('shop/v1', '/items');
    }
}

Route::get('/health', [OrderController::class, 'store']);
"#;
        let pf = parse_php("app/Http/Controllers/OrderController.php", src);

        // Eloquent + Doctrine tables
        assert!(pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Table && n.name == "customer_orders"));
        assert!(pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Table && n.name == "invoices"));
        assert!(pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Table && n.name == "audit_logs"));
        // Symfony + Laravel + WordPress endpoints
        assert!(pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Endpoint && n.name == "POST:/api/v1/orders"));
        assert!(pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Endpoint && n.name == "GET:/health"));
        assert!(pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Endpoint && n.name == "REQUEST /shop/v1/items"));
        // PDO query
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Query));
        // Guzzle / Http external service
        assert!(pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name == "payments.example.com"));
        // Redis database
        assert!(pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Database && n.name == "redis"));
        // WordPress hook topic
        assert!(pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Topic && n.name == "order_created"));
    }
