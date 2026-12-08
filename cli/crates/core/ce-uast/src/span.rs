//! Compact source coordinates, zero-copy source slices, and `u32` arena handles.

use serde::{Deserialize, Serialize};

/// 4-byte index into [`crate::UastArena::nodes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[repr(transparent)]
pub struct NodeId(pub u32);

impl NodeId {
    #[inline]
    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

/// 8-byte contiguous slice into [`crate::UastArena::children`], avoiding per-node `Vec` allocations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct NodeRange {
    pub start: u32,
    pub len: u32,
}

impl NodeRange {
    pub const EMPTY: Self = Self { start: 0, len: 0 };

    #[inline]
    pub const fn is_empty(self) -> bool {
        self.len == 0
    }

    #[inline]
    pub const fn len(self) -> usize {
        self.len as usize
    }
}

/// 8-byte zero-allocation UTF-8 byte offset + length slice into the file's source text,
/// or (when bit 31 of `start` is set) into [`crate::UastArena::strings`] for synthesized strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SourceSlice {
    pub start: u32,
    pub len: u32,
}

impl SourceSlice {
    pub const EMPTY: Self = Self { start: 0, len: 0 };
    pub const POOL_FLAG: u32 = 1 << 31;

    #[inline]
    pub const fn new(start: usize, end: usize) -> Self {
        let len = end.saturating_sub(start);
        Self {
            start: (start as u32) & !Self::POOL_FLAG,
            len: len as u32,
        }
    }

    #[inline]
    pub const fn new_pooled(offset: usize, len: usize) -> Self {
        Self {
            start: (offset as u32) | Self::POOL_FLAG,
            len: len as u32,
        }
    }

    #[inline]
    pub const fn is_empty(self) -> bool {
        self.len == 0
    }

    #[inline]
    pub const fn is_pooled(self) -> bool {
        (self.start & Self::POOL_FLAG) != 0
    }

    #[inline]
    pub const fn pool_offset(self) -> usize {
        (self.start & !Self::POOL_FLAG) as usize
    }

    #[inline]
    pub fn as_str(self, source: &str) -> &str {
        if self.len == 0 || self.is_pooled() {
            return "";
        }
        let s = self.start as usize;
        let e = s.saturating_add(self.len as usize);
        source.get(s..e).unwrap_or("")
    }

    #[inline]
    pub fn as_str_with_pool<'a>(self, source: &'a str, pool: &'a str) -> &'a str {
        if self.len == 0 {
            return "";
        }
        if self.is_pooled() {
            let s = self.pool_offset();
            let e = s.saturating_add(self.len as usize);
            pool.get(s..e).unwrap_or("")
        } else {
            let s = self.start as usize;
            let e = s.saturating_add(self.len as usize);
            source.get(s..e).unwrap_or("")
        }
    }

    #[inline]
    pub fn as_trimmed(self, source: &str) -> &str {
        self.as_str(source).trim()
    }

    #[inline]
    pub fn as_trimmed_with_pool<'a>(self, source: &'a str, pool: &'a str) -> &'a str {
        self.as_str_with_pool(source, pool).trim()
    }
}

/// Exact byte range and 0-based `(line, column)` span of a UAST node (matching C# `TextSpan`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TextSpan {
    pub start_byte: u32,
    pub end_byte: u32,
    pub start_line: u32,
    pub start_col: u32,
    pub end_line: u32,
    pub end_col: u32,
}

impl TextSpan {
    pub const EMPTY: Self = Self {
        start_byte: 0,
        end_byte: 0,
        start_line: 0,
        start_col: 0,
        end_line: 0,
        end_col: 0,
    };

    #[inline]
    pub const fn is_empty(self) -> bool {
        self.end_byte <= self.start_byte
    }

    #[inline]
    pub const fn byte_len(self) -> u32 {
        self.end_byte.saturating_sub(self.start_byte)
    }

    #[inline]
    pub const fn slice(self) -> SourceSlice {
        SourceSlice {
            start: self.start_byte,
            len: self.byte_len(),
        }
    }

    /// 1-based `(start_line, end_line)` matching graph node `start_line` / `end_line` properties.
    #[inline]
    pub const fn line_range_1based(self) -> (u32, u32) {
        let s = self.start_line.saturating_add(1);
        let e = self.end_line.saturating_add(1);
        (s, if e >= s { e } else { s })
    }

    /// 1-based `(line, column)` start position.
    #[inline]
    pub const fn start_pos_1based(self) -> (u32, u32) {
        (
            self.start_line.saturating_add(1),
            self.start_col.saturating_add(1),
        )
    }

    /// 1-based line count (`end_line - start_line + 1`).
    #[inline]
    pub const fn loc(self) -> u32 {
        let (s, e) = self.line_range_1based();
        e.saturating_sub(s).saturating_add(1)
    }
}
