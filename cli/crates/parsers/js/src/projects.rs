//! JS/TS project & workspace manifest parsers (`package.json`, `pnpm-workspace.yaml`,
//! `tsconfig.json`, `wrangler.toml`/`wrangler.jsonc`, `deno.json`/`deno.jsonc`, `rush.json`) —
//! pure UAST output, zero `std::fs`.

pub mod deno;
pub mod nx_project;
pub mod package_json;
pub mod rush;
pub mod tsconfig;
pub mod wrangler;

/// Strips `//` line comments, `/* ... */` block comments, and trailing commas for JSONC parsing.
pub(crate) fn strip_jsonc(input: &str) -> String {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut out = Vec::with_capacity(len);
    let mut i = 0;
    let mut in_str = false;
    let mut escape = false;

    while i < len {
        let b = bytes[i];
        if in_str {
            out.push(b);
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
            out.push(b'"');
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
                    out.push(b'\n');
                }
                i += 1;
            }
            i = (i + 2).min(len);
            continue;
        }
        out.push(b);
        i += 1;
    }

    let mut cleaned = Vec::with_capacity(out.len());
    let mut j = 0;
    let mut in_s = false;
    let mut esc = false;
    while j < out.len() {
        let c = out[j];
        if in_s {
            cleaned.push(c);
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
            cleaned.push(b'"');
            j += 1;
            continue;
        }
        if c == b',' {
            let mut k = j + 1;
            while k < out.len() && out[k].is_ascii_whitespace() {
                k += 1;
            }
            if k < out.len() && (out[k] == b'}' || out[k] == b']') {
                j += 1;
                continue;
            }
        }
        cleaned.push(c);
        j += 1;
    }
    String::from_utf8(cleaned).unwrap_or_else(|_| input.to_owned())
}
