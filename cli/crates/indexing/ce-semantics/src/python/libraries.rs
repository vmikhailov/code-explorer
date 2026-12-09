//! Declarative library, ORM, messaging, HTTP client, AI & cloud SDK semantic extensions for Python.

mod catalog_1;
mod catalog_2;
mod structural;

use std::sync::LazyLock;

use crate::{
    DataStoreRule, DeclarativeExtension, ExtensionRegistry, HttpRouteRule, MessagingRule,
    OutboundHttpRule, SqlSinkRule,
};

static PYTHON_EXTENSION_REGISTRY: LazyLock<ExtensionRegistry> =
    LazyLock::new(build_python_extensions);

/// Returns the lazily initialized, O(1)-indexed Python semantic extension registry.
#[inline]
pub fn python_extension_registry() -> &'static ExtensionRegistry {
    &PYTHON_EXTENSION_REGISTRY
}

fn build_python_extensions() -> ExtensionRegistry {
    let mut specs = Vec::new();
    specs.extend(catalog_1::specs());
    specs.extend(catalog_2::specs());
    specs.extend(structural::specs());
    ExtensionRegistry::new(specs)
}
