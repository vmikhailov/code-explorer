
//! Declarative library, framework, and cloud SDK semantic extensions for Go (`.go`).
//!
//! Ports all Go library parsers from `CodeExplorer.Parsers.Go/Libraries/` into a single
//! `LazyLock`-cached [`ExtensionRegistry`] plus [`apply_go_special_semantics`] for
//! Go-specific patterns (gRPC server/client registration, ConnectRPC/Twirp, GraphQL/gqlgen,
//! WebSocket upgrades, Cobra/CLI entry points, Uber Fx/Wire DI, GORM `Table()` / `Model()`,
//! and Sarama Kafka composite-literal topics).

mod catalog_1;
mod catalog_2;

use std::sync::LazyLock;

use ce_parsers_shared::{
    CallSite, DataStoreRule, DeclarativeExtension, ExtensionRegistry, ExtractedEdge, ExtractedNode,
    HttpRouteRule, MessagingRule, NodeKind, OutboundHttpRule, ParsedFile, RelationshipKind,
    SemanticContext, SqlSinkRule, UnresolvedRef, emit_external_service_call, ids,
};
use serde_json::json;

static GO_EXTENSION_REGISTRY: LazyLock<ExtensionRegistry> = LazyLock::new(build_go_extensions);

/// Returns the lazily initialized, O(1)-indexed Go semantic extension registry.
#[inline]
pub fn go_extension_registry() -> &'static ExtensionRegistry {
    &GO_EXTENSION_REGISTRY
}

fn build_go_extensions() -> ExtensionRegistry {
    let mut specs = Vec::new();
    specs.extend(catalog_1::specs());
    specs.extend(catalog_2::specs());
    ExtensionRegistry::new(specs)
}

/// Applies Go-specific framework/library semantics that go beyond flat declarative rules:
/// - gRPC (`google.golang.org/grpc`, `grpc-gateway`) server registrations & client constructors
/// - ConnectRPC & Twirp (`New<Service>Handler`, `New<Service>Server`, `New<Service>Client`)
/// - gqlgen / GraphQL (`handler.NewDefaultServer`, `handler.New`)
/// - WebSocket upgrades (`Upgrade`, `Accept`)
/// - go-zero / go-kit / Kratos (`AddRoutes`, `MustNewServer`, `MustNewClient`)
/// - Cobra / urfave/cli `EntryPoint` (`Execute`, `Run`)
/// - Uber Fx & Google Wire DI (`fx.Provide`, `fx.Invoke`, `wire.Build`, `wire.NewSet`)
/// - GORM `Table("users")` explicit table extraction
/// - Sarama Kafka `ProducerMessage{Topic: "..."}` topic extraction
pub fn apply_go_special_semantics(
    calls: &[CallSite<'_>],
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
) {
    if ctx.is_test || calls.is_empty() {
        return;
    }

    let has_grpc = ctx.matches_any_pattern(&[
        "google.golang.org/grpc*",
        "github.com/grpc-ecosystem/grpc-gateway*",
    ]);
    let has_connect = ctx.matches_any_pattern(&[
        "connectrpc.com/connect*",
        "github.com/bufbuild/connect-go*",
        "github.com/twitchtv/twirp*",
    ]);
    let has_graphql = ctx.matches_any_pattern(&[
        "github.com/99designs/gqlgen*",
        "github.com/graphql-go/graphql*",
        "github.com/graph-gophers/graphql-go*",
    ]);
    let has_ws = ctx.matches_any_pattern(&[
        "github.com/gorilla/websocket*",
        "github.com/centrifugal/centrifuge*",
        "nhooyr.io/websocket*",
        "github.com/coder/websocket*",
    ]);
    let has_cobra = ctx.matches_any_pattern(&[
        "github.com/spf13/cobra*",
        "github.com/urfave/cli*",
    ]);
    let has_di = ctx.matches_any_pattern(&[
        "go.uber.org/fx*",
        "github.com/google/wire*",
        "github.com/samber/do*",
        "go.uber.org/dig*",
    ]);
    let has_gorm = ctx.matches_any_pattern(&["gorm.io/gorm*", "github.com/jinzhu/gorm*"]);
    let has_sarama =
        ctx.matches_any_pattern(&["github.com/IBM/sarama*", "github.com/Shopify/sarama*"]);
    let has_go_zero = ctx.matches_any_pattern(&["github.com/zeromicro/go-zero*"]);

    for call in calls {
        // 1. gRPC Server Registration & Client Constructors
        if has_grpc {
            if call.method.starts_with("Register") && call.method.ends_with("Server") {
                let svc = &call.method["Register".len()..call.method.len() - "Server".len()];
                if !svc.is_empty() {
                    let route = format!("/{svc}");
                    let ep_id = ids::endpoint_id(ctx.project_name, "RPC", &route);
                    pf.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("RPC {route}"))
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("go")
                            .with_prop("protocol", json!("gRPC"))
                            .with_prop("grpc_service", json!(svc))
                            .with_prop("route", json!(route))
                            .with_prop("line", json!(call.line)),
                    );
                    pf.add_edge(ExtractedEdge::new(
                        &call.enclosing_id,
                        &ep_id,
                        RelationshipKind::Exposes,
                    ));
                }
            } else if call.method.starts_with("Register") && call.method.ends_with("HandlerFromEndpoint") {
                let svc = &call.method["Register".len()..call.method.len() - "HandlerFromEndpoint".len()];
                if !svc.is_empty() {
                    let route = format!("/{svc}");
                    let ep_id = ids::endpoint_id(ctx.project_name, "GRPC-GW", &route);
                    pf.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("GRPC-GW {route}"))
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("go")
                            .with_prop("protocol", json!("gRPC-Gateway"))
                            .with_prop("grpc_service", json!(svc))
                            .with_prop("route", json!(route))
                            .with_prop("line", json!(call.line)),
                    );
                    pf.add_edge(ExtractedEdge::new(
                        &call.enclosing_id,
                        &ep_id,
                        RelationshipKind::Exposes,
                    ));
                }
            } else if call.method.starts_with("New") && call.method.ends_with("Client") && call.method.len() > "NewClient".len() {
                let svc = &call.method["New".len()..call.method.len() - "Client".len()];
                if !svc.is_empty() {
                    emit_external_service_call(
                        pf,
                        ctx.file_path,
                        &call.enclosing_id,
                        svc,
                        "GRPC",
                        &format!("grpc://{svc}"),
                        call.line,
                    );
                }
            }
        }

        // 2. ConnectRPC & Twirp
        if has_connect && call.method.starts_with("New") {
            if call.method.ends_with("Handler") || call.method.ends_with("Server") {
                let svc = &call.method["New".len()..];
                let route = format!("/{svc}");
                let ep_id = ids::endpoint_id(ctx.project_name, "GRPC", &route);
                pf.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("GRPC {route}"))
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language("go")
                        .with_prop("protocol", json!("ConnectRPC"))
                        .with_prop("route", json!(route))
                        .with_prop("line", json!(call.line)),
                );
                pf.add_edge(ExtractedEdge::new(
                    &call.enclosing_id,
                    &ep_id,
                    RelationshipKind::Exposes,
                ));
            } else if call.method.ends_with("Client") && call.method.len() > "NewClient".len() {
                let svc = &call.method["New".len()..];
                emit_external_service_call(
                    pf,
                    ctx.file_path,
                    &call.enclosing_id,
                    svc,
                    "GRPC",
                    &format!("grpc://{svc}"),
                    call.line,
                );
            }
        }

        // 3. gqlgen / GraphQL
        if has_graphql && matches!(call.method, "NewDefaultServer" | "New" | "MustParseSchema") {
            let ep_id = ids::endpoint_id(ctx.project_name, "GRAPHQL", "/graphql");
            pf.add_node(
                ExtractedNode::new(&ep_id, NodeKind::Endpoint, "GRAPHQL /graphql")
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("go")
                    .with_prop("protocol", json!("GraphQL"))
                    .with_prop("route", json!("/graphql"))
                    .with_prop("line", json!(call.line)),
            );
            pf.add_edge(ExtractedEdge::new(
                &call.enclosing_id,
                &ep_id,
                RelationshipKind::Exposes,
            ));
        }

        // 4. WebSocket upgrades
        if has_ws && matches!(call.method, "Upgrade" | "Accept") {
            let ep_id = ids::endpoint_id(ctx.project_name, "WS", "/ws");
            pf.add_node(
                ExtractedNode::new(&ep_id, NodeKind::Endpoint, "WS /ws")
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("go")
                    .with_prop("protocol", json!("WebSocket"))
                    .with_prop("route", json!("/ws"))
                    .with_prop("line", json!(call.line)),
            );
            pf.add_edge(ExtractedEdge::new(
                &call.enclosing_id,
                &ep_id,
                RelationshipKind::Exposes,
            ));
        }

        // 5. go-zero routes & zRPC
        if has_go_zero {
            if matches!(call.method, "AddRoutes" | "AddRoute") {
                let ep_id = ids::endpoint_id(ctx.project_name, "REST", "/go-zero/routes");
                pf.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::Endpoint, "REST /go-zero/routes")
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language("go")
                        .with_prop("framework", json!("go-zero"))
                        .with_prop("line", json!(call.line)),
                );
                pf.add_edge(ExtractedEdge::new(
                    &call.enclosing_id,
                    &ep_id,
                    RelationshipKind::Exposes,
                ));
            } else if call.method == "MustNewServer"
                && call.receiver.to_ascii_lowercase().contains("zrpc")
            {
                let ep_id = ids::endpoint_id(ctx.project_name, "GRPC", "/zrpc");
                pf.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::Endpoint, "GRPC /zrpc")
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language("go")
                        .with_prop("protocol", json!("gRPC"))
                        .with_prop("framework", json!("go-zero"))
                        .with_prop("line", json!(call.line)),
                );
                pf.add_edge(ExtractedEdge::new(
                    &call.enclosing_id,
                    &ep_id,
                    RelationshipKind::Exposes,
                ));
            }
        }

        // 6. Cobra / urfave/cli EntryPoint
        if has_cobra && matches!(call.method, "Execute" | "ExecuteContext" | "Run") {
            let ep_id = ids::entrypoint_id(ctx.project_name, "cli-command", ctx.file_path);
            pf.add_node(
                ExtractedNode::new(&ep_id, NodeKind::EntryPoint, format!("cli:{}", call.method))
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("go")
                    .with_prop("kind", json!("cli"))
                    .with_prop("line", json!(call.line)),
            );
            pf.add_edge(ExtractedEdge::new(
                &call.enclosing_id,
                &ep_id,
                RelationshipKind::HasEntrypoint,
            ));
        }

        // 7. Uber Fx & Google Wire DI
        if has_di
            && matches!(call.method, "Provide" | "Invoke" | "Build" | "NewSet")
            && (call.receiver.to_ascii_lowercase().contains("fx")
                || call.receiver.to_ascii_lowercase().contains("wire")
                || call.receiver.to_ascii_lowercase().contains("do")
                || call.receiver.to_ascii_lowercase().contains("dig"))
        {
            for arg in &call.args {
                let raw = arg.raw.trim();
                if !raw.is_empty()
                    && !raw.starts_with('"')
                    && !raw.starts_with('`')
                    && raw
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
                {
                    let target = raw.rsplit('.').next().unwrap_or(raw);
                    pf.add_unresolved(
                        UnresolvedRef::new(&call.enclosing_id, target, RelationshipKind::DependsOn)
                            .with_line(call.line),
                    );
                }
            }
        }

        // 8. GORM explicit `Table("users")` table extraction
        if has_gorm && call.method == "Table"
            && let Some(tbl) = call
                .args
                .first()
                .and_then(|a| a.string_value.as_deref())
                .filter(|s| !s.is_empty() && s.len() <= 80)
            {
                let tid = ids::table_id(tbl);
                pf.add_node(
                    ExtractedNode::new(&tid, NodeKind::Table, tbl)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("engine", json!("GORM")),
                );
                pf.add_edge(ExtractedEdge::new(
                    &call.enclosing_id,
                    &tid,
                    RelationshipKind::ReadsFrom,
                ));
            }

        // 9. Sarama Kafka `SendMessage(&sarama.ProducerMessage{Topic: "orders", ...})`
        if has_sarama && matches!(call.method, "SendMessage" | "SendMessages")
            && let Some(arg) = call.args.first()
                && let Some(topic) = extract_go_struct_field_string(arg.raw, "Topic") {
                    let tid = ids::topic_id("kafka", topic);
                    pf.add_node(
                        ExtractedNode::new(&tid, NodeKind::Topic, topic)
                            .with_prop("broker", json!("kafka")),
                    );
                    pf.add_edge(ExtractedEdge::new(
                        &call.enclosing_id,
                        &tid,
                        RelationshipKind::Publishes,
                    ));
                }
    }
}

/// Extracts a double-quoted string literal assigned to `field_name:` inside a Go composite literal,
/// e.g. `&sarama.ProducerMessage{Topic: "orders", Value: ...}` -> `Some("orders")`.
fn extract_go_struct_field_string<'a>(raw: &'a str, field_name: &str) -> Option<&'a str> {
    let idx = raw.find(field_name)?;
    let after = raw[idx + field_name.len()..].trim_start();
    let after_colon = after.strip_prefix(':')?.trim_start();
    let after_quote = after_colon.strip_prefix('"')?;
    let end = after_quote.find('"')?;
    let val = &after_quote[..end];
    if val.is_empty() { None } else { Some(val) }
}
