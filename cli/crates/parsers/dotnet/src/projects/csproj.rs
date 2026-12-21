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
    files::t4::ID,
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
            "*.sqlproj",
            "*.proj",
            "*.dcproj",
            "*.shproj",
            "*.projitems",
            "*.njsproj",
            "Directory.Build.props",
            "Directory.Packages.props",
            "packages.config",
        ]
    }

    fn is_aggregator_manifest(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        low == "directory.build.props"
            || low == "directory.packages.props"
            || low == "packages.config"
            || low.ends_with(".projitems")
            || low.ends_with(".proj")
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
        let fname_low = fname.to_ascii_lowercase();
        let is_build_props = fname_low == "directory.build.props"
            || fname_low.ends_with(".projitems")
            || fname_low.ends_with(".proj");
        let is_pkg_props = fname_low == "directory.packages.props" || fname_low == "packages.config";
        let is_dcproj = fname_low.ends_with(".dcproj");
        let is_njsproj = fname_low.ends_with(".njsproj");
        let is_sqlproj = fname_low.ends_with(".sqlproj");

        let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
        let mut deps = Vec::new();
        let mut proj_refs = Vec::new();
        let mut props = Vec::new();
        let mut entries = Vec::new();

        let mut sdk_val: Option<&str> = None;
        let mut sdk_is_web = false;
        let mut sdk_is_test = false;
        let mut is_aspire_apphost = false;
        let mut has_aspnet_pkg = false;
        let mut output_type: Option<&str> = None;
        let mut assembly_name: Option<&str> = None;
        let mut is_test_prop = false;
        let mut has_test_pkg = false;
        let mut is_app_ui = false;
        let mut pending_pkg: Option<(SourceSlice, TextSpan)> = None;
        let mut pending_ivt_attr = false;
        let mut in_comment = false;

        let mut line_start = 0usize;
        let mut line_idx = 0u32;
        for raw_line in source.split_inclusive('\n') {
            for_each_xml_chunk(raw_line, &mut in_comment, |chunk_off, chunk| {
                parse_msbuild_line(
                    source,
                    chunk,
                    line_start + chunk_off,
                    line_idx,
                    &mut arena,
                    &mut deps,
                    &mut proj_refs,
                    &mut props,
                    &mut entries,
                    &mut sdk_val,
                    &mut sdk_is_web,
                    &mut sdk_is_test,
                    &mut is_aspire_apphost,
                    &mut has_aspnet_pkg,
                    &mut output_type,
                    &mut assembly_name,
                    &mut is_test_prop,
                    &mut has_test_pkg,
                    &mut is_app_ui,
                    &mut pending_pkg,
                    &mut pending_ivt_attr,
                );
            });
            line_start += raw_line.len();
            line_idx += 1;
        }
        if line_start < source.len() {
            for_each_xml_chunk(&source[line_start..], &mut in_comment, |chunk_off, chunk| {
                parse_msbuild_line(
                    source,
                    chunk,
                    line_start + chunk_off,
                    line_idx,
                    &mut arena,
                    &mut deps,
                    &mut proj_refs,
                    &mut props,
                    &mut entries,
                    &mut sdk_val,
                    &mut sdk_is_web,
                    &mut sdk_is_test,
                    &mut is_aspire_apphost,
                    &mut has_aspnet_pkg,
                    &mut output_type,
                    &mut assembly_name,
                    &mut is_test_prop,
                    &mut has_test_pkg,
                    &mut is_app_ui,
                    &mut pending_pkg,
                    &mut pending_ivt_attr,
                );
            });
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

        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: source.lines().count().saturating_sub(1) as u32,
            end_col: 0,
        };

        // Implicit MSBuild Web SDK framework reference (`Microsoft.AspNetCore.App`).
        if !is_build_props && !is_pkg_props && sdk_is_web && !has_aspnet_pkg {
            let aspnet_name = arena.intern_str("Microsoft.AspNetCore.App");
            deps.push(arena.alloc(
                doc_span,
                NodePayload::PackageDependency {
                    name: aspnet_name,
                    version: SourceSlice::EMPTY,
                    scope: DependencyScope::Runtime,
                    is_workspace_inherited: false,
                },
            ));
        }

        let eco = arena.intern_str("dotnet");
        let dep_range = arena.push_children(&deps);
        let prop_range = arena.push_children(&props);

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
            let ptype = if is_dcproj {
                "docker-compose"
            } else if is_njsproj {
                "nodejs"
            } else if is_sqlproj {
                "sqlproj"
            } else if is_aspire_apphost {
                "aspire"
            } else if sdk_is_web {
                "aspnet"
            } else {
                match sdk_val {
                    Some(s) if s.contains("Web") => "aspnet",
                    Some(s) if s.contains("Worker") => "worker",
                    Some(s) if s.contains("Razor") => "razor",
                    _ => "dotnet",
                }
            };
            let ptype_slice = arena.intern_str(ptype);
            let is_test = is_test_prop || has_test_pkg || sdk_is_test;
            let role_hint = if is_test {
                ProjectRoleHint::TestSuite
            } else if is_aspire_apphost {
                ProjectRoleHint::Library
            } else if is_app_ui
                || output_type.is_some_and(|o| o.eq_ignore_ascii_case("WinExe"))
            {
                ProjectRoleHint::Application
            } else if is_dcproj
                || sdk_is_web
                || sdk_val.is_some_and(|s| s.contains("Web") || s.contains("Worker"))
            {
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
    sdk_is_web: &mut bool,
    sdk_is_test: &mut bool,
    is_aspire_apphost: &mut bool,
    has_aspnet_pkg: &mut bool,
    output_type: &mut Option<&'a str>,
    assembly_name: &mut Option<&'a str>,
    is_test_prop: &mut bool,
    has_test_pkg: &mut bool,
    is_app_ui: &mut bool,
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

    // `<Project Sdk="Microsoft.NET.Sdk.Web">` or `<Sdk Name="MSTest.Sdk" />`
    let matched_sdk = if starts_with_xml_tag(trimmed, "Project") {
        extract_xml_attr(trimmed, "Sdk")
    } else if starts_with_xml_tag(trimmed, "Sdk") {
        extract_xml_attr(trimmed, "Name")
    } else {
        None
    };
    if let Some(sdk) = matched_sdk {
        if sdk_val.is_none() || starts_with_xml_tag(trimmed, "Project") {
            *sdk_val = Some(sdk);
        }
        record_sdk_flags(sdk, sdk_is_web, sdk_is_test, is_aspire_apphost);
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
        if pkg.eq_ignore_ascii_case("Microsoft.AspNetCore.App") {
            *has_aspnet_pkg = true;
        }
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
            || low.starts_with("tunit")
            || low.starts_with("microsoft.testing.platform")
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
            || low.starts_with("tunit")
            || low.starts_with("microsoft.testing.platform")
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
            "IsTestProject"
            | "IsTestingPlatformApplication"
            | "EnableMSTestRunner"
            | "UseMicrosoftTestingPlatformRunner"
                if val.eq_ignore_ascii_case("true") =>
            {
                *is_test_prop = true
            }
            "UseMaui" | "UseWPF" | "UseWindowsForms" if val.eq_ignore_ascii_case("true") => {
                *is_app_ui = true
            }
            "PackAsTool" if val.eq_ignore_ascii_case("true") => {
                *output_type = Some("Exe");
                *sdk_is_web = false;
                *sdk_val = None;
            }
            "ProjectTypeGuids"
                if val
                    .to_ascii_lowercase()
                    .contains("349c5851-65df-11da-9384-00065b846f21") =>
            {
                *sdk_is_web = true
            }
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

fn find_tag_close(s: &str) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (i, b) in s.bytes().enumerate() {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(i),
            None => {}
        }
    }
    None
}

fn for_each_xml_chunk<'a>(
    raw_line: &'a str,
    in_comment: &mut bool,
    mut f: impl FnMut(usize, &'a str),
) {
    let trimmed_check = raw_line.strip_prefix('\u{feff}').unwrap_or(raw_line).trim();
    if trimmed_check.is_empty() {
        return;
    }
    let mut pos = if raw_line.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };
    let len = raw_line.len();
    while pos < len {
        if *in_comment {
            if let Some(end_rel) = raw_line[pos..].find("-->") {
                pos += end_rel + 3;
                *in_comment = false;
                continue;
            } else {
                break;
            }
        }
        let rest = &raw_line[pos..];
        let ws = rest.len() - rest.trim_start().len();
        pos += ws;
        if pos >= len {
            break;
        }
        let rest = &raw_line[pos..];
        if rest.starts_with("<!--") {
            *in_comment = true;
            pos += 4;
            continue;
        }
        if !rest.starts_with('<') {
            if let Some(next_lt) = rest.find('<') {
                pos += next_lt;
                continue;
            } else {
                break;
            }
        }
        let Some(gt_rel) = find_tag_close(rest) else {
            f(pos, rest);
            break;
        };
        let header = &rest[1..gt_rel];
        let is_simple_open = !header.starts_with('/')
            && !header.starts_with('!')
            && !header.starts_with('?')
            && !header.trim_end().ends_with('/');
        if is_simple_open
            && let Some(tag) = header.split_whitespace().next()
            && !tag.is_empty()
            && tag
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            let after_gt = &rest[gt_rel + 1..];
            if let Some(next_lt) = after_gt.find('<') {
                let inner = &after_gt[..next_lt];
                let tail = &after_gt[next_lt..];
                if !inner.trim().is_empty()
                    && let Some(after_slash) = tail.strip_prefix("</")
                    && let Some(after_tag) = after_slash.strip_prefix(tag)
                    && after_tag.starts_with('>')
                {
                    let chunk_end = pos + gt_rel + 1 + next_lt + 2 + tag.len() + 1;
                    f(pos, &raw_line[pos..chunk_end]);
                    pos = chunk_end;
                    continue;
                }
            }
        }
        let chunk_end = pos + gt_rel + 1;
        f(pos, &raw_line[pos..chunk_end]);
        pos = chunk_end;
    }
}

fn starts_with_xml_tag(trimmed: &str, tag: &str) -> bool {
    let Some(after_lt) = trimmed.strip_prefix('<') else {
        return false;
    };
    let Some(rest) = after_lt.strip_prefix(tag) else {
        return false;
    };
    rest.as_bytes()
        .first()
        .is_some_and(|b| b.is_ascii_whitespace() || *b == b'>' || *b == b'/')
}

fn record_sdk_flags(
    sdk: &str,
    sdk_is_web: &mut bool,
    sdk_is_test: &mut bool,
    is_aspire_apphost: &mut bool,
) {
    for part in sdk.split(';') {
        let base = part.split('/').next().unwrap_or(part).trim();
        let low = base.to_ascii_lowercase();
        if low == "microsoft.net.sdk.web" {
            *sdk_is_web = true;
        }
        if low == "mstest.sdk" || low.contains("test.sdk") || low.starts_with("tunit") {
            *sdk_is_test = true;
        }
        if low.contains("aspire.apphost") || low.ends_with("apphost.sdk") {
            *is_aspire_apphost = true;
        }
    }
}

fn extract_simple_xml_property(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix('<')?;
    if rest.starts_with('/') || rest.starts_with('!') || rest.starts_with('?') {
        return None;
    }
    let gt = find_tag_close(rest)?;
    let header = &rest[..gt];
    if header.trim_end().ends_with('/') {
        return None;
    }
    let tag = header.split_whitespace().next()?;
    if tag.is_empty()
        || !tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return None;
    }
    let body_and_tail = &rest[gt + 1..];
    let next_lt = body_and_tail.find('<')?;
    let val = body_and_tail[..next_lt].trim();
    if val.is_empty() {
        return None;
    }
    let tail = &body_and_tail[next_lt..];
    let after_slash = tail.strip_prefix("</")?;
    let after_tag = after_slash.strip_prefix(tag)?;
    if !after_tag.starts_with('>') {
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

    #[test]
    fn csproj_parses_single_line_and_role_hints_accurately() {
        fn role_of(path: &str, xml: &str) -> (ProjectRoleHint, bool) {
            let ctx = ParseContext::new(path, xml);
            let (arena, doc) = CsprojParser.parse_manifest_to_uast(&ctx).expect("parses");
            let NodePayload::Document { children } = arena.get(doc).expect("doc").payload else {
                panic!("expected Document");
            };
            let proj_id = arena.children_of(children)[0];
            let NodePayload::ProjectDeclaration {
                role_hint, is_test, ..
            } = arena.get(proj_id).expect("project").payload
            else {
                panic!("expected ProjectDeclaration");
            };
            (role_hint, is_test)
        }

        assert_eq!(
            role_of(
                "Tools/MyCli/MyCli.csproj",
                "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><OutputType>Exe</OutputType></PropertyGroup></Project>"
            ),
            (ProjectRoleHint::Cli, false)
        );
        assert_eq!(
            role_of(
                "Tests/MsTestApp.csproj",
                "<Project Sdk=\"MSTest.Sdk/3.8.0\"><PropertyGroup><OutputType>Exe</OutputType></PropertyGroup></Project>"
            ),
            (ProjectRoleHint::TestSuite, true)
        );
        assert_eq!(
            role_of(
                "Tests/AspireTests.csproj",
                "<Project Sdk=\"Aspire.AppHost.Sdk/9.0.0\"><PropertyGroup><OutputType>Exe</OutputType></PropertyGroup><ItemGroup><PackageReference Include=\"xunit.v3.mtp-v2\" Version=\"1.0.0\" /></ItemGroup></Project>"
            ),
            (ProjectRoleHint::TestSuite, true)
        );
        assert_eq!(
            role_of(
                "Orchestration/AppHost.csproj",
                "<Project Sdk=\"Aspire.AppHost.Sdk/9.0.0\"><PropertyGroup><OutputType>Exe</OutputType></PropertyGroup></Project>"
            ),
            (ProjectRoleHint::Library, false)
        );
        assert_eq!(
            role_of(
                "Mobile/MauiApp.csproj",
                "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><UseMaui>true</UseMaui><OutputType Condition=\"'$(TargetFramework)' != 'net9.0-android'\">Exe</OutputType></PropertyGroup></Project>"
            ),
            (ProjectRoleHint::Application, false)
        );
        assert_eq!(
            role_of(
                "Components/UiKit.csproj",
                "<Project Sdk=\"Microsoft.NET.Sdk.Razor\"><PropertyGroup><TargetFramework>net9.0</TargetFramework></PropertyGroup></Project>"
            ),
            (ProjectRoleHint::Library, false)
        );
        assert_eq!(
            role_of(
                "util/Sql/Sql.sqlproj",
                "<Project Sdk=\"Microsoft.Build.Sql/0.2.0-preview\"><PropertyGroup><DSP>Microsoft.Data.Tools.Schema.Sql.Sql160DatabaseSchemaProvider</DSP></PropertyGroup></Project>"
            ),
            (ProjectRoleHint::Library, false)
        );
    }

    #[test]
    fn traversal_proj_emits_property_sheet_and_is_aggregator() {
        assert!(CsprojParser.is_aggregator_manifest("Bitwarden.Tests.proj"));
        assert!(!CsprojParser.is_aggregator_manifest("Sql.sqlproj"));

        let xml = r#"<Project Sdk="Microsoft.Build.Traversal/4.1.82">
  <ItemGroup>
    <ProjectReference Include="test/Core.Test/Core.Test.csproj" />
  </ItemGroup>
</Project>"#;
        let ctx = ParseContext::new("Bitwarden.Tests.proj", xml);
        let (arena, doc) = CsprojParser.parse_manifest_to_uast(&ctx).expect("parses");
        let NodePayload::Document { children } = arena.get(doc).expect("doc").payload else {
            panic!("expected Document");
        };
        let root_child = arena.children_of(children)[0];
        assert!(matches!(
            arena.get(root_child).expect("child").payload,
            NodePayload::PropertySheetDeclaration {
                kind: PropertySheetKind::BuildProps,
                ..
            }
        ));
    }
}
