//! Semantic intent indexing, task context ranking (`get_task_context`), and service graph exploration.

pub mod context;
pub mod error;
pub mod explorer;
pub mod tokenizer;
pub mod types;

pub use context::{get_task_context, get_task_context_for_query};
pub use error::{IntentError, Result};
pub use explorer::ServiceGraphExplorer;
pub use tokenizer::{parse_task_query, split_identifier_tokens, IntentCategory, ParsedTaskQuery};
pub use types::{
    ClusterHit, DataEntityHit, NeighborhoodEdge, RankedFile, RankedSymbol, ReadPlanEntry,
    ServiceDataLineage, ServiceDependencies, ServiceSurface, TaskContextBundle,
    TaskContextRequest, TaskGuardrailEntry,
};

#[cfg(test)]
mod tests;
