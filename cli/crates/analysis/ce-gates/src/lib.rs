//! Semantic Invariant Gates (SIG): YAML loader, fingerprinting, ratchet baseline, and execution engine.

pub mod catalog;
pub mod engine;
pub mod error;
pub mod fingerprint;
pub mod models;
pub mod ratchet;
pub mod repository;
pub mod scope;
pub mod serializer;

pub use catalog::{group_report_violations, init_starter_gates, starter_gate_catalog};
pub use engine::{GateExecutionEngine, GateFilter, parse_violations};
pub use error::{GateError, GateResult};
pub use fingerprint::GateFingerprintGenerator;
pub use models::{
    GateBaseline, GateBaselineEntry, GateCategory, GateCheckReport, GateCheckResult,
    GateCheckStatus, GateRatchetSettings, GateSeverity, GateThresholdSettings, GateViolation,
    InvariantDimension, InvariantScope, SemanticGate,
};
pub use ratchet::{RatchetEvaluation, RatchetService};
pub use repository::FileGateRepository;
pub use scope::{
    ProjectViolationScope, ViolationScopeFilter, filter_gate_report, filter_gate_result,
};
pub use serializer::GateSerializer;
