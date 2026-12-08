//! Systems & procedural language parsers: C, COBOL, Go, Rust, Zig, Lua, Perl, ColdFusion.

pub mod c;
pub mod cobol;
pub mod coldfusion;
pub mod go;
pub mod lua;
pub mod perl;
pub mod profiles;
mod profiles_t1;
mod profiles_t2;
pub mod rust_lang;
pub mod zig;

pub use c::CParser;
pub use cobol::CobolParser;
pub use coldfusion::ColdFusionParser;
pub use go::GoParser;
pub use lua::LuaParser;
pub use perl::PerlParser;
pub use rust_lang::RustParser;
pub use zig::ZigParser;

use ce_parsers_shared::ParserRegistry;

/// Registers all systems & procedural language parsers into `registry`.
pub fn register_procedural_parsers(registry: &mut ParserRegistry) {
    registry.register(CParser);
    registry.register(CobolParser);
    registry.register(GoParser::new());
    registry.register(RustParser::new());
    registry.register(ZigParser);
    registry.register(LuaParser);
    registry.register(PerlParser);
    registry.register(ColdFusionParser);
}
