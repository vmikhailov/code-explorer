use std::borrow::Cow;

use sha2::{Digest, Sha256};

/// Generates stable, line-shift immune fingerprints for semantic gate violations.
/// Fingerprints remain stable across file edits, refactorings, and line additions.
pub struct GateFingerprintGenerator;

impl GateFingerprintGenerator {
    /// Computes `SHA256("{gate_id}|{norm_file}|{symbol}|{target}")` (or with `|#{occurrence}`
    /// when `occurrence_index > 1`) as a 64-character lowercase hex string.
    ///
    /// Matches C# `GateFingerprintGenerator.Generate` byte-for-byte.
    pub fn generate(
        gate_id: &str,
        file: Option<&str>,
        symbol: Option<&str>,
        target: Option<&str>,
        occurrence_index: usize,
    ) -> String {
        let norm_gate = gate_id.trim();
        let norm_file = Self::normalize_file_path(file);
        let norm_symbol = symbol.map_or("", str::trim);
        let norm_target = target.map_or("", str::trim);

        let mut hasher = Sha256::new();
        hasher.update(norm_gate.as_bytes());
        hasher.update(b"|");
        hasher.update(norm_file.as_bytes());
        hasher.update(b"|");
        hasher.update(norm_symbol.as_bytes());
        hasher.update(b"|");
        hasher.update(norm_target.as_bytes());

        if occurrence_index > 1 {
            hasher.update(b"|#");
            let mut num_buf = [0u8; 20];
            let num_bytes = write_usize_ascii(occurrence_index, &mut num_buf);
            hasher.update(num_bytes);
        }

        let digest = hasher.finalize();
        encode_hex_lower(&digest)
    }

    /// Normalizes a file path to forward slashes, stripped of leading `./` and `/`.
    pub fn normalize_file_path(path: Option<&str>) -> Cow<'_, str> {
        let Some(raw) = path else {
            return Cow::Borrowed("");
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Cow::Borrowed("");
        }

        if trimmed.contains('\\') {
            let owned = trimmed.replace('\\', "/");
            let stripped = strip_leading_dots_and_slashes(&owned);
            Cow::Owned(stripped.to_owned())
        } else {
            Cow::Borrowed(strip_leading_dots_and_slashes(trimmed))
        }
    }
}

fn strip_leading_dots_and_slashes(mut p: &str) -> &str {
    while let Some(rest) = p.strip_prefix("./") {
        p = rest;
    }
    p.trim_start_matches('/')
}

fn write_usize_ascii(mut n: usize, buf: &mut [u8; 20]) -> &[u8] {
    let mut i = buf.len();
    if n == 0 {
        i -= 1;
        buf[i] = b'0';
        return &buf[i..];
    }
    while n > 0 {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    &buf[i..]
}

const HEX_LOWER: &[u8; 16] = b"0123456789abcdef";

fn encode_hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX_LOWER[(b >> 4) as usize] as char);
        out.push(HEX_LOWER[(b & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
#[path = "fingerprint_tests.rs"]
mod tests;
