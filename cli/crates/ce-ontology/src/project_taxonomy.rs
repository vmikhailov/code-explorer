//! Pure ontology enums and canonical codecs for architectural layers, test runners,
//! architecture viewpoints, and diagram formats.

use serde::{Deserialize, Serialize};

/// High-level architectural layer classification for `get_architecture_map`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProjectLayer {
    Tests,
    UiPresentation,
    CoreDomain,
    ServicesBackend,
    InfrastructureData,
    Other,
}

impl ProjectLayer {
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Tests => "Tests",
            Self::UiPresentation => "UI / Presentation",
            Self::CoreDomain => "Core / Domain",
            Self::ServicesBackend => "Services / Backend",
            Self::InfrastructureData => "Infrastructure / Data",
            Self::Other => "Other",
        }
    }

    pub fn from_label(raw: &str) -> Self {
        let lower = raw.trim().to_ascii_lowercase();
        match lower.as_str() {
            "tests" | "test" => Self::Tests,
            "ui / presentation" | "ui" | "presentation" => Self::UiPresentation,
            "core / domain" | "core" | "domain" => Self::CoreDomain,
            "services / backend" | "services" | "backend" => Self::ServicesBackend,
            "infrastructure / data" | "infrastructure" | "data" => Self::InfrastructureData,
            _ => Self::Other,
        }
    }
}

/// Canonical test runner family emitted by `get_affected_tests`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TestRunnerKind {
    Dotnet,
    GoTesting,
    Pytest,
    Jest,
    Junit,
    CargoTest,
    Generic,
}

impl TestRunnerKind {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dotnet => "dotnet",
            Self::GoTesting => "go-testing",
            Self::Pytest => "pytest",
            Self::Jest => "jest",
            Self::Junit => "junit",
            Self::CargoTest => "cargo-test",
            Self::Generic => "generic",
        }
    }

    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Dotnet => "dotnet",
            Self::CargoTest => "cargo",
            Self::Jest => "jest",
            Self::Pytest => "pytest",
            Self::GoTesting => "go",
            Self::Junit => "maven",
            Self::Generic => "",
        }
    }

    pub fn from_label(raw: &str) -> Self {
        let lower = raw.trim().to_ascii_lowercase();
        match lower.as_str() {
            "dotnet" | "cs" | "csharp" => Self::Dotnet,
            "cargo" | "cargo-test" | "rust" | "rs" => Self::CargoTest,
            "jest" | "ts" | "tsx" | "js" | "jsx" => Self::Jest,
            "pytest" | "python" | "py" => Self::Pytest,
            "go" | "go-testing" => Self::GoTesting,
            "junit" | "maven" | "java" | "kotlin" | "kt" => Self::Junit,
            _ => Self::Generic,
        }
    }
}

/// Canonical architectural viewpoint requested via `--view` or `get_architecture_map(view)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ArchitectureViewKind {
    #[default]
    Overview,
    SystemContext,
    ServiceFlow,
    Component,
    Clusters,
    Tiers,
    DomainMap,
    BoundedContexts,
    DatabaseMap,
    DataFlow,
    ProjectMap,
}

impl ArchitectureViewKind {
    pub fn from_label(raw: &str) -> Self {
        let lower = raw.trim().to_ascii_lowercase();
        match lower.as_str() {
            "overview" | "" => Self::Overview,
            "c1" | "system-context" | "system_context" | "context" => Self::SystemContext,
            "c2" | "service-flow" | "service_flow" | "containers" => Self::ServiceFlow,
            "c3" | "component" | "components" => Self::Component,
            "clusters" | "cluster" | "leiden" => Self::Clusters,
            "tiers" | "layers" | "layered" => Self::Tiers,
            "domain-map" | "domain_map" | "domains" | "domain" => Self::DomainMap,
            "bounded-contexts" | "bounded_contexts" | "context-map" => Self::BoundedContexts,
            "database-map" | "database_map" | "databases" | "db-map" => Self::DatabaseMap,
            "data-flow" | "data_flow" | "lineage" => Self::DataFlow,
            "project-map" | "project_map" | "modules" => Self::ProjectMap,
            _ => Self::Overview,
        }
    }

    #[inline]
    pub fn from_opt(raw: Option<&str>) -> Self {
        raw.map(Self::from_label).unwrap_or_default()
    }

    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Overview => "overview",
            Self::SystemContext => "c1",
            Self::ServiceFlow => "c2",
            Self::Component => "c3",
            Self::Clusters => "clusters",
            Self::Tiers => "tiers",
            Self::DomainMap => "domain-map",
            Self::BoundedContexts => "bounded-contexts",
            Self::DatabaseMap => "database-map",
            Self::DataFlow => "data-flow",
            Self::ProjectMap => "project-map",
        }
    }
}

/// Diagram serialization format (`mermaid` or `c4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DiagramFormat {
    #[default]
    Mermaid,
    C4,
}

impl DiagramFormat {
    pub fn from_label(raw: &str) -> Option<Self> {
        let s = raw.trim();
        if s.eq_ignore_ascii_case("mermaid") || s.eq_ignore_ascii_case("mmd") {
            Some(Self::Mermaid)
        } else if s.eq_ignore_ascii_case("c4") || s.eq_ignore_ascii_case("plantuml") {
            Some(Self::C4)
        } else {
            None
        }
    }

    #[inline]
    pub fn from_opt(raw: Option<&str>) -> Option<Self> {
        raw.and_then(Self::from_label)
    }
}

/// Diagram kind supported by `ce export` / `DiagramExporter`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DiagramType {
    #[default]
    Architecture,
    DataLineage,
    ErSchema,
    CqrsPipeline,
    BoundedContexts,
    DomainServices,
}

impl DiagramType {
    pub fn from_label(raw: &str) -> Self {
        let lower = raw.trim().to_ascii_lowercase();
        match lower.as_str() {
            "lineage" | "data_lineage" | "data-lineage" => Self::DataLineage,
            "er" | "erd" | "schema" | "data_schema" => Self::ErSchema,
            "cqrs" | "saga" | "events" => Self::CqrsPipeline,
            "context" | "contexts" | "bounded-context" | "bounded-contexts" | "context-map" => {
                Self::BoundedContexts
            }
            "domain" | "domains" | "domain-services" => Self::DomainServices,
            _ => Self::Architecture,
        }
    }

    #[inline]
    pub fn from_opt(raw: Option<&str>) -> Self {
        raw.map(Self::from_label).unwrap_or_default()
    }
}
