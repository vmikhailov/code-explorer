//! Declarative structural rules (attributes & derives) for Rust frameworks & libraries.
//!
//! Covers SeaORM (`DeriveEntityModel`, `#[sea_orm(table_name = "...")]`), Diesel
//! (`#[diesel(table_name = ...)]`), Clap (`#[derive(Parser)]`, `#[derive(Subcommand)]`),
//! and Actix-web / Rocket / Poem / Salvo attribute routes (`#[get]`, `#[post]`, ..., `#[handler]`).

use ce_parsers_shared::{DeclarativeExtension, DecoratorAction, DecoratorRule};

pub(super) fn specs() -> Vec<DeclarativeExtension> {
    vec![
        DeclarativeExtension {
            id: "rust-orm-and-cli-structural",
            name: "Rust SeaORM / Diesel / Clap Structural Attributes",
            supported_patterns: &[],
            is_built_in: true,
            decorator_rules: &[
                DecoratorRule {
                    names: &["sea_orm", "diesel"],
                    is_type_level: true,
                    action: DecoratorAction::EntityTable {
                        arg_names: &["table_name"],
                    },
                    require_import: false,
                },
                DecoratorRule {
                    names: &["DeriveEntityModel"],
                    is_type_level: true,
                    action: DecoratorAction::EntityTable { arg_names: &[] },
                    require_import: false,
                },
                DecoratorRule {
                    names: &["Parser", "Subcommand"],
                    is_type_level: true,
                    action: DecoratorAction::EntryPoint {
                        kind: "cli",
                        label_prefix: "cli",
                    },
                    require_import: false,
                },
            ],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "rust-web-attr-structural",
            name: "Actix-web / Rocket / Poem / Salvo Attribute Routes",
            supported_patterns: &[],
            is_built_in: true,
            decorator_rules: &[
                DecoratorRule {
                    names: &["get"],
                    is_type_level: false,
                    action: DecoratorAction::TypedEndpoint {
                        http_method: "GET",
                        protocol: "REST",
                        framework: "actix-rocket",
                        arg_names: &["value"],
                        join_with_class_prefix: false,
                        fallback_to_target_name: false,
                        leading_slash_for_fallback: false,
                    },
                    require_import: false,
                },
                DecoratorRule {
                    names: &["post"],
                    is_type_level: false,
                    action: DecoratorAction::TypedEndpoint {
                        http_method: "POST",
                        protocol: "REST",
                        framework: "actix-rocket",
                        arg_names: &["value"],
                        join_with_class_prefix: false,
                        fallback_to_target_name: false,
                        leading_slash_for_fallback: false,
                    },
                    require_import: false,
                },
                DecoratorRule {
                    names: &["put"],
                    is_type_level: false,
                    action: DecoratorAction::TypedEndpoint {
                        http_method: "PUT",
                        protocol: "REST",
                        framework: "actix-rocket",
                        arg_names: &["value"],
                        join_with_class_prefix: false,
                        fallback_to_target_name: false,
                        leading_slash_for_fallback: false,
                    },
                    require_import: false,
                },
                DecoratorRule {
                    names: &["delete"],
                    is_type_level: false,
                    action: DecoratorAction::TypedEndpoint {
                        http_method: "DELETE",
                        protocol: "REST",
                        framework: "actix-rocket",
                        arg_names: &["value"],
                        join_with_class_prefix: false,
                        fallback_to_target_name: false,
                        leading_slash_for_fallback: false,
                    },
                    require_import: false,
                },
                DecoratorRule {
                    names: &["patch"],
                    is_type_level: false,
                    action: DecoratorAction::TypedEndpoint {
                        http_method: "PATCH",
                        protocol: "REST",
                        framework: "actix-rocket",
                        arg_names: &["value"],
                        join_with_class_prefix: false,
                        fallback_to_target_name: false,
                        leading_slash_for_fallback: false,
                    },
                    require_import: false,
                },
                DecoratorRule {
                    names: &["head"],
                    is_type_level: false,
                    action: DecoratorAction::TypedEndpoint {
                        http_method: "HEAD",
                        protocol: "REST",
                        framework: "actix-rocket",
                        arg_names: &["value"],
                        join_with_class_prefix: false,
                        fallback_to_target_name: false,
                        leading_slash_for_fallback: false,
                    },
                    require_import: false,
                },
                DecoratorRule {
                    names: &["options"],
                    is_type_level: false,
                    action: DecoratorAction::TypedEndpoint {
                        http_method: "OPTIONS",
                        protocol: "REST",
                        framework: "actix-rocket",
                        arg_names: &["value"],
                        join_with_class_prefix: false,
                        fallback_to_target_name: false,
                        leading_slash_for_fallback: false,
                    },
                    require_import: false,
                },
            ],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "rust-poem-salvo-handler",
            name: "Poem / Salvo #[handler] Attribute",
            supported_patterns: &["poem*", "salvo*"],
            is_built_in: false,
            decorator_rules: &[DecoratorRule {
                names: &["handler", "poem::handler", "salvo::handler"],
                is_type_level: false,
                action: DecoratorAction::TypedEndpoint {
                    http_method: "GET",
                    protocol: "REST",
                    framework: "poem-salvo",
                    arg_names: &[],
                    join_with_class_prefix: false,
                    fallback_to_target_name: true,
                    leading_slash_for_fallback: true,
                },
                require_import: true,
            }],
            ..DeclarativeExtension::EMPTY
        },
    ]
}
