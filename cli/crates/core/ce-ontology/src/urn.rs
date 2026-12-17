use std::fmt;
use std::path::Path;

use crate::OntologyError;

/// Strongly typed, zero-copy parser and model for CodeExplorer URNs and entity IDs.
///
/// Safely handles Windows drive letters (`C:/...`), generic type parameters (`Dictionary<string, int>`),
/// canonical `urn:ce:{ws}:...` resource URNs, and colons in identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Urn<'a> {
    pub raw: &'a str,
    pub prefix: &'a str,
    pub domain: &'a str,
    pub sub_domain: Option<&'a str>,
    pub path: Option<&'a str>,
    pub kind: Option<&'a str>,
    pub name: Option<&'a str>,
    pub line: Option<i32>,
}

impl<'a> Urn<'a> {
    /// Attempts to parse a CodeExplorer URN or graph node ID into a structured [`Urn`].
    /// Returns `None` if `raw` is empty or whitespace-only.
    pub fn try_parse(raw: &'a str) -> Option<Self> {
        let text = raw.trim();
        if text.is_empty() {
            return None;
        }

        // 1. Canonical URN: `urn:ce:{ws}:{domain}:{subDomain}:{kind}:{name}`
        if text
            .as_bytes()
            .get(..7)
            .is_some_and(|b| b.eq_ignore_ascii_case(b"urn:ce:"))
        {
            return Some(parse_urn_ce(text));
        }

        // 2. Standard format: `{prefix}:{domain}:{rest}`
        let Some(first_colon) = text.find(':') else {
            return Some(Self::bare(text, "", text));
        };
        if first_colon == text.len() - 1 {
            return Some(Self::bare(text, "", text));
        }

        let prefix = &text[..first_colon];
        let remainder = &text[first_colon + 1..];

        let Some(second_colon) = remainder.find(':') else {
            return Some(Self::bare(text, prefix, remainder));
        };
        if second_colon == 0 {
            return Some(Self::bare(text, prefix, remainder));
        }

        let domain = &remainder[..second_colon];
        let body = &remainder[second_colon + 1..];

        if (prefix.eq_ignore_ascii_case("fn") || prefix.eq_ignore_ascii_case("ty"))
            && !matches!(
                domain.to_ascii_lowercase().as_str(),
                "symbol"
                    | "sym"
                    | "function"
                    | "fn"
                    | "method"
                    | "m"
                    | "type"
                    | "ty"
                    | "member"
                    | "mb"
                    | "project"
                    | "proj"
                    | "p"
                    | "file"
                    | "f"
                    | "folder"
                    | "dir"
                    | "res"
                    | "endpoint"
                    | "ep"
            )
        {
            return Some(Self {
                raw: text,
                prefix: "",
                domain: prefix,
                sub_domain: Some(domain),
                path: None,
                kind: None,
                name: (!body.is_empty()).then_some(body),
                line: None,
            });
        }

        let urn = match domain.to_ascii_lowercase().as_str() {
            "symbol" | "sym" | "function" | "fn" | "method" | "m" | "type" | "ty" | "member"
            | "mb" => {
                parse_symbol(text, prefix, domain, body)
            }
            "project" | "proj" | "p" => {
                let proj_path = body.trim_end_matches(':');
                let name = Path::new(proj_path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.is_empty());
                Self {
                    raw: text,
                    prefix,
                    domain,
                    sub_domain: None,
                    path: Some(proj_path),
                    kind: None,
                    name,
                    line: None,
                }
            }
            "file" | "f" | "folder" | "dir" => {
                let name = Path::new(body)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.is_empty());
                Self {
                    raw: text,
                    prefix,
                    domain,
                    sub_domain: None,
                    path: Some(body),
                    kind: None,
                    name,
                    line: None,
                }
            }
            "res" => parse_resource(text, prefix, domain, body),
            "endpoint" | "ep" => match body.rfind(':') {
                Some(lc) if lc > 0 => Self {
                    raw: text,
                    prefix,
                    domain,
                    sub_domain: None,
                    path: Some(&body[..lc]),
                    kind: Some(&body[lc + 1..]),
                    name: None,
                    line: None,
                },
                _ => Self {
                    raw: text,
                    prefix,
                    domain,
                    sub_domain: None,
                    path: Some(body),
                    kind: None,
                    name: None,
                    line: None,
                },
            },
            "service" | "s" | "externalservice" | "es" | "database" | "db" | "table" | "tbl"
            | "topic" | "top" | "package" | "pkg" | "app" | "worker" | "w" | "library" | "lib"
            | "clitool" | "cli" | "dataset" | "ds" | "procedure" | "proc" | "query" | "q"
            | "entrypoint" | "entry" => {
                let name = body.rsplit(':').next();
                Self {
                    raw: text,
                    prefix,
                    domain,
                    sub_domain: None,
                    path: Some(body),
                    kind: None,
                    name,
                    line: None,
                }
            }
            _ => Self {
                raw: text,
                prefix,
                domain,
                sub_domain: None,
                path: Some(body),
                kind: None,
                name: None,
                line: None,
            },
        };

        Some(urn)
    }

    /// Parses a CodeExplorer URN, returning `Err(OntologyError::InvalidUrn)` if empty.
    pub fn parse(raw: &'a str) -> Result<Self, OntologyError> {
        Self::try_parse(raw).ok_or_else(|| OntologyError::InvalidUrn(raw.to_owned()))
    }

    #[inline]
    const fn bare(raw: &'a str, prefix: &'a str, domain: &'a str) -> Self {
        Self {
            raw,
            prefix,
            domain,
            sub_domain: None,
            path: None,
            kind: None,
            name: None,
            line: None,
        }
    }

    pub fn is_symbol(&self) -> bool {
        !self.domain.is_empty()
            && matches!(
                self.domain.to_ascii_lowercase().as_str(),
                "sym"
                    | "symbol"
                    | "function"
                    | "type"
                    | "ty"
                    | "member"
                    | "mb"
                    | "fn"
                    | "method"
                    | "m"
            )
    }

    pub fn is_file(&self) -> bool {
        !self.domain.is_empty()
            && matches!(self.domain.to_ascii_lowercase().as_str(), "f" | "file")
    }

    pub fn is_procedure(&self) -> bool {
        !self.domain.is_empty()
            && matches!(self.domain.to_ascii_lowercase().as_str(), "proc" | "procedure")
    }

    pub fn is_project(&self) -> bool {
        !self.domain.is_empty()
            && matches!(
                self.domain.to_ascii_lowercase().as_str(),
                "p" | "project" | "proj"
            )
    }

    pub fn is_package(&self) -> bool {
        !self.domain.is_empty()
            && matches!(self.domain.to_ascii_lowercase().as_str(), "pkg" | "package")
    }

    pub fn has_declaring_file_path(&self) -> bool {
        self.is_symbol() || self.is_file() || self.is_procedure()
    }

    /// Extracts the normalized declaring file path (preserving Windows drive letters like `C:/`).
    pub fn declaring_file_path(&self) -> Option<String> {
        if !self.has_declaring_file_path() {
            return None;
        }
        let p = self.path?;
        if p.is_empty() {
            return None;
        }
        let search_start = if p.len() >= 2
            && p.as_bytes()[0].is_ascii_alphabetic()
            && p.as_bytes()[1] == b':'
        {
            2
        } else {
            0
        };
        let sliced = match p[search_start..].find(':') {
            Some(rel) => &p[..search_start + rel],
            None => p,
        };
        Some(sliced.replace('\\', "/"))
    }

    pub fn is_external_or_package(&self) -> bool {
        let dom = self.domain.to_ascii_lowercase();
        if matches!(
            dom.as_str(),
            "pkg"
                | "package"
                | "exttype"
                | "es"
                | "externalservice"
                | "cloud"
                | "cloudservice"
                | "service_target"
        ) {
            return true;
        }
        if dom == "res" {
            if self
                .sub_domain
                .is_some_and(|s| s.eq_ignore_ascii_case("service"))
                && self.kind.is_some_and(|k| k.eq_ignore_ascii_case("external"))
            {
                return true;
            }
            if self
                .sub_domain
                .is_some_and(|s| s.eq_ignore_ascii_case("cloud"))
            {
                return true;
            }
        }
        false
    }

    pub fn is_external_or_package_id(id: &str) -> bool {
        if id.trim().is_empty() {
            return false;
        }
        if let Some(urn) = Urn::try_parse(id)
            && !urn.domain.is_empty()
        {
            return urn.is_external_or_package();
        }
        let lower = id.to_ascii_lowercase();
        lower.contains(":pkg:")
            || lower.contains(":package:")
            || lower.contains(":exttype:")
            || lower.contains(":es:")
            || lower.contains(":externalservice:")
            || lower.contains(":service_target:")
            || lower.contains(":cloud:")
            || lower.contains(":res:service:external:")
            || lower.contains(":res:cloud:")
    }
}

impl fmt::Display for Urn<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.raw)
    }
}

fn parse_symbol<'a>(raw: &'a str, prefix: &'a str, domain: &'a str, body: &'a str) -> Urn<'a> {
    let Some(last_colon) = body.rfind(':') else {
        return Urn {
            raw,
            prefix,
            domain,
            sub_domain: None,
            path: None,
            kind: None,
            name: Some(body),
            line: None,
        };
    };
    if last_colon == 0 {
        return Urn {
            raw,
            prefix,
            domain,
            sub_domain: None,
            path: None,
            kind: None,
            name: Some(body),
            line: None,
        };
    }

    let last_seg = &body[last_colon + 1..];
    let (name, line, remainder) = if let Ok(parsed_line) = last_seg.parse::<i32>() {
        let before_line = &body[..last_colon];
        let Some(sec_last) = before_line.rfind(':') else {
            return Urn {
                raw,
                prefix,
                domain,
                sub_domain: None,
                path: None,
                kind: None,
                name: Some(before_line),
                line: Some(parsed_line),
            };
        };
        if sec_last == 0 {
            return Urn {
                raw,
                prefix,
                domain,
                sub_domain: None,
                path: None,
                kind: None,
                name: Some(before_line),
                line: Some(parsed_line),
            };
        }
        (
            &before_line[sec_last + 1..],
            Some(parsed_line),
            &before_line[..sec_last],
        )
    } else {
        (last_seg, None, &body[..last_colon])
    };

    let has_win_drive = remainder.len() >= 2
        && remainder.as_bytes()[0].is_ascii_alphabetic()
        && remainder.as_bytes()[1] == b':';
    let (path, kind) = match remainder.rfind(':') {
        Some(kc) if kc > 0 && !(has_win_drive && kc == 1) => {
            (&remainder[..kc], Some(&remainder[kc + 1..]))
        }
        _ => (remainder, None),
    };

    Urn {
        raw,
        prefix,
        domain,
        sub_domain: None,
        path: Some(path),
        kind,
        name: Some(name),
        line,
    }
}

fn parse_resource<'a>(raw: &'a str, prefix: &'a str, domain: &'a str, body: &'a str) -> Urn<'a> {
    let mut parts = body.splitn(3, ':');
    let sub_domain = parts.next();
    let kind = parts.next();
    let name = parts.next();
    Urn {
        raw,
        prefix,
        domain,
        sub_domain,
        path: None,
        kind,
        name,
        line: None,
    }
}

fn parse_urn_ce(text: &str) -> Urn<'_> {
    // Format: urn:ce:{ws}:{domain}:{subDomain}:{kind}:{name}
    let mut colons = text.match_indices(':').map(|(idx, _)| idx);
    let _c1 = colons.next(); // after "urn"
    let _c2 = colons.next(); // after "ce"
    let Some(c3) = colons.next() else {
        let ws = &text[7..];
        return Urn::bare(text, "urn:ce", ws);
    };

    let prefix = &text[..c3]; // "urn:ce:{ws}"
    let after_c3 = &text[c3 + 1..];
    let Some(c4_rel) = after_c3.find(':') else {
        return Urn::bare(text, prefix, after_c3);
    };
    let domain = &after_c3[..c4_rel];
    let after_c4 = &after_c3[c4_rel + 1..];

    let mut rest = after_c4.splitn(3, ':');
    let sub_domain = rest.next();
    let kind = rest.next();
    let name = rest.next();

    Urn {
        raw: text,
        prefix,
        domain,
        sub_domain,
        path: None,
        kind,
        name,
        line: None,
    }
}
