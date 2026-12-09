//! Declarative library, framework & cloud SDK semantic extensions for TypeScript & JavaScript.

mod catalog_1;
mod catalog_2;
mod catalog_3;

use std::sync::LazyLock;

use crate::{
    DataStoreRule, DeclarativeExtension, ExtensionRegistry, HttpRouteRule, MessagingRule,
    OutboundHttpRule, SqlSinkRule,
};

static TS_EXTENSION_REGISTRY: LazyLock<ExtensionRegistry> = LazyLock::new(build_ts_extensions);

/// Returns the lazily initialized, O(1)-indexed TypeScript/JavaScript semantic extension registry.
#[inline]
pub fn ts_extension_registry() -> &'static ExtensionRegistry {
    &TS_EXTENSION_REGISTRY
}

fn build_ts_extensions() -> ExtensionRegistry {
    let mut specs = Vec::new();
    specs.extend(catalog_1::specs());
    specs.extend(catalog_2::specs());
    specs.extend(catalog_3::specs());
    ExtensionRegistry::new(specs)
}
