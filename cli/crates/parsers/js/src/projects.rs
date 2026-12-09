//! JS/TS project & workspace manifest parsers (`package.json`, `pnpm-workspace.yaml`,
//! `tsconfig.json`, `wrangler.toml`/`wrangler.jsonc`) — pure UAST output, zero `std::fs`.

pub mod package_json;
pub mod tsconfig;
pub mod wrangler;

/// Strips `//` line comments, `/* ... */` block comments, and trailing commas for JSONC parsing.
pub(crate) fn strip_jsonc(input: &str) -> String {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;
    let mut in_str = false;
    let mut escape = false;

    while i < len {
        let b = bytes[i];
        if in_str {
            out.push(b as char);
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_str = true;
            out.push('"');
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            i = (i + 2).min(len);
            continue;
        }
        out.push(b as char);
        i += 1;
    }

    let mut cleaned = String::with_capacity(out.len());
    let out_bytes = out.as_bytes();
    let mut j = 0;
    let mut in_s = false;
    let mut esc = false;
    while j < out_bytes.len() {
        let c = out_bytes[j];
        if in_s {
            cleaned.push(c as char);
            if esc {
                esc = false;
            } else if c == b'\\' {
                esc = true;
            } else if c == b'"' {
                in_s = false;
            }
            j += 1;
            continue;
        }
        if c == b'"' {
            in_s = true;
            cleaned.push('"');
            j += 1;
            continue;
        }
        if c == b',' {
            let mut k = j + 1;
            while k < out_bytes.len() && out_bytes[k].is_ascii_whitespace() {
                k += 1;
            }
            if k < out_bytes.len() && (out_bytes[k] == b'}' || out_bytes[k] == b']') {
                j += 1;
                continue;
            }
        }
        cleaned.push(c as char);
        j += 1;
    }
    cleaned
}
