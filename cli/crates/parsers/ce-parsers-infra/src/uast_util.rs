//! Shared zero-copy `SourceSlice` & `TextSpan` helpers for pure-Rust UAST infra/doc parsers.

use ce_uast::{SourceSlice, TextSpan};
use serde_yaml::Value;

/// Traverses nested YAML mappings by key sequence (replacement for `serde_json::Value::pointer`).
pub(crate) fn yaml_path<'a>(mut val: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    for &k in keys {
        val = val.get(k)?;
    }
    Some(val)
}

/// Precomputed byte offsets for the start of each 1-based line in `source`.
pub(crate) struct LineIndex {
    starts: Vec<usize>,
    len: usize,
}

impl LineIndex {
    pub(crate) fn new(source: &str) -> Self {
        let mut starts = vec![0usize];
        for (i, &b) in source.as_bytes().iter().enumerate() {
            if b == b'\n' {
                starts.push(i + 1);
            }
        }
        Self {
            starts,
            len: source.len(),
        }
    }

    #[inline]
    pub(crate) fn line_count(&self) -> u32 {
        self.starts.len() as u32
    }

    pub(crate) fn line_range(&self, line_1based: u32) -> (usize, usize) {
        let idx = line_1based.saturating_sub(1) as usize;
        let start = *self.starts.get(idx).unwrap_or(&self.len);
        let end = self
            .starts
            .get(idx + 1)
            .copied()
            .unwrap_or(self.len)
            .min(self.len);
        (start, end)
    }

    pub(crate) fn span_for_line(&self, line_1based: u32) -> TextSpan {
        let (start, end) = self.line_range(line_1based);
        let line0 = line_1based.saturating_sub(1);
        TextSpan {
            start_byte: start as u32,
            end_byte: end as u32,
            start_line: line0,
            start_col: 0,
            end_line: line0,
            end_col: end.saturating_sub(start) as u32,
        }
    }

    pub(crate) fn full_span(&self) -> TextSpan {
        TextSpan {
            start_byte: 0,
            end_byte: self.len as u32,
            start_line: 0,
            start_col: 0,
            end_line: self.line_count().saturating_sub(1),
            end_col: 0,
        }
    }

    /// Finds the byte slice of `needle` inside `source`, searching from `hint_offset` first.
    pub(crate) fn find_slice(&self, source: &str, needle: &str, hint_offset: usize) -> (SourceSlice, TextSpan) {
        if needle.is_empty() {
            return (SourceSlice::EMPTY, self.span_for_line(1));
        }
        let found = source
            .get(hint_offset..)
            .and_then(|s| s.find(needle).map(|rel| hint_offset + rel))
            .or_else(|| source.find(needle));
        if let Some(pos) = found {
            let line0 = self.line_for_offset(pos).saturating_sub(1);
            let end = pos + needle.len();
            let slice = SourceSlice::new(pos, end);
            let span = TextSpan {
                start_byte: pos as u32,
                end_byte: end as u32,
                start_line: line0,
                start_col: 0,
                end_line: line0,
                end_col: needle.len() as u32,
            };
            (slice, span)
        } else {
            (SourceSlice::EMPTY, self.span_for_line(1))
        }
    }

    pub(crate) fn line_for_offset(&self, offset: usize) -> u32 {
        match self.starts.binary_search(&offset) {
            Ok(i) => (i + 1) as u32,
            Err(i) => i.max(1) as u32,
        }
    }

    /// Finds the byte slice of `needle` within the given 1-based line, falling back to the line span.
    pub(crate) fn slice_in_line(&self, source: &str, line_1based: u32, needle: &str) -> SourceSlice {
        if needle.is_empty() {
            return SourceSlice::EMPTY;
        }
        let (start, end) = self.line_range(line_1based);
        if let Some(rel) = source[start..end].find(needle) {
            SourceSlice::new(start + rel, start + rel + needle.len())
        } else {
            SourceSlice::new(start, end)
        }
    }
}
