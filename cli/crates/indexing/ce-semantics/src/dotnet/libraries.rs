//! Declarative library, framework & cloud SDK semantic extensions for C# / .NET.

mod catalog_1;
mod catalog_1b;
mod catalog_2;

use std::sync::LazyLock;

use crate::{
    BaseTypeRule, BaseTypeTarget, DataStoreRule, DeclarativeExtension, DecoratorAction,
    DecoratorRule, EntitySetRule, ExtensionRegistry, HttpRouteRule, MessagingRule,
    MethodConventionRule, OutboundHttpRule, SqlSinkRule,
};

static CSHARP_EXTENSION_REGISTRY: LazyLock<ExtensionRegistry> =
    LazyLock::new(build_csharp_extensions);

/// Returns the lazily initialized, O(1)-indexed C# / .NET semantic extension registry.
#[inline]
pub fn csharp_extension_registry() -> &'static ExtensionRegistry {
    &CSHARP_EXTENSION_REGISTRY
}

fn build_csharp_extensions() -> ExtensionRegistry {
    let mut specs = Vec::new();
    specs.extend(catalog_1::specs());
    specs.extend(catalog_1b::specs());
    specs.extend(catalog_2::specs());
    ExtensionRegistry::new(specs)
}
