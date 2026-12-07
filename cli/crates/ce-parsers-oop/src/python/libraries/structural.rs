//! Declarative structural rules (decorators & base types) for Python frameworks & libraries.
//!
//! Covers Celery, Dramatiq, RQ, Huey/Taskiq/Faust, FastStream, Temporal, Typer/Click CLI,
//! Strawberry/Graphene GraphQL, and gRPC `*Servicer` classes.

use ce_parsers_shared::{
    BaseTypeRule, BaseTypeTarget, DeclarativeExtension, DecoratorAction, DecoratorRule,
};

pub(super) fn specs() -> Vec<DeclarativeExtension> {
    vec![
        DeclarativeExtension {
            id: "python-celery-structural",
            name: "Celery Task Decorators",
            supported_patterns: &["celery", "celery.*"],
            is_built_in: false,
            decorator_rules: &[
                DecoratorRule {
                    names: &["shared_task"],
                    is_type_level: false,
                    action: DecoratorAction::MessagingTopic {
                        broker: "celery",
                        arg_names: &["name", "queue"],
                        default_topic: "",
                        is_publish: false,
                        emit_entrypoint: true,
                    },
                    require_import: false,
                },
                DecoratorRule {
                    names: &["task"],
                    is_type_level: false,
                    action: DecoratorAction::MessagingTopic {
                        broker: "celery",
                        arg_names: &["name", "queue"],
                        default_topic: "",
                        is_publish: false,
                        emit_entrypoint: true,
                    },
                    require_import: true,
                },
            ],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "python-dramatiq-structural",
            name: "Dramatiq Actor Decorators",
            supported_patterns: &["dramatiq", "dramatiq.*"],
            is_built_in: false,
            decorator_rules: &[DecoratorRule {
                names: &["actor", "dramatiq.actor"],
                is_type_level: false,
                action: DecoratorAction::MessagingTopic {
                    broker: "dramatiq",
                    arg_names: &["actor_name", "queue_name"],
                    default_topic: "",
                    is_publish: false,
                    emit_entrypoint: true,
                },
                require_import: true,
            }],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "python-rq-structural",
            name: "RQ Job Decorators",
            supported_patterns: &["rq", "rq.*"],
            is_built_in: false,
            decorator_rules: &[DecoratorRule {
                names: &["job"],
                is_type_level: false,
                action: DecoratorAction::MessagingTopic {
                    broker: "rq",
                    arg_names: &["value"],
                    default_topic: "",
                    is_publish: false,
                    emit_entrypoint: true,
                },
                require_import: true,
            }],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "python-queue-structural",
            name: "Huey / Taskiq / Faust Task Decorators",
            supported_patterns: &["huey*", "taskiq*", "faust*"],
            is_built_in: false,
            decorator_rules: &[DecoratorRule {
                names: &["task", "periodic_task", "agent"],
                is_type_level: false,
                action: DecoratorAction::MessagingTopic {
                    broker: "python-queue",
                    arg_names: &["name", "value"],
                    default_topic: "",
                    is_publish: false,
                    emit_entrypoint: true,
                },
                require_import: true,
            }],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "python-faststream-structural",
            name: "FastStream Subscriber Decorators",
            supported_patterns: &["faststream*"],
            is_built_in: false,
            decorator_rules: &[DecoratorRule {
                names: &["subscriber"],
                is_type_level: false,
                action: DecoratorAction::MessagingTopic {
                    broker: "faststream",
                    arg_names: &["value"],
                    default_topic: "",
                    is_publish: false,
                    emit_entrypoint: true,
                },
                require_import: true,
            }],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "python-temporal-structural",
            name: "Temporal Workflow & Activity Decorators",
            supported_patterns: &["temporalio*"],
            is_built_in: true,
            decorator_rules: &[
                DecoratorRule {
                    names: &["workflow.defn"],
                    is_type_level: true,
                    action: DecoratorAction::MessagingTopic {
                        broker: "temporal",
                        arg_names: &["name"],
                        default_topic: "",
                        is_publish: false,
                        emit_entrypoint: true,
                    },
                    require_import: false,
                },
                DecoratorRule {
                    names: &["activity.defn", "workflow.run"],
                    is_type_level: false,
                    action: DecoratorAction::MessagingTopic {
                        broker: "temporal",
                        arg_names: &["name"],
                        default_topic: "",
                        is_publish: false,
                        emit_entrypoint: true,
                    },
                    require_import: false,
                },
            ],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "python-cli-structural",
            name: "Typer & Click CLI Decorators",
            supported_patterns: &["typer*", "click*"],
            is_built_in: false,
            decorator_rules: &[DecoratorRule {
                names: &["command", "group"],
                is_type_level: false,
                action: DecoratorAction::EntryPoint {
                    kind: "cli",
                    label_prefix: "cli",
                },
                require_import: true,
            }],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "python-graphql-structural",
            name: "Strawberry & Graphene GraphQL Decorators",
            supported_patterns: &["strawberry*", "graphene*"],
            is_built_in: false,
            decorator_rules: &[DecoratorRule {
                names: &["field", "mutation", "subscription", "strawberry.field", "strawberry.mutation", "strawberry.subscription"],
                is_type_level: false,
                action: DecoratorAction::TypedEndpoint {
                    http_method: "GRAPHQL",
                    protocol: "GraphQL",
                    framework: "python-graphql",
                    arg_names: &["name"],
                    join_with_class_prefix: false,
                    fallback_to_target_name: true,
                    leading_slash_for_fallback: false,
                },
                require_import: true,
            }],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "python-grpc-structural",
            name: "gRPC-Python Servicer Base Types",
            supported_patterns: &["grpc*"],
            is_built_in: true,
            base_type_rules: &[BaseTypeRule {
                base_names: &["Servicer"],
                target: BaseTypeTarget::RpcService {
                    suffix_match: true,
                    strip_suffix: "Servicer",
                    verb: "RPC",
                    framework: "grpc-python",
                    emit_method_endpoints: true,
                },
                require_import: false,
            }],
            ..DeclarativeExtension::EMPTY
        },
    ]
}
