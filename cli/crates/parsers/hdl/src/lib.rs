//! Pure UAST Hardware Description Language (HDL) platform parser crate:
//! **SystemVerilog / Verilog** (`.sv`, `.v`, `.svh`, `.vh`) and **VHDL** (`.vhd`, `.vhdl`)
//! (`docs/architecture/parser-architecture.md`).
//!
//! Enforces the **Single-Output Law**: zero `ce-ontology`, zero `ce-semantics`, zero `std::fs`.

pub mod files;

use ce_parser_sdk::{ParserId, ParserRegistry, PlatformPlugin};

/// Canonical list of all file parser IDs owned by `ce-parser-hdl`.
pub const FILE_PARSER_IDS: &[ParserId] = &[files::verilog::ID, files::vhdl::ID];

/// Hardware HDL platform plugin registering `verilog` (SystemVerilog/Verilog) and `vhdl`.
#[derive(Debug, Default, Clone, Copy)]
pub struct HdlPlatform;

impl PlatformPlugin for HdlPlatform {
    fn name(&self) -> &'static str {
        "hdl"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_file_parser(files::verilog::VerilogParser);
        registry.register_file_parser(files::vhdl::VhdlParser);
    }
}
