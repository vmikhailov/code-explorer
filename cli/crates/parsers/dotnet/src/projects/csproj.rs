//! Pure UAST MSBuild project & property-sheet manifest parser (`.csproj`, `.fsproj`, `.vbproj`,
//! `Directory.Build.props`, `Directory.Packages.props`).
//!
//! Zero `std::fs`: parses only `ctx.source` into `ProjectDeclaration` or `PropertySheetDeclaration`
//! + `PackageDependency` + `ProjectReference` + `BuildProperty` + `FileEntry`.

use ce_parser_sdk::{
    ParseContext, ParseResult, ParserId, ProjectParser, line_span, subslice_offset,
};
use ce_uast::{
    DependencyScope, FileEntryKind, NodeId, NodePayload, ProjectRefKind, ProjectRoleHint,
    PropertySheetKind, SourceSlice, TextSpan, UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("dotnet.csproj");

pub const DOTNET_PREFERRED_PARSERS: &[ParserId] = &[
    files::csharp::ID,
    files::fsharp::ID,
    files::vb::ID,
    files::razor::ID,
    files::xaml::ID,
    files::bicep::ID,
    ce_parser_common::json::ID,
    ce_parser_common::xml::ID,
    ce_parser_common::sql::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct CsprojParser;

impl ProjectParser for CsprojParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "dotnet"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &[
            "*.csproj",
            "*.fsproj",
            "*.vbproj",
            "Directory.Build.props",
            "Directory.Packages.props",
            "packages.config",
        ]
    }

    fn is_aggregator_manifest(&self, file_name: &str) -> bool {
        file_name.eq_ignore_ascii_case("Directory.Build.props")
            || file_name.eq_ignore_ascii_case("Directory.Packages.props")
            || file_name.eq_ignore_ascii_case("packages.config")
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        (low.starts_with("appsettings") && low.ends_with(".json"))
            || low == "web.config"
            || low == "app.config"
            || low == "launchsettings.json"
            || low == "global.json"
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["bin", "obj", ".vs", "packages", "TestResults"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        DOTNET_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let fname = ctx.file_name();
        let is_build_props = fname.eq_ignore_ascii_case("Directory.Build.props");
        let is_pkg_props = fname.eq_ignore_ascii_case("Directory.Packages.props")
            || fname.eq_ignore_ascii_case("packages.config");

        let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
        let mut deps = Vec::new();
        let mut proj_refs = Vec::new();
        let mut props = Vec::new();
        let mut entries = Vec::new();

        let mut sdk_val: Option<&str> = None;
        let mut output_type: Option<&str> = None;
        let mut assembly_name: Option<&str> = None;
        let mut is_test_prop = false;
        let mut has_test_pkg = false;
        let mut pending_pkg: Option<(SourceSlice, TextSpan)> = None;
        let mut pending_ivt_attr = false;

        let mut line_start = 0usize;
        let mut line_idx = 0u32;
        for raw_line in source.split_inclusive('\n') {
            parse_msbuild_line(
                source,
                raw_line,
                line_start,
                line_idx,
                &mut arena,
                &mut deps,
                &mut proj_refs,
                &mut props,
                &mut entries,
                &mut sdk_val,
                &mut output_type,
                &mut assembly_name,
                &mut is_test_prop,
                &mut has_test_pkg,
                &mut pending_pkg,
                &mut pending_ivt_attr,
            );
            line_start += raw_line.len();
            line_idx += 1;
        }
        if line_start < source.len() {
            parse_msbuild_line(
                source,
                &source[line_start..],
                line_start,
                line_idx,
                &mut arena,
                &mut deps,
                &mut proj_refs,
                &mut props,
                &mut entries,
                &mut sdk_val,
                &mut output_type,
                &mut assembly_name,
                &mut is_test_prop,
                &mut has_test_pkg,
                &mut pending_pkg,
                &mut pending_ivt_attr,
            );
        }
        if let Some((p_slice, p_sp)) = pending_pkg.take() {
            deps.push(arena.alloc(
                p_sp,
                NodePayload::PackageDependency {
                    name: p_slice,
                    version: SourceSlice::EMPTY,
                    scope: DependencyScope::Runtime,
                    is_workspace_inherited: true,
                },
            ));
        }

        let eco = arena.intern_str("dotnet");
        let dep_range = arena.push_children(&deps);
        let prop_range = arena.push_children(&props);
        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: source.lines().count().saturating_sub(1) as u32,
            end_col: 0,
        };

        let root_child = if is_build_props || is_pkg_props {
            let kind = if is_pkg_props {
                PropertySheetKind::PackageVersions
            } else {
                PropertySheetKind::BuildProps
            };
            arena.alloc(
                doc_span,
                NodePayload::PropertySheetDeclaration {
                    ecosystem: eco,
                    kind,
                    extends: SourceSlice::EMPTY,
                    dependencies: dep_range,
                    properties: prop_range,
                },
            )
        } else {
            let stem = ctx.file_stem();
            let proj_name = assembly_name.unwrap_or(stem);
            let name_slice = arena.intern_str(proj_name);
            let pkg_slice = arena.intern_str(proj_name);
            let ptype = match sdk_val {
                Some(s) if s.contains("Web") => "aspnet",
                Some(s) if s.contains("Worker") => "worker",
                Some(s) if s.contains("Razor") => "razor",
                _ => "dotnet",
            };
            let ptype_slice = arena.intern_str(ptype);
            let low_name = proj_name.to_ascii_lowercase();
            let is_test = is_test_prop
                || has_test_pkg
                || low_name.ends_with(".tests")
                || low_name.ends_with(".test")
                || low_name.ends_with("tests");
            let role_hint = if is_test {
                ProjectRoleHint::TestSuite
            } else if sdk_val.is_some_and(|s| s.contains("Web") || s.contains("Worker")) {
                ProjectRoleHint::Service
            } else if output_type.is_some_and(|o| o.eq_ignore_ascii_case("Exe")) {
                ProjectRoleHint::Cli
            } else {
                ProjectRoleHint::Library
            };
            let ref_range = arena.push_children(&proj_refs);
            let entry_range = arena.push_children(&entries);
            arena.alloc(
                doc_span,
                NodePayload::ProjectDeclaration {
                    name: name_slice,
                    package_name: pkg_slice,
                    ecosystem: eco,
                    project_type: ptype_slice,
                    role_hint,
                    is_test,
                    dependencies: dep_range,
                    project_refs: ref_range,
                    properties: prop_range,
                    entries: entry_range,
                },
            )
        };

        let children = arena.push_children(&[root_child]);
        let doc = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, doc);
        arena.root = Some(doc);
        Ok((arena, doc))
    }
}

#[allow(clippy::too_many_arguments)]
fn parse_msbuild_line<'a>(
    source: &'a str,
    raw_line: &'a str,
    line_start: usize,
    line_0based: u32,
    arena: &mut UastArena,
    deps: &mut Vec<NodeId>,
    proj_refs: &mut Vec<NodeId>,
    props: &mut Vec<NodeId>,
    entries: &mut Vec<NodeId>,
    sdk_val: &mut Option<&'a str>,
    output_type: &mut Option<&'a str>,
    assembly_name: &mut Option<&'a str>,
    is_test_prop: &mut bool,
    has_test_pkg: &mut bool,
    pending_pkg: &mut Option<(SourceSlice, TextSpan)>,
    pending_ivt_attr: &mut bool,
) {
    let raw_no_bom = raw_line.strip_prefix('\u{feff}').unwrap_or(raw_line);
    let trimmed = raw_no_bom.trim();
    if trimmed.is_empty() || trimmed.starts_with("<!--") {
        return;
    }
    let bom_len = raw_line.len() - raw_no_bom.len();
    let abs_start = line_start + bom_len + (raw_no_bom.len() - raw_no_bom.trim_start().len());
    let sp = line_span(abs_start, abs_start + trimmed.len(), line_0based);

    if let Some((p_slice, p_sp)) = *pending_pkg {
        if trimmed.starts_with("</PackageReference") || trimmed.starts_with("</PackageVersion") {
            *pending_pkg = None;
            deps.push(arena.alloc(
                p_sp,
                NodePayload::PackageDependency {
                    name: p_slice,
                    version: SourceSlice::EMPTY,
                    scope: DependencyScope::Runtime,
                    is_workspace_inherited: true,
                },
            ));
            return;
        }
        if let Some((tag, val)) = extract_simple_xml_property(trimmed)
            && (tag == "Version" || tag == "VersionOverride")
            && !val.is_empty()
        {
            let v_off = subslice_offset(source, val);
            let v_slice = SourceSlice::new(v_off, v_off + val.len());
            *pending_pkg = None;
            deps.push(arena.alloc(
                p_sp,
                NodePayload::PackageDependency {
                    name: p_slice,
                    version: v_slice,
                    scope: DependencyScope::Runtime,
                    is_workspace_inherited: false,
                },
            ));
            return;
        }
    }

    if *pending_ivt_attr {
        if trimmed.starts_with("</AssemblyAttribute") {
            *pending_ivt_attr = false;
            return;
        }
        if let Some((tag, val)) = extract_simple_xml_property(trimmed)
            && tag == "_Parameter1"
            && !val.is_empty()
        {
            let k = arena.intern_str("InternalsVisibleTo");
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
    }

    // `<Project Sdk="Microsoft.NET.Sdk.Web">`
    if trimmed.starts_with("<Project")
        && let Some(sdk) = extract_xml_attr(trimmed, "Sdk")
    {
        *sdk_val = Some(sdk);
        let k = arena.intern_str("Sdk");
        let off = subslice_offset(source, sdk);
        props.push(arena.alloc(
            sp,
            NodePayload::BuildProperty {
                key: k,
                value: SourceSlice::new(off, off + sdk.len()),
            },
        ));
    }

    // `<PackageReference Include="Dapper" Version="2.1.0" />` or `<PackageVersion Include="..." Version="..." />`
    if (trimmed.contains("<PackageReference") || trimmed.contains("<PackageVersion"))
        && let Some(pkg) = extract_xml_attr(trimmed, "Include")
            .or_else(|| extract_xml_attr(trimmed, "Update"))
    {
        let ver = extract_xml_attr(trimmed, "Version")
            .or_else(|| extract_xml_attr(trimmed, "VersionOverride"))
            .or_else(|| {
                let gt = trimmed.find('>')?;
                let inner = trimmed[gt + 1..].trim_start();
                let (tag, val) = extract_simple_xml_property(inner)?;
                (tag == "Version" || tag == "VersionOverride").then_some(val)
            });
        let low = pkg.to_ascii_lowercase();
        if low.contains("xunit")
            || low.contains("nunit")
            || low.contains("mstest")
            || low == "microsoft.net.test.sdk"
        {
            *has_test_pkg = true;
        }
        let p_off = subslice_offset(source, pkg);
        let v_slice = match ver {
            Some(v) => {
                let v_off = subslice_offset(source, v);
                SourceSlice::new(v_off, v_off + v.len())
            }
            None => SourceSlice::EMPTY,
        };
        let name_slice = SourceSlice::new(p_off, p_off + pkg.len());
        if ver.is_none()
            && !trimmed.ends_with("/>")
            && !trimmed.contains("</PackageReference>")
            && !trimmed.contains("</PackageVersion>")
        {
            if let Some((prev_slice, prev_sp)) = pending_pkg.replace((name_slice, sp)) {
                deps.push(arena.alloc(
                    prev_sp,
                    NodePayload::PackageDependency {
                        name: prev_slice,
                        version: SourceSlice::EMPTY,
                        scope: DependencyScope::Runtime,
                        is_workspace_inherited: true,
                    },
                ));
            }
        } else {
            deps.push(arena.alloc(
                sp,
                NodePayload::PackageDependency {
                    name: name_slice,
                    version: v_slice,
                    scope: DependencyScope::Runtime,
                    is_workspace_inherited: ver.is_none(),
                },
            ));
        }
    }

    // `<package id="Newtonsoft.Json" version="13.0.3" targetFramework="net48" />` (`packages.config`)
    if trimmed.starts_with("<package ")
        && let Some(pkg) = extract_xml_attr(trimmed, "id")
    {
        let ver = extract_xml_attr(trimmed, "version");
        let low = pkg.to_ascii_lowercase();
        if low.contains("xunit")
            || low.contains("nunit")
            || low.contains("mstest")
            || low == "microsoft.net.test.sdk"
        {
            *has_test_pkg = true;
        }
        let p_off = subslice_offset(source, pkg);
        let v_slice = match ver {
            Some(v) => {
                let v_off = subslice_offset(source, v);
                SourceSlice::new(v_off, v_off + v.len())
            }
            None => SourceSlice::EMPTY,
        };
        deps.push(arena.alloc(
            sp,
            NodePayload::PackageDependency {
                name: SourceSlice::new(p_off, p_off + pkg.len()),
                version: v_slice,
                scope: DependencyScope::Runtime,
                is_workspace_inherited: false,
            },
        ));
    }

    // `<Reference Include="System.Buffers, Version=4.0.3.0, ..." />` (legacy .NET Framework `.csproj`)
    if trimmed.starts_with("<Reference ")
        && let Some(inc) = extract_xml_attr(trimmed, "Include")
    {
        let pkg = inc.split(',').next().unwrap_or(inc).trim();
        if !pkg.is_empty() {
            let ver = inc
                .split(',')
                .skip(1)
                .find_map(|part| part.trim().strip_prefix("Version="))
                .map(str::trim)
                .filter(|v| !v.is_empty());
            let p_off = subslice_offset(source, pkg);
            let v_slice = match ver {
                Some(v) => {
                    let v_off = subslice_offset(source, v);
                    SourceSlice::new(v_off, v_off + v.len())
                }
                None => SourceSlice::EMPTY,
            };
            deps.push(arena.alloc(
                sp,
                NodePayload::PackageDependency {
                    name: SourceSlice::new(p_off, p_off + pkg.len()),
                    version: v_slice,
                    scope: DependencyScope::Runtime,
                    is_workspace_inherited: false,
                },
            ));
        }
    }

    // `<InternalsVisibleTo Include="MyApp.Tests" />` (SDK-style friend assembly item)
    if trimmed.contains("<InternalsVisibleTo")
        && let Some(inc) = extract_xml_attr(trimmed, "Include")
            .or_else(|| extract_xml_attr(trimmed, "Update"))
    {
        for raw_friend in inc.split(';') {
            let friend = raw_friend.trim();
            if friend.is_empty() {
                continue;
            }
            let k = arena.intern_str("InternalsVisibleTo");
            let off = subslice_offset(source, friend);
            props.push(arena.alloc(
                sp,
                NodePayload::BuildProperty {
                    key: k,
                    value: SourceSlice::new(off, off + friend.len()),
                },
            ));
        }
    }

    // `<AssemblyAttribute Include="System.Runtime.CompilerServices.InternalsVisibleTo">`
    if trimmed.contains("<AssemblyAttribute")
        && let Some(inc) = extract_xml_attr(trimmed, "Include")
        && inc
            .rsplit('.')
            .next()
            .is_some_and(|t| t.eq_ignore_ascii_case("InternalsVisibleTo") || t.eq_ignore_ascii_case("InternalsVisibleToAttribute"))
    {
        if let Some(gt) = trimmed.find('>')
            && let Some((tag, val)) = extract_simple_xml_property(trimmed[gt + 1..].trim_start())
            && tag == "_Parameter1"
            && !val.is_empty()
        {
            let k = arena.intern_str("InternalsVisibleTo");
            let off = subslice_offset(source, val);
            props.push(arena.alloc(
                sp,
                NodePayload::BuildProperty {
                    key: k,
                    value: SourceSlice::new(off, off + val.len()),
                },
            ));
        } else if !trimmed.ends_with("/>") && !trimmed.contains("</AssemblyAttribute>") {
            *pending_ivt_attr = true;
        }
    }

    // `<ProjectReference Include="..\Core\Core.csproj" />`
    if trimmed.contains("<ProjectReference")
        && let Some(inc) = extract_xml_attr(trimmed, "Include")
    {
        let off = subslice_offset(source, inc);
        proj_refs.push(arena.alloc(
            sp,
            NodePayload::ProjectReference {
                target_path: SourceSlice::new(off, off + inc.len()),
                alias: SourceSlice::EMPTY,
                kind: ProjectRefKind::ProjectRef,
            },
        ));
    }

    // Simple MSBuild properties `<TargetFramework>net9.0</TargetFramework>`, `<Nullable>enable</Nullable>`, etc.
    if let Some((tag, val)) = extract_simple_xml_property(trimmed) {
        match tag {
            "OutputType" => *output_type = Some(val),
            "AssemblyName" => *assembly_name = Some(val),
            "IsTestProject" if val.eq_ignore_ascii_case("true") => *is_test_prop = true,
            _ => {}
        }
        let k = arena.intern_str(tag);
        let off = subslice_offset(source, val);
        props.push(arena.alloc(
            sp,
            NodePayload::BuildProperty {
                key: k,
                value: SourceSlice::new(off, off + val.len()),
            },
        ));
    }

    // Explicit file entries `<Compile Include="..." />`, `<Content Include="..." />`, `<Compile Remove="..." />`
    for (tag, kind) in [
        ("<Compile", FileEntryKind::Source),
        ("<Content", FileEntryKind::Content),
        ("<EmbeddedResource", FileEntryKind::Resource),
    ] {
        if trimmed.contains(tag) {
            if let Some(inc) = extract_xml_attr(trimmed, "Include") {
                let off = subslice_offset(source, inc);
                entries.push(arena.alloc(
                    sp,
                    NodePayload::FileEntry {
                        path: SourceSlice::new(off, off + inc.len()),
                        kind,
                    },
                ));
            } else if let Some(rem) = extract_xml_attr(trimmed, "Remove") {
                let off = subslice_offset(source, rem);
                entries.push(arena.alloc(
                    sp,
                    NodePayload::FileEntry {
                        path: SourceSlice::new(off, off + rem.len()),
                        kind: FileEntryKind::Excluded,
                    },
                ));
            }
        }
    }
}

fn extract_xml_attr<'a>(line: &'a str, attr: &str) -> Option<&'a str> {
    let mut search_from = 0usize;
    while let Some(rel) = line[search_from..].find(attr) {
        let idx = search_from + rel;
        search_from = idx + attr.len();
        let boundary_ok = idx == 0
            || line.as_bytes()[idx - 1].is_ascii_whitespace();
        if !boundary_ok {
            continue;
        }
        let rest = &line[idx + attr.len()..];
        let Some(after_eq) = rest.trim_start().strip_prefix('=') else {
            continue;
        };
        let after_eq = after_eq.trim_start();
        let Some(quote) = after_eq.chars().next().filter(|&c| c == '"' || c == '\'') else {
            continue;
        };
        let inner = &after_eq[1..];
        let Some(end) = inner.find(quote) else {
            continue;
        };
        let val = inner[..end].trim();
        if !val.is_empty() {
            return Some(val);
        }
    }
    None
}

fn extract_simple_xml_property(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix('<')?;
    if rest.starts_with('/') || rest.starts_with('!') || rest.starts_with('?') {
        return None;
    }
    let gt = rest.find('>')?;
    let header = &rest[..gt];
    if header.ends_with('/') {
        return None;
    }
    let tag = header.split_whitespace().next()?;
    if tag.is_empty()
        || !tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return None;
    }
    let body_and_tail = &rest[gt + 1..];
    let close = format!("</{tag}>");
    let end = body_and_tail.find(&close)?;
    let val = body_and_tail[..end].trim();
    if val.is_empty() || val.contains('<') {
        return None;
    }
    Some((tag, val))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ce_parser_sdk::ProjectParser;
    use ce_uast::NodePayload;

    #[test]
    fn csproj_parses_single_line_and_multiline_nested_package_version() {
        let xml = concat!(
            "<Project Sdk=\"Microsoft.NET.Sdk\">\n",
            "  <ItemGroup>\n",
            "    <PackageReference Include=\"Serilog\"><Version>3.1.1</Version></PackageReference>\n",
            "    <PackageReference Include=\"Dapper\">\n",
            "      <Version>2.1.35</Version>\n",
            "    </PackageReference>\n",
            "    <PackageReference Include=\"CentralPkg\">\n",
            "      <PrivateAssets>all</PrivateAssets>\n",
            "    </PackageReference>\n",
            "  </ItemGroup>\n",
            "</Project>\n",
        );
        let ctx = ParseContext::new("App/App.csproj", xml);
        let (arena, doc) = CsprojParser
            .parse_manifest_to_uast(&ctx)
            .expect("csproj parses");
        let NodePayload::Document { children } = arena.get(doc).expect("doc node").payload else {
            panic!("expected Document");
        };
        let proj_id = arena.children_of(children)[0];
        let NodePayload::ProjectDeclaration { dependencies, .. } =
            arena.get(proj_id).expect("project node").payload
        else {
            panic!("expected ProjectDeclaration");
        };
        let deps: Vec<(&str, &str, bool)> = arena
            .children_of(dependencies)
            .iter()
            .filter_map(|&id| match arena.get(id)?.payload {
                NodePayload::PackageDependency {
                    name,
                    version,
                    is_workspace_inherited,
                    ..
                } => Some((name.as_str(xml), version.as_str(xml), is_workspace_inherited)),
                _ => None,
            })
            .collect();
        assert_eq!(
            deps,
            vec![
                ("Serilog", "3.1.1", false),
                ("Dapper", "2.1.35", false),
                ("CentralPkg", "", true),
            ]
        );
    }

    #[test]
    fn packages_config_parses_legacy_nuget_dependencies() {
        let xml = concat!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n",
            "<packages>\n",
            "  <package id=\"Newtonsoft.Json\" version=\"13.0.3\" targetFramework=\"net48\" />\n",
            "  <package id=\"Dapper\" version=\"2.1.35\" targetFramework=\"net48\" />\n",
            "</packages>\n",
        );
        let ctx = ParseContext::new("LegacyApp/packages.config", xml);
        let (arena, doc) = CsprojParser
            .parse_manifest_to_uast(&ctx)
            .expect("packages.config parses");
        let NodePayload::Document { children } = arena.get(doc).expect("doc").payload else {
            panic!("expected Document");
        };
        let sheet_id = arena.children_of(children)[0];
        let NodePayload::PropertySheetDeclaration { dependencies, .. } =
            arena.get(sheet_id).expect("sheet").payload
        else {
            panic!("expected PropertySheetDeclaration");
        };
        let deps: Vec<(&str, &str)> = arena
            .children_of(dependencies)
            .iter()
            .filter_map(|&id| match arena.get(id)?.payload {
                NodePayload::PackageDependency { name, version, .. } => {
                    Some((name.as_str(xml), version.as_str(xml)))
                }
                _ => None,
            })
            .collect();
        assert_eq!(deps, vec![("Newtonsoft.Json", "13.0.3"), ("Dapper", "2.1.35")]);
    }

    #[test]
    fn csproj_parses_internals_visible_to_items_and_assembly_attributes() {
        let xml = concat!(
            "<Project Sdk=\"Microsoft.NET.Sdk\">\n",
            "  <ItemGroup>\n",
            "    <InternalsVisibleTo Include=\"Core.Tests;Core.Benchmarks\" />\n",
            "    <AssemblyAttribute Include=\"System.Runtime.CompilerServices.InternalsVisibleTo\">\n",
            "      <_Parameter1>Core.IntegrationTests</_Parameter1>\n",
            "    </AssemblyAttribute>\n",
            "  </ItemGroup>\n",
            "</Project>\n",
        );
        let ctx = ParseContext::new("Core/Core.csproj", xml);
        let (arena, doc) = CsprojParser
            .parse_manifest_to_uast(&ctx)
            .expect("csproj parses");
        let NodePayload::Document { children } = arena.get(doc).expect("doc").payload else {
            panic!("expected Document");
        };
        let proj_id = arena.children_of(children)[0];
        let NodePayload::ProjectDeclaration { properties, .. } =
            arena.get(proj_id).expect("project").payload
        else {
            panic!("expected ProjectDeclaration");
        };
        let friends: Vec<&str> = arena
            .children_of(properties)
            .iter()
            .filter_map(|&id| match arena.get(id)?.payload {
                NodePayload::BuildProperty { key, value }
                    if arena.slice_trimmed(key, xml) == "InternalsVisibleTo" =>
                {
                    Some(arena.slice_trimmed(value, xml))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            friends,
            vec!["Core.Tests", "Core.Benchmarks", "Core.IntegrationTests"]
        );
    }
}
