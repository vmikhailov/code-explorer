//! Declarative library, framework & cloud SDK semantic extensions for JVM (Java & Kotlin).

mod java_catalog_1;
mod java_catalog_2;
mod java_catalog_3;
mod java_structural;
mod kotlin_catalog;
mod kotlin_structural;

use std::sync::LazyLock;

use crate::{
    DataStoreRule, DeclarativeExtension, ExtensionRegistry, HttpRouteRule, MessagingRule,
    OutboundHttpRule, SqlSinkRule,
};

static JAVA_EXTENSION_REGISTRY: LazyLock<ExtensionRegistry> =
    LazyLock::new(build_java_extensions);

static KOTLIN_EXTENSION_REGISTRY: LazyLock<ExtensionRegistry> =
    LazyLock::new(build_kotlin_extensions);

/// Returns the lazily initialized, O(1)-indexed Java semantic extension registry.
#[inline]
pub fn java_extension_registry() -> &'static ExtensionRegistry {
    &JAVA_EXTENSION_REGISTRY
}

/// Returns the lazily initialized, O(1)-indexed Kotlin semantic extension registry.
#[inline]
pub fn kotlin_extension_registry() -> &'static ExtensionRegistry {
    &KOTLIN_EXTENSION_REGISTRY
}

fn build_java_extensions() -> ExtensionRegistry {
    let mut specs = Vec::new();
    specs.extend(java_catalog_1::specs());
    specs.extend(java_catalog_2::specs());
    specs.extend(java_catalog_3::specs());
    specs.extend(java_structural::specs());
    ExtensionRegistry::new(specs)
}

fn build_kotlin_extensions() -> ExtensionRegistry {
    let mut specs = Vec::new();
    specs.extend(kotlin_catalog::specs());
    specs.extend(kotlin_structural::specs());
    ExtensionRegistry::new(specs)
}
