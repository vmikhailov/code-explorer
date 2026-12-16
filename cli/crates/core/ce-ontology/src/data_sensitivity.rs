//! Canonical `DataSensitivity` ontology enum (`Pii`, `Pci`, `Secret`).

/// Sensitivity classification of a database `Table` node.
///
/// Discriminants are append-only (`graph.db` v8 integer codes).
#[repr(u8)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DataSensitivity {
    #[default]
    Unspecified = 0,
    Pii = 1,
    Pci = 2,
    Secret = 3,
}

impl DataSensitivity {
    /// Returns the stable `graph.db` v8 `u8` discriminant code.
    #[inline]
    pub const fn code(self) -> u8 {
        self as u8
    }

    /// Decodes a `graph.db` v8 `u8` discriminant code.
    #[inline]
    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Unspecified),
            1 => Some(Self::Pii),
            2 => Some(Self::Pci),
            3 => Some(Self::Secret),
            _ => None,
        }
    }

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
