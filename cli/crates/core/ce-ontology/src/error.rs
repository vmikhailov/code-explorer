use thiserror::Error;

/// Errors returned by ontology label encoding and SQL filter builders.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum OntologyError {
    #[error("unknown NodeKind label: '{0}'. Use a valid NodeKind from the ontology.")]
    UnknownNodeKind(String),

    #[error("unknown RelationshipKind label: '{0}'. Use a valid RelationshipKind from the ontology.")]
    UnknownRelationshipKind(String),

    #[error("invalid CodeExplorer URN format: '{0}'")]
    InvalidUrn(String),
}
