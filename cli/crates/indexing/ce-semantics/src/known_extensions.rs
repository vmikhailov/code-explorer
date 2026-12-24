//! Centralized O(1) dictionary of known file extensions that CodeExplorer recognizes
//! and intentionally does **not** parse into AST/semantic graph nodes.
//!
//! Used by both:
//! - Layer 1 discovery (`classify_artifact_role` in [`crate::typed_bridge`]) to assign
//!   canonical [`ce_ontology::ArtifactRole`] (`Documentation`, `Asset`), and
//! - `ce doctor` (`scan_unindexed_extensions` in `ce-indexing`) so real language/contract
//!   parser gaps (e.g. `.wsdl`, `.xsd`, `.asax`, `.dcproj`, `.service`, `.kql`) are never
//!   buried under non-code noise (styles, certificates, IDE files, snapshots, diagrams, media).

use std::sync::LazyLock;

use ce_ontology::ArtifactRole;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::lexicon::{parse_ini_sections, words_list, words_set};

const KNOWN_EXTENSIONS_RAW: &str = include_str!("known_extensions.txt");

/// Semantic category for a known non-code / intentionally unparsed file extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnparsedExtensionCategory {
    /// Human-readable documentation (`.md`, `.rst`, `.txt`, `.adoc`, ...).
    Documentation,
    /// Stylesheets and static markup templates (`.html`, `.css`, `.scss`, `.less`, `.xsl`, ...).
    StyleAndMarkup,
    /// Binary, media, font, archive, and document assets (`.png`, `.woff2`, `.pdf`, `.zip`, ...).
    BinaryAndMediaAsset,
    /// Cryptographic keys, certificates, truststores, and licenses (`.pem`, `.crt`, `.key`, `.snk`, ...).
    CertificatesAndKeys,
    /// IDE settings, MSBuild/Xcode auxiliary metadata, sourcemaps, and backups (`.user`, `.nuspec`, `.map`, ...).
    IdeAndBuildMetadata,
    /// Tabular data, logs, test snapshots, lock/checksum files, and fixtures (`.csv`, `.log`, `.snap`, `.sum`, ...).
    DataLogsAndSnapshots,
    /// Diagram sources (`.mmd`, `.drawio`, `.excalidraw`, `.puml`, `.dot`, ...).
    Diagrams,
}

impl UnparsedExtensionCategory {
    const ALL: [Self; 7] = [
        Self::Documentation,
        Self::StyleAndMarkup,
        Self::BinaryAndMediaAsset,
        Self::CertificatesAndKeys,
        Self::IdeAndBuildMetadata,
        Self::DataLogsAndSnapshots,
        Self::Diagrams,
    ];

    /// Canonical human-readable category label.
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Documentation => "documentation",
            Self::StyleAndMarkup => "style_and_markup",
            Self::BinaryAndMediaAsset => "binary_and_media_asset",
            Self::CertificatesAndKeys => "certificates_and_keys",
            Self::IdeAndBuildMetadata => "ide_and_build_metadata",
            Self::DataLogsAndSnapshots => "data_logs_and_snapshots",
            Self::Diagrams => "diagrams",
        }
    }

    /// Maps this category to its Layer 1 [`ArtifactRole`] when applicable.
    #[inline]
    pub const fn artifact_role(self) -> Option<ArtifactRole> {
        match self {
            Self::Documentation => Some(ArtifactRole::Documentation),
            Self::BinaryAndMediaAsset => Some(ArtifactRole::Asset),
            _ => None,
        }
    }
}

struct ExtensionRegistry {
    unparsed: FxHashMap<&'static str, UnparsedExtensionCategory>,
    lockfiles: FxHashSet<&'static str>,
    infra_exts: FxHashSet<&'static str>,
    contract_exts: FxHashSet<&'static str>,
    config_exts: FxHashSet<&'static str>,
    contract_json_prefixes: &'static [&'static str],
    contract_json_suffixes: &'static [&'static str],
}

fn load_unparsed_map(
    sections: &crate::lexicon::Sections,
) -> FxHashMap<&'static str, UnparsedExtensionCategory> {
    let mut map = FxHashMap::default();
    for category in UnparsedExtensionCategory::ALL {
        for &ext in words_list(sections, category.as_str()) {
            map.insert(ext, category);
        }
    }
    map
}

static EXT_REGISTRY: LazyLock<ExtensionRegistry> = LazyLock::new(|| {
    let sections = parse_ini_sections(KNOWN_EXTENSIONS_RAW);
    ExtensionRegistry {
        unparsed: load_unparsed_map(&sections),
        lockfiles: words_set(&sections, "lockfiles"),
        infra_exts: words_set(&sections, "infra_extensions"),
        contract_exts: words_set(&sections, "contract_extensions"),
        config_exts: words_set(&sections, "config_extensions"),
        contract_json_prefixes: words_list(&sections, "contract_json_prefixes"),
        contract_json_suffixes: words_list(&sections, "contract_json_suffixes"),
    }
});

#[inline]
fn with_lower_trimmed<R>(raw: &str, trim_dot: bool, f: impl FnOnce(&str) -> R) -> Option<R> {
    let mut trimmed = raw.trim();
    if trim_dot {
        trimmed = trimmed.trim_start_matches('.');
    }
    if trimmed.is_empty() {
        return None;
    }
    if !trimmed.bytes().any(|b| b.is_ascii_uppercase()) {
        return Some(f(trimmed));
    }
    if trimmed.len() <= 64 {
        let mut buf = [0u8; 64];
        for (dst, &src) in buf.iter_mut().zip(trimmed.as_bytes()) {
            *dst = src.to_ascii_lowercase();
        }
        let lower = std::str::from_utf8(&buf[..trimmed.len()]).ok()?;
        return Some(f(lower));
    }
    let lower = trimmed.to_ascii_lowercase();
    Some(f(lower.as_str()))
}

/// O(1) registry of known file extensions that CodeExplorer recognizes and intentionally
/// does not parse into AST/semantic graph nodes.
pub struct KnownUnparsedExtensions;

impl KnownUnparsedExtensions {
    /// Returns the backing `FxHashMap` (`lowercase_ext -> UnparsedExtensionCategory`).
    #[inline]
    pub fn all() -> &'static FxHashMap<&'static str, UnparsedExtensionCategory> {
        &EXT_REGISTRY.unparsed
    }

    /// Looks up the category of `ext` (with or without leading `.`, case-insensitive) in O(1)
    /// without heap allocation for standard ASCII extensions (<= 64 bytes).
    #[inline]
    pub fn classify(ext: &str) -> Option<UnparsedExtensionCategory> {
        with_lower_trimmed(ext, true, |lower| EXT_REGISTRY.unparsed.get(lower).copied()).flatten()
    }

    /// Returns `true` when `ext` is a known extension that CodeExplorer intentionally skips parsing.
    #[inline]
    pub fn is_known(ext: &str) -> bool {
        Self::classify(ext).is_some()
    }

    /// Returns `true` when `ext` is a known documentation format (`ArtifactRole::Documentation`).
    #[inline]
    pub fn is_documentation(ext: &str) -> bool {
        matches!(Self::classify(ext), Some(UnparsedExtensionCategory::Documentation))
    }

    /// Returns `true` when `ext` is a known binary/media/font/archive asset (`ArtifactRole::Asset`).
    #[inline]
    pub fn is_asset(ext: &str) -> bool {
        matches!(
            Self::classify(ext),
            Some(UnparsedExtensionCategory::BinaryAndMediaAsset)
        )
    }

    /// Returns `true` when `file_name` (case-insensitive) is a known package lockfile.
    #[inline]
    pub fn is_lockfile(file_name: &str) -> bool {
        with_lower_trimmed(file_name, false, |lower| EXT_REGISTRY.lockfiles.contains(lower))
            .unwrap_or(false)
    }

    /// Returns `true` when `ext` is a declarative infrastructure extension (`.tf`, `.bicep`, etc.).
    #[inline]
    pub fn is_infra_ext(ext: &str) -> bool {
        with_lower_trimmed(ext, true, |lower| EXT_REGISTRY.infra_exts.contains(lower))
            .unwrap_or(false)
    }

    /// Returns `true` when `ext` is a contract/schema extension (`.proto`, `.graphql`, `.prisma`, etc.).
    #[inline]
    pub fn is_contract_ext(ext: &str) -> bool {
        with_lower_trimmed(ext, true, |lower| EXT_REGISTRY.contract_exts.contains(lower))
            .unwrap_or(false)
    }

    /// Returns `true` when `ext` is a structured configuration extension (`.json`, `.yaml`, `.toml`, etc.).
    #[inline]
    pub fn is_config_ext(ext: &str) -> bool {
        with_lower_trimmed(ext, true, |lower| EXT_REGISTRY.config_exts.contains(lower))
            .unwrap_or(false)
    }

    /// Returns `true` when `file_name` is a known contract JSON file (`openapi*`, `swagger*`, `*.schema.json`).
    #[inline]
    pub fn is_contract_json_name(file_name: &str) -> bool {
        with_lower_trimmed(file_name, false, |lower| {
            EXT_REGISTRY
                .contract_json_prefixes
                .iter()
                .any(|p| lower.starts_with(p))
                || EXT_REGISTRY
                    .contract_json_suffixes
                    .iter()
                    .any(|s| lower.ends_with(s))
        })
        .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_have_no_duplicate_extensions() {
        let sections = parse_ini_sections(KNOWN_EXTENSIONS_RAW);
        let mut seen = FxHashMap::default();
        for cat in UnparsedExtensionCategory::ALL {
            for &ext in words_list(&sections, cat.as_str()) {
                assert!(
                    !ext.starts_with('.') && ext == ext.to_ascii_lowercase(),
                    "extension '{ext}' must be lowercase without leading dot"
                );
                if let Some(prev) = seen.insert(ext, cat) {
                    panic!(
                        "duplicate extension '{ext}' in both {prev:?} and {cat:?}"
                    );
                }
            }
        }
        assert_eq!(seen.len(), KnownUnparsedExtensions::all().len());
    }

    #[test]
    fn classifies_known_extensions_case_insensitively_and_leaves_real_gaps_open() {
        assert_eq!(
            KnownUnparsedExtensions::classify("MD"),
            Some(UnparsedExtensionCategory::Documentation)
        );
        assert_eq!(
            KnownUnparsedExtensions::classify(".PNG"),
            Some(UnparsedExtensionCategory::BinaryAndMediaAsset)
        );
        assert_eq!(
            KnownUnparsedExtensions::classify("pem"),
            Some(UnparsedExtensionCategory::CertificatesAndKeys)
        );
        assert_eq!(
            KnownUnparsedExtensions::classify(".NuSpec"),
            Some(UnparsedExtensionCategory::IdeAndBuildMetadata)
        );
        assert_eq!(
            KnownUnparsedExtensions::classify("drawio"),
            Some(UnparsedExtensionCategory::Diagrams)
        );
        for ext in "html sum ruleset jsonl sarif patch tsv zip tiff mov avi mkv flac war pro api plist stderr cnf def manifest extension mockmaker symbolprocessorprovider mf entitlements test expected golden benchmark test_slow asciidoc xlf csr eml stmt run txtar zsh-theme schema"
            .split_whitespace()
        {
            assert!(KnownUnparsedExtensions::is_known(ext), "missing ext {ext}");
        }
        assert!(KnownUnparsedExtensions::is_config_ext("json5"));
        for lf in "package-lock.json Cargo.lock pnpm-lock.yaml uv.lock pdm.lock"
            .split_whitespace()
        {
            assert!(KnownUnparsedExtensions::is_lockfile(lf), "missing lockfile {lf}");
        }
        assert!(!KnownUnparsedExtensions::is_lockfile("Cargo.toml"));

        // Real parser gaps (contracts, legacy web, project files, DSLs, unknown) stay unmasked.
        for gap in "wsdl xsd asax asmx dcproj shproj service kql feature xyz pyx pxd surql cue haml tcl"
            .split_whitespace()
        {
            assert!(
                !KnownUnparsedExtensions::is_known(gap),
                "real parser gap '.{gap}' must not be hidden in KnownUnparsedExtensions"
            );
        }
    }
}
