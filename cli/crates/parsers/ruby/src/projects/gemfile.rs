//! Pure UAST Ruby Bundler & Gemspec project manifest parser (`Gemfile`, `*.gemspec`).
//!
//! Zero `std::fs`: parses only `ctx.source` into `ProjectDeclaration` + `PackageDependency`
//! + `BuildProperty`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser, line_span, subslice_offset};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRoleHint, SourceSlice, TextSpan,
    UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("ruby.gemfile");

pub const RUBY_PREFERRED_PARSERS: &[ParserId] = &[
    files::ruby::ID,
    files::erb::ID,
    ce_parser_common::yaml::ID,
    ce_parser_common::json::ID,
    ce_parser_common::sql::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct GemfileParser;

impl ProjectParser for GemfileParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "rubygems"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["Gemfile", "*.gemspec"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        low == "gemfile.lock"
            || low == "config.ru"
            || low == "database.yml"
            || low == "routes.rb"
            || low == ".rubocop.yml"
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["vendor", ".bundle", "tmp", "log", "coverage"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        RUBY_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let fname = ctx.file_name();
        let is_gemspec = fname.to_ascii_lowercase().ends_with(".gemspec");

        let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
        let mut deps = Vec::new();
        let mut props = Vec::new();
        let mut spec_name: Option<&str> = None;
        let mut is_web = false;
        let mut is_worker = false;
        let mut has_runtime_test_gem = false;
        let mut has_non_test_runtime_gem = false;
        let mut current_scope = DependencyScope::Runtime;
        let mut in_group = false;

        let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
        let mut line_idx = 0u32;
        for raw_line in body.split_inclusive('\n') {
            parse_ruby_manifest_line(
                source,
                raw_line,
                line_start,
                line_idx,
                is_gemspec,
                &mut arena,
                &mut deps,
                &mut props,
                &mut spec_name,
                &mut is_web,
                &mut is_worker,
                &mut has_runtime_test_gem,
                &mut has_non_test_runtime_gem,
                &mut current_scope,
                &mut in_group,
            );
            line_start += raw_line.len();
            line_idx += 1;
        }
        if line_start < source.len() {
            parse_ruby_manifest_line(
                source,
                &source[line_start..],
                line_start,
                line_idx,
                is_gemspec,
                &mut arena,
                &mut deps,
                &mut props,
                &mut spec_name,
                &mut is_web,
                &mut is_worker,
                &mut has_runtime_test_gem,
                &mut has_non_test_runtime_gem,
                &mut current_scope,
                &mut in_group,
            );
        }

        let fallback = if is_gemspec {
            ctx.file_stem()
        } else {
            parent_dir_basename(ctx.file_path).unwrap_or("ruby-app")
        };
        let proj_name = spec_name.unwrap_or(fallback);
        let is_test = !is_gemspec
            && !is_web
            && !is_worker
            && has_runtime_test_gem
            && !has_non_test_runtime_gem;
        let role_hint = if is_test {
            ProjectRoleHint::TestSuite
        } else if is_web {
            ProjectRoleHint::Service
        } else if is_worker {
            ProjectRoleHint::Application
        } else {
            ProjectRoleHint::Library
        };

        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: source.lines().count().saturating_sub(1) as u32,
            end_col: 0,
        };
        let eco = arena.intern_str("rubygems");
        let ptype = arena.intern_str(if is_gemspec { "gemspec" } else { "bundler" });
        let name_slice = arena.intern_str(proj_name);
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
                is_test,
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

#[allow(clippy::too_many_arguments)]
fn parse_ruby_manifest_line<'a>(
    source: &'a str,
    raw_line: &'a str,
    line_start: usize,
    line_0based: u32,
    is_gemspec: bool,
    arena: &mut UastArena,
    deps: &mut Vec<NodeId>,
    props: &mut Vec<NodeId>,
    spec_name: &mut Option<&'a str>,
    is_web: &mut bool,
    is_worker: &mut bool,
    has_runtime_test_gem: &mut bool,
    has_non_test_runtime_gem: &mut bool,
    current_scope: &mut DependencyScope,
    in_group: &mut bool,
) {
    let trimmed = raw_line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return;
    }
    let abs_start = line_start + (raw_line.len() - raw_line.trim_start().len());
    let sp = line_span(abs_start, abs_start + trimmed.len(), line_0based);

    if is_gemspec {
        if trimmed.contains(".name")
            && let Some((_, rhs)) = trimmed.split_once('=')
            && let Some(val) = extract_quoted_str(rhs)
        {
            *spec_name = Some(val);
            return;
        }
        if trimmed.contains(".version")
            && let Some((_, rhs)) = trimmed.split_once('=')
            && let Some(val) = extract_quoted_str(rhs)
        {
            let k = arena.intern_str("version");
            let off = subslice_offset(source, val);
            props.push(arena.alloc(
                sp,
                NodePayload::BuildProperty {
                    key: k,
                    value: SourceSlice::new(off, off + val.len()),
                },
            ));
            return;
        }
        for (method, scope) in [
            ("add_development_dependency", DependencyScope::Dev),
            ("add_runtime_dependency", DependencyScope::Runtime),
            ("add_dependency", DependencyScope::Runtime),
        ] {
            if let Some(pos) = trimmed.find(method) {
                let rest = &trimmed[pos + method.len()..];
                let quoted = collect_quoted_strings(rest);
                if let Some(&gem_name) = quoted.first() {
                    classify_gem(gem_name, is_web, is_worker);
                    let ver_slice = quoted.get(1).map_or(SourceSlice::EMPTY, |&v| {
                        let off = subslice_offset(source, v);
                        SourceSlice::new(off, off + v.len())
                    });
                    let off = subslice_offset(source, gem_name);
                    deps.push(arena.alloc(
                        sp,
                        NodePayload::PackageDependency {
                            name: SourceSlice::new(off, off + gem_name.len()),
                            version: ver_slice,
                            scope,
                            is_workspace_inherited: false,
                        },
                    ));
                }
                return;
            }
        }
        return;
    }

    // Gemfile: `ruby '3.3.0'`
    if let Some(rest) = trimmed.strip_prefix("ruby ")
        && let Some(ver) = extract_quoted_str(rest)
    {
        let k = arena.intern_str("ruby");
        let off = subslice_offset(source, ver);
        props.push(arena.alloc(
            sp,
            NodePayload::BuildProperty {
                key: k,
                value: SourceSlice::new(off, off + ver.len()),
            },
        ));
        return;
    }

    // `group :development, :test do`
    if trimmed.starts_with("group ") && trimmed.ends_with("do") {
        *in_group = true;
        let low = trimmed.to_ascii_lowercase();
        *current_scope = if low.contains(":test") && !low.contains(":development") {
            DependencyScope::Test
        } else if low.contains(":development") || low.contains(":test") {
            DependencyScope::Dev
        } else {
            DependencyScope::Runtime
        };
        return;
    }
    if *in_group && trimmed == "end" {
        *in_group = false;
        *current_scope = DependencyScope::Runtime;
        return;
    }

    // `gem 'rails', '~> 7.1'`
    if let Some(rest) = trimmed.strip_prefix("gem ") {
        let quoted = collect_quoted_strings(rest);
        if let Some(&gem_name) = quoted.first() {
            classify_gem(gem_name, is_web, is_worker);
            if *current_scope == DependencyScope::Runtime {
                if is_ruby_test_framework_gem(gem_name) {
                    *has_runtime_test_gem = true;
                } else {
                    *has_non_test_runtime_gem = true;
                }
            }
            let ver_slice = quoted.get(1).map_or(SourceSlice::EMPTY, |&v| {
                let off = subslice_offset(source, v);
                SourceSlice::new(off, off + v.len())
            });
            let off = subslice_offset(source, gem_name);
            deps.push(arena.alloc(
                sp,
                NodePayload::PackageDependency {
                    name: SourceSlice::new(off, off + gem_name.len()),
                    version: ver_slice,
                    scope: *current_scope,
                    is_workspace_inherited: false,
                },
            ));
        }
    }
}

fn is_ruby_test_framework_gem(gem_name: &str) -> bool {
    matches!(
        gem_name.to_ascii_lowercase().as_str(),
        "rspec" | "rspec-core" | "minitest" | "cucumber" | "capybara" | "test-unit" | "spinach"
    )
}

fn classify_gem(gem_name: &str, is_web: &mut bool, is_worker: &mut bool) {
    let low = gem_name.to_ascii_lowercase();
    if matches!(low.as_str(), "rails" | "sinatra" | "hanami" | "roda" | "grape") {
        *is_web = true;
    } else if matches!(low.as_str(), "sidekiq" | "good_job" | "resque") {
        *is_worker = true;
    }
}

fn extract_quoted_str(s: &str) -> Option<&str> {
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

    fn ruby_role(path: &str, src: &str) -> (ProjectRoleHint, bool) {
        let (arena, _) = GemfileParser
            .parse_manifest_to_uast(&ParseContext::new(path, src))
            .expect("ruby manifest");
        arena
            .nodes
            .iter()
            .find_map(|n| match &n.payload {
                NodePayload::ProjectDeclaration {
                    role_hint, is_test, ..
                } => Some((*role_hint, *is_test)),
                _ => None,
            })
            .expect("ProjectDeclaration")
    }

    #[test]
    fn ruby_is_test_uses_runtime_test_gems_not_name_suffix() {
        assert_eq!(
            ruby_role("billing_spec/Gemfile", "gem 'rails'\ngroup :test do\n  gem 'rspec'\nend\n"),
            (ProjectRoleHint::Service, false)
        );
        assert_eq!(
            ruby_role("qa/Gemfile", "gem 'rspec'\ngem 'capybara'\n"),
            (ProjectRoleHint::TestSuite, true)
        );
    }
}
