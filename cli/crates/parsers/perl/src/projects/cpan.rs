//! Pure UAST Perl CPAN manifest parser (`cpanfile`, `Makefile.PL`, `META.json`).
//!
//! Zero `std::fs`: parses only `ctx.source` into `ProjectDeclaration` + `PackageDependency`
//! + `BuildProperty`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser, line_span, subslice_offset};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRoleHint, SourceSlice, TextSpan,
    UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("perl.cpan");

pub const PERL_PREFERRED_PARSERS: &[ParserId] = &[
    files::perl::ID,
    ce_parser_common::json::ID,
    ce_parser_common::yaml::ID,
    ce_parser_common::sql::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct CpanParser;

impl ProjectParser for CpanParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "cpan"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["cpanfile", "Makefile.PL", "META.json"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        low == "cpanfile.snapshot" || low == "dist.ini" || low == "manifest" || low == ".perlcriticrc"
    }

    fn manifest_is_also_source(&self, file_name: &str) -> bool {
        file_name.eq_ignore_ascii_case("Makefile.PL")
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["local", "blib", "_build", ".carton"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        PERL_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let fname = ctx.file_name();
        let low_fname = fname.to_ascii_lowercase();

        let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: source.lines().count().saturating_sub(1) as u32,
            end_col: 0,
        };

        let mut deps = Vec::new();
        let mut props = Vec::new();
        let mut proj_name_opt: Option<String> = None;
        let mut is_web = false;

        if low_fname == "meta.json" {
            parse_meta_json(
                source,
                doc_span,
                &mut arena,
                &mut deps,
                &mut props,
                &mut proj_name_opt,
                &mut is_web,
            );
        } else if low_fname == "makefile.pl" {
            parse_makefile_pl(
                source,
                &mut arena,
                &mut deps,
                &mut props,
                &mut proj_name_opt,
                &mut is_web,
            );
        } else {
            parse_cpanfile(source, &mut arena, &mut deps, &mut props, &mut is_web);
        }

        let fallback = parent_dir_basename(ctx.file_path).unwrap_or("perl-app");
        let name = proj_name_opt.as_deref().unwrap_or(fallback);
        let role_hint = if is_web {
            ProjectRoleHint::Service
        } else {
            ProjectRoleHint::Library
        };

        let eco = arena.intern_str("cpan");
        let ptype = arena.intern_str("cpan");
        let name_slice = arena.intern_str(name);
        let dep_range = arena.push_children(&deps);
        let prop_range = arena.push_children(&props);

        let proj = arena.alloc(
            doc_span,
            NodePayload::ProjectDeclaration {
                name: name_slice,
                package_name: name_slice,
                ecosystem: eco,
                project_type: ptype,
                role_hint,
                is_test: false,
                dependencies: dep_range,
                project_refs: NodeRange::EMPTY,
                properties: prop_range,
                entries: NodeRange::EMPTY,
            },
        );
        let children = arena.push_children(&[proj]);
        let doc = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, doc);
        arena.root = Some(doc);
        Ok((arena, doc))
    }
}

fn parse_meta_json(
    source: &str,
    sp: TextSpan,
    arena: &mut UastArena,
    deps: &mut Vec<NodeId>,
    props: &mut Vec<NodeId>,
    proj_name: &mut Option<String>,
    is_web: &mut bool,
) {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(source) else {
        return;
    };
    if let Some(n) = val.get("name").and_then(|v| v.as_str()).map(str::trim)
        && !n.is_empty()
    {
        *proj_name = Some(n.to_owned());
    }
    if let Some(ver) = val.get("version").and_then(|v| v.as_str()).map(str::trim)
        && !ver.is_empty()
    {
        let k = arena.intern_str("version");
        let v = arena.intern_str(ver);
        props.push(arena.alloc(sp, NodePayload::BuildProperty { key: k, value: v }));
    }
    if let Some(prereqs) = val.get("prereqs").and_then(|v| v.as_object()) {
        for (phase, scope) in [
            ("runtime", DependencyScope::Runtime),
            ("test", DependencyScope::Test),
            ("build", DependencyScope::Build),
            ("configure", DependencyScope::Build),
            ("develop", DependencyScope::Dev),
        ] {
            if let Some(reqs) = prereqs
                .get(phase)
                .and_then(|p| p.get("requires"))
                .and_then(|r| r.as_object())
            {
                for (mod_name, ver_val) in reqs {
                    if mod_name == "perl" {
                        if let Some(vs) = ver_val.as_str() {
                            let k = arena.intern_str("perl");
                            let v = arena.intern_str(vs);
                            props.push(arena.alloc(
                                sp,
                                NodePayload::BuildProperty { key: k, value: v },
                            ));
                        }
                        continue;
                    }
                    classify_perl_module(mod_name, is_web);
                    let n_slice = arena.intern_str(mod_name);
                    let v_slice = ver_val
                        .as_str()
                        .map(|s| arena.intern_str(s))
                        .unwrap_or(SourceSlice::EMPTY);
                    deps.push(arena.alloc(
                        sp,
                        NodePayload::PackageDependency {
                            name: n_slice,
                            version: v_slice,
                            scope,
                            is_workspace_inherited: false,
                        },
                    ));
                }
            }
        }
    }
}

fn parse_cpanfile(
    source: &str,
    arena: &mut UastArena,
    deps: &mut Vec<NodeId>,
    props: &mut Vec<NodeId>,
    is_web: &mut bool,
) {
    let mut current_scope = DependencyScope::Runtime;
    let mut in_block = false;
    let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);

    for (line_idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let trimmed = raw_line.trim();
        let abs_start = line_start + (raw_line.len() - raw_line.trim_start().len());
        let sp = line_span(abs_start, abs_start + trimmed.len(), line_idx as u32);

        if !trimmed.is_empty() && !trimmed.starts_with('#') {
            if let Some(rest) = trimmed.strip_prefix("on ") {
                in_block = true;
                current_scope = parse_cpan_phase_scope(rest);
            } else if in_block && trimmed.starts_with('}') {
                in_block = false;
                current_scope = DependencyScope::Runtime;
            } else if let Some(rest) = trimmed
                .strip_prefix("requires ")
                .or_else(|| trimmed.strip_prefix("recommends "))
                .or_else(|| trimmed.strip_prefix("suggests "))
            {
                let scope = if trimmed.starts_with("suggests ") || trimmed.starts_with("recommends ")
                {
                    DependencyScope::Optional
                } else {
                    current_scope
                };
                let quoted = collect_quoted_strings(rest);
                if let Some(&mod_name) = quoted.first() {
                    if mod_name == "perl" {
                        if let Some(&ver) = quoted.get(1) {
                            let k = arena.intern_str("perl");
                            let off = subslice_offset(source, ver);
                            props.push(arena.alloc(
                                sp,
                                NodePayload::BuildProperty {
                                    key: k,
                                    value: SourceSlice::new(off, off + ver.len()),
                                },
                            ));
                        }
                    } else {
                        classify_perl_module(mod_name, is_web);
                        let n_off = subslice_offset(source, mod_name);
                        let v_slice = quoted.get(1).map_or(SourceSlice::EMPTY, |&v| {
                            let off = subslice_offset(source, v);
                            SourceSlice::new(off, off + v.len())
                        });
                        deps.push(arena.alloc(
                            sp,
                            NodePayload::PackageDependency {
                                name: SourceSlice::new(n_off, n_off + mod_name.len()),
                                version: v_slice,
                                scope,
                                is_workspace_inherited: false,
                            },
                        ));
                    }
                }
            }
        }
        line_start += raw_line.len();
    }
}

fn parse_makefile_pl(
    source: &str,
    arena: &mut UastArena,
    deps: &mut Vec<NodeId>,
    props: &mut Vec<NodeId>,
    proj_name: &mut Option<String>,
    is_web: &mut bool,
) {
    let mut active_scope: Option<DependencyScope> = None;
    let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);

    for (line_idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let trimmed = raw_line.trim();
        let abs_start = line_start + (raw_line.len() - raw_line.trim_start().len());
        let sp = line_span(abs_start, abs_start + trimmed.len(), line_idx as u32);

        if !trimmed.is_empty() && !trimmed.starts_with('#') {
            if let Some(scope) = active_scope {
                if trimmed.starts_with('}') {
                    active_scope = None;
                } else if let Some((lhs, rhs)) = trimmed.split_once("=>") {
                    let mod_name = extract_first_quoted(lhs).unwrap_or(lhs.trim());
                    if !mod_name.is_empty() {
                        classify_perl_module(mod_name, is_web);
                        let n_off = subslice_offset(source, mod_name);
                        let ver = extract_first_quoted(rhs).unwrap_or("");
                        let v_slice = if ver.is_empty() {
                            SourceSlice::EMPTY
                        } else {
                            let off = subslice_offset(source, ver);
                            SourceSlice::new(off, off + ver.len())
                        };
                        deps.push(arena.alloc(
                            sp,
                            NodePayload::PackageDependency {
                                name: SourceSlice::new(n_off, n_off + mod_name.len()),
                                version: v_slice,
                                scope,
                                is_workspace_inherited: false,
                            },
                        ));
                    }
                }
            } else if trimmed.starts_with("NAME")
                && let Some((_, rhs)) = trimmed.split_once("=>")
                && let Some(n) = extract_first_quoted(rhs)
            {
                *proj_name = Some(n.to_owned());
            } else if trimmed.starts_with("VERSION")
                && !trimmed.starts_with("VERSION_FROM")
                && let Some((_, rhs)) = trimmed.split_once("=>")
                && let Some(v) = extract_first_quoted(rhs)
            {
                let k = arena.intern_str("version");
                let off = subslice_offset(source, v);
                props.push(arena.alloc(
                    sp,
                    NodePayload::BuildProperty {
                        key: k,
                        value: SourceSlice::new(off, off + v.len()),
                    },
                ));
            } else if trimmed.starts_with("PREREQ_PM") && trimmed.contains('{') {
                active_scope = Some(DependencyScope::Runtime);
            } else if trimmed.starts_with("TEST_REQUIRES") && trimmed.contains('{') {
                active_scope = Some(DependencyScope::Test);
            } else if trimmed.starts_with("BUILD_REQUIRES") && trimmed.contains('{') {
                active_scope = Some(DependencyScope::Build);
            }
        }
        line_start += raw_line.len();
    }
}

fn parse_cpan_phase_scope(rest: &str) -> DependencyScope {
    let phase_head = rest.split("=>").next().unwrap_or(rest);
    let quoted = collect_quoted_strings(phase_head);
    let mut scope = DependencyScope::Runtime;
    let tokens: Vec<String> = if !quoted.is_empty() {
        quoted.into_iter().map(|s| s.to_ascii_lowercase()).collect()
    } else {
        phase_head
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase())
            .collect()
    };
    for tok in tokens {
        match tok.as_str() {
            "test" => return DependencyScope::Test,
            "develop" => scope = DependencyScope::Dev,
            "build" | "configure" if scope == DependencyScope::Runtime => {
                scope = DependencyScope::Build;
            }
            _ => {}
        }
    }
    scope
}

fn classify_perl_module(mod_name: &str, is_web: &mut bool) {
    if matches!(
        mod_name,
        "Mojolicious" | "Catalyst" | "Catalyst::Runtime" | "Dancer" | "Dancer2" | "Plack"
    ) || mod_name.starts_with("Catalyst::")
        || mod_name.starts_with("Mojolicious::")
        || mod_name.starts_with("Dancer2::")
    {
        *is_web = true;
    }
}

fn extract_first_quoted(s: &str) -> Option<&str> {
    collect_quoted_strings(s).into_iter().next()
}

fn collect_quoted_strings(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'#' {
            break;
        }
        if b == b'\'' || b == b'"' {
            let q = b;
            let start = i + 1;
            let mut j = start;
            while j < bytes.len() && bytes[j] != q {
                j += 1;
            }
            if j < bytes.len() {
                let inner = s[start..j].trim();
                if !inner.is_empty() {
                    out.push(inner);
                }
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn parent_dir_basename(rel_path: &str) -> Option<&str> {
    let norm = rel_path.trim_end_matches(['/', '\\']);
    let (dir, _) = norm.rsplit_once(['/', '\\'])?;
    let base = dir.rsplit(['/', '\\']).next().unwrap_or(dir);
    (!base.is_empty()).then_some(base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpanfile_matches_exact_phase_tokens() {
        let src = r#"
requires 'Mojolicious', '>= 9.0';
on 'test' => sub {
    requires 'Test::More', '0.98';
};
on 'develop' => sub {
    requires 'Perl::Critic';
};
"#;
        let (arena, _) = CpanParser
            .parse_manifest_to_uast(&ParseContext::new("cpanfile", src))
            .expect("cpanfile");
        let scopes: Vec<(&str, DependencyScope)> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::PackageDependency { name, scope, .. } => {
                    Some((arena.slice_trimmed(*name, src), *scope))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            scopes,
            vec![
                ("Mojolicious", DependencyScope::Runtime),
                ("Test::More", DependencyScope::Test),
                ("Perl::Critic", DependencyScope::Dev),
            ]
        );
    }
}
