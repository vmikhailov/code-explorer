//! Canonical `DataSensitivity` ontology enum (`Pii`, `Pci`, `Secret`).

/// Sensitivity classification of a database `Table` node.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DataSensitivity {
    #[default]
    Unspecified = 0,
    Pii = 1,
    Pci = 2,
    Secret = 3,
}

impl DataSensitivity {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unspecified => "",
            Self::Pii => "pii",
            Self::Pci => "pci",
            Self::Secret => "secret",
        }
    }

    pub fn from_label(raw: &str) -> Self {
        if raw.eq_ignore_ascii_case("secret") {
            Self::Secret
        } else if raw.eq_ignore_ascii_case("pci") {
            Self::Pci
        } else if raw.eq_ignore_ascii_case("pii") {
            Self::Pii
        } else {
            Self::Unspecified
        }
    }
}
