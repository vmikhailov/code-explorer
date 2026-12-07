//! Language-agnostic Layer 2 `ProjectDetector` plugin trait and registry,
//! mirroring C# `IProjectParser` so ecosystem manifest parsing and config-file
//! ownership live with language plugins rather than core `ce-indexing`.

use std::sync::Arc;

use ce_ontology::NodeKind;

/// Immutable context passed to [`ProjectDetector::detect_project`].
#[derive(Debug, Clone, Copy)]
pub struct ProjectDetectContext<'a> {
    /// Workspace-relative normalized path to the manifest file (e.g. `src/Api/Api.csproj`).
    pub manifest_path: &'a str,
    /// Workspace-relative directory containing the manifest (`""` for workspace root).
    pub rel_dir: &'a str,
    /// Manifest file name (e.g. `Cargo.toml`, `package.json`).
    pub file_name: &'a str,
    /// UTF-8 contents of the manifest file.
    pub content: &'a str,
}

/// Package dependency extracted from a project manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedDependency {
    pub ecosystem: String,
    pub name: String,
    pub version: Option<String>,
    pub scope: Option<String>,
}

/// Project boundary metadata returned by a [`ProjectDetector`].
#[derive(Debug, Clone)]
pub struct DetectedProject {
    pub name: String,
    pub package_name: Option<String>,
    pub project_type: String,
    pub language: String,
    pub role: NodeKind,
    pub is_test_project: bool,
    pub dependencies: Vec<DetectedDependency>,
    pub local_project_refs: Vec<String>,
}

/// Ecosystem plugin trait for Layer 2 project discovery and config-file ownership.
pub trait ProjectDetector: Send + Sync {
    /// Canonical ecosystem identifier (e.g. `"csharp"`, `"rust"`, `"typescript"`, `"go"`).
    fn ecosystem(&self) -> &'static str;

    /// Exact or suffix manifest filenames handled by this detector (e.g. `&["Cargo.toml"]`).
    fn manifest_file_names(&self) -> &'static [&'static str];

    /// Parses a manifest file into a [`DetectedProject`], or `None` if it is a workspace-only
    /// aggregator manifest.
    fn detect_project(&self, ctx: &ProjectDetectContext<'_>) -> Option<DetectedProject>;

    /// Returns `true` if `file_name` is an ecosystem-specific configuration file owned by
    /// projects of this ecosystem (e.g. `composer.json`, `phpunit.xml`, `appsettings.json`).
    fn is_config_file(&self, _file_name: &str) -> bool {
        false
    }
}

/// Thread-safe registry of [`ProjectDetector`] plugins.
#[derive(Default, Clone)]
pub struct ProjectDetectorRegistry {
    detectors: Vec<Arc<dyn ProjectDetector>>,
}

impl ProjectDetectorRegistry {
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register<D: ProjectDetector + 'static>(&mut self, detector: D) {
        self.detectors.push(Arc::new(detector));
    }

    #[inline]
    pub fn detectors(&self) -> &[Arc<dyn ProjectDetector>] {
        &self.detectors
    }

    pub fn find_for_manifest(&self, file_name: &str) -> Option<&Arc<dyn ProjectDetector>> {
        let lower = file_name.to_ascii_lowercase();
        self.detectors.iter().find(|d| {
            d.manifest_file_names().iter().any(|pat| {
                let p = pat.to_ascii_lowercase();
                if let Some(ext) = p.strip_prefix('*') {
                    lower.ends_with(ext)
                } else {
                    lower == p
                }
            })
        })
    }

    pub fn is_ecosystem_config_file(&self, ecosystem: &str, file_name: &str) -> bool {
        self.detectors
            .iter()
            .any(|d| d.ecosystem().eq_ignore_ascii_case(ecosystem) && d.is_config_file(file_name))
    }
}
