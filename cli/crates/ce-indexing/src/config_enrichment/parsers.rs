use serde_json::Value as JsonValue;

pub(super) fn parse_env_entries(content: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let line = trimmed.strip_prefix("export ").map(str::trim_start).unwrap_or(trimmed);
        let Some((raw_key, raw_val)) = line.split_once('=') else {
            continue;
        };
        let key = raw_key.trim();
        if key.is_empty() || !is_valid_env_key(key) {
            continue;
        }
        let val = unquote_env_value(raw_val);
        if !val.is_empty() {
            out.push((key.to_owned(), val));
        }
    }
    out
}

pub(super) fn is_valid_env_key(key: &str) -> bool {
    let mut chars = key.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-')
}

pub(super) fn unquote_env_value(raw: &str) -> String {
    let v = raw.trim();
    if v.len() >= 2 {
        let first = v.as_bytes()[0];
        if first == b'"' || first == b'\'' || first == b'`' {
            let quote = first as char;
            if let Some(end) = v[1..].find(quote) {
                return v[1..1 + end].trim().to_owned();
            }
            return v[1..].trim().to_owned();
        }
    }
    if let Some(hash_idx) = v.find(" #") {
        v[..hash_idx].trim().to_owned()
    } else {
        v.to_owned()
    }
}

pub(super) fn parse_properties_entries(content: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('!') {
            continue;
        }
        let split_pos = trimmed.find(['=', ':']);
        let Some(pos) = split_pos else {
            continue;
        };
        let key = trimmed[..pos].trim();
        let val = trimmed[pos + 1..].trim().trim_matches(['"', '\'']);
        if !key.is_empty() && !val.is_empty() {
            out.push((key.to_owned(), val.to_owned()));
        }
    }
    out
}

pub(super) fn parse_json_config_entries(content: &str) -> Vec<(String, String)> {
    let cleaned = strip_jsonc(content);
    let Ok(val) = serde_json::from_str::<JsonValue>(&cleaned) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    flatten_json("", &val, &mut out);
    out
}

pub(super) fn flatten_json(prefix: &str, val: &JsonValue, out: &mut Vec<(String, String)>) {
    match val {
        JsonValue::Object(map) => {
            for (k, v) in map {
                let next = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}:{k}")
                };
                flatten_json(&next, v, out);
            }
        }
        JsonValue::Array(arr) => {
            for (i, v) in arr.iter().enumerate() {
                let next = format!("{prefix}:{i}");
                flatten_json(&next, v, out);
            }
        }
        JsonValue::String(s) => {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                out.push((prefix.to_owned(), trimmed.to_owned()));
            }
        }
        JsonValue::Number(n) => {
            out.push((prefix.to_owned(), n.to_string()));
        }
        _ => {}
    }
}

pub(super) fn parse_yaml_config_entries(content: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut stack: Vec<(usize, String)> = Vec::new();

    for raw_line in content.lines() {
        let line = raw_line.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        let trimmed_start = line.trim_start();
        if trimmed_start.starts_with('#') {
            continue;
        }

        let mut indent = line.len() - trimmed_start.len();
        let mut active = trimmed_start;

        if let Some(after_dash) = active.strip_prefix("- ") {
            let trimmed_item = after_dash.trim_start();
            let unquoted_item = trimmed_item.trim().trim_matches(['"', '\'']);
            if let Some((ek, ev)) = unquoted_item.split_once('=') {
                let ek_t = ek.trim();
                let ev_t = unquote_env_value(ev);
                if is_valid_env_key(ek_t) && !ev_t.is_empty() {
                    out.push((ek_t.to_owned(), ev_t));
                    continue;
                }
            }
            indent += 2 + (after_dash.len() - trimmed_item.len());
            active = trimmed_item;
        }

        while stack.last().is_some_and(|(si, _)| *si >= indent) {
            stack.pop();
        }

        let Some(colon_idx) = active.find(':') else {
            continue;
        };
        if colon_idx == 0 {
            continue;
        }
        // Ensure colon is a YAML mapping separator (followed by whitespace or end of line)
        let rest = &active[colon_idx + 1..];
        if !rest.is_empty() && !rest.starts_with(' ') && !rest.starts_with('\t') {
            continue;
        }

        let key = active[..colon_idx].trim().trim_matches(['"', '\'']);
        let after_colon = rest.trim();

        if after_colon.is_empty() {
            stack.push((indent, key.to_owned()));
        } else {
            let val = unquote_env_value(after_colon);
            if !val.is_empty() {
                let full_key = if stack.is_empty() {
                    key.to_owned()
                } else {
                    let mut k = String::new();
                    for (_, part) in &stack {
                        k.push_str(part);
                        k.push(':');
                    }
                    k.push_str(key);
                    k
                };
                out.push((full_key, val));
            }
        }
    }
    out
}

pub(super) fn parse_docker_compose_entries(content: &str) -> Vec<(String, String)> {
    // Reuse YAML flattener, which handles both `- KEY=VALUE` environment lists
    // and nested `services:<svc>:environment:<KEY>: <VAL>` / `image:` mappings.
    parse_yaml_config_entries(content)
}

/// Strips `//` line comments, `/* ... */` block comments, and trailing commas from JSONC
/// while preserving string literals intact.
pub(super) fn strip_jsonc(input: &str) -> String {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut no_comments = String::with_capacity(len);
    let mut i = 0;
    let mut in_string = false;

    while i < len {
        let b = bytes[i];
        if in_string {
            no_comments.push(b as char);
            if b == b'\\' && i + 1 < len {
                i += 1;
                no_comments.push(bytes[i] as char);
            } else if b == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }

        if b == b'"' {
            in_string = true;
            no_comments.push('"');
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
                    no_comments.push('\n');
                }
                i += 1;
            }
            i = (i + 2).min(len);
            continue;
        }

        no_comments.push(b as char);
        i += 1;
    }

    // Second pass: remove trailing commas before `}` or `]`.
    let nb = no_comments.as_bytes();
    let nlen = nb.len();
    let mut out = String::with_capacity(nlen);
    let mut j = 0;
    in_string = false;
    while j < nlen {
        let b = nb[j];
        if in_string {
            out.push(b as char);
            if b == b'\\' && j + 1 < nlen {
                j += 1;
                out.push(nb[j] as char);
            } else if b == b'"' {
                in_string = false;
            }
            j += 1;
            continue;
        }
        if b == b'"' {
            in_string = true;
            out.push('"');
            j += 1;
            continue;
        }
        if b == b',' {
            let mut k = j + 1;
            while k < nlen && nb[k].is_ascii_whitespace() {
                k += 1;
            }
            if k < nlen && (nb[k] == b'}' || nb[k] == b']') {
                j += 1;
                continue;
            }
        }
        out.push(b as char);
        j += 1;
    }
    out
}

// ---------------------------------------------------------------------------
// Wrangler (.toml / .jsonc / .json) Processing
// ---------------------------------------------------------------------------

