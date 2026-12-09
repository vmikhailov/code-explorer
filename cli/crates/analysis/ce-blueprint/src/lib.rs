//! Service Blueprint & Cross-Graph Parity Harness (`ce-blueprint`).
//!
//! Implements the 4-stage migration & rewrite enforcement workflow:
//! 1. **Extract** ([`extract_blueprint`]): extracts contracts, conceptual spine, module DAG,
//!    and bottom-up [`WorkUnit`] queue from an existing `graph.db`.
//! 2. **Rearchitect** ([`rearchitect_blueprint`]): applies declarative module splits, merges,
//!    renames, new spine concepts, and layer rules while guaranteeing 100% contract accounting
//!    and strict module DAG acyclicity.
//! 3. **Dump** ([`dump_blueprint_structure`]): materializes compiler-enforced target workspace
//!    manifests, auto-generated SIG architectural boundary & anti-leak gates, `BLUEPRINT_MAP.md`,
//!    and `.codeexplorer/blueprint.yaml`.
//! 4. **Follow** ([`blueprint_status`], [`next_work_unit`], [`verify_blueprint`]): drives the
//!    agent unit-by-unit and blocks completion when concepts are bypassed (e.g. dead UAST stub),
//!    public contracts/parameters/lineage drift, functions collapse into stubs, or abstractions leak.

pub mod dump;
pub mod error;
pub mod extract;
pub mod follow;
pub mod models;
pub mod rearchitect;

pub use dump::{
    DumpSummary, dump_blueprint_structure, load_blueprint_file, render_blueprint_markdown,
    save_blueprint_file,
};
pub use error::{BlueprintError, Result};
pub use extract::{ExtractOptions, extract_blueprint, extract_from_snapshot};
pub use follow::{
    BlueprintStatusReport, NextUnitBrief, ParityIssue, ParityIssueKind, VerifyReport,
    blueprint_status, next_work_unit, normalize_cross_lang_ident, verify_blueprint,
};
pub use models::{
    BLUEPRINT_SCHEMA_VERSION, BlueprintContracts, BlueprintModule, BlueprintSourceMeta,
    BlueprintTargetMeta, ConceptSpineEntry, DataContract, DropRule, EndpointContract,
    EntryPointContract, LayerBoundaryRule, ModuleMergeRule, ModuleSplitRule, NewModuleSpec,
    ParityItemStatus, PublicSymbolContract, RearchitectSpec, ServiceBlueprint, SplitRoute,
    UnitStatus, WorkUnit,
};
pub use rearchitect::rearchitect_blueprint;

#[cfg(test)]
mod tests;
