//! TypeScript, JavaScript, and GraphQL parsers and semantic extensions.

pub mod core;
pub mod frameworks;
pub(crate) mod kinds;
pub mod libraries;
pub mod sfc;
pub(crate) mod uast;

pub use core::TypeScriptParser;
pub use frameworks::GraphQLParser;
pub use sfc::SfcParser;
