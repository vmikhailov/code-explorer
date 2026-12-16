//! Pure in-memory `&str -> (UastArena, NodeId)` fixture tests for `ce-parser-dotnet` (zero `std::fs`).

use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_dotnet::files::{bicep, csharp, fsharp, razor, vb, xaml};
use ce_parser_dotnet::projects::{csproj, sln};
use ce_parser_sdk::{FileParser, ParseContext, ParserRegistry, ProjectParser};
use ce_uast::{NodePayload, ProjectRefKind, ProjectRoleHint, PropertySheetKind};

#[test]
fn csharp_emits_structural_uast_nodes() {
    let src = r#"
using System;
namespace Acme.Orders;
[ApiController]
public class OrdersController : ControllerBase {
    public async Task<int> GetAsync(int id) {
        try { return id; } catch (Exception) { /* ignored */ }
    }
}
"#;
    let ctx = ParseContext::new("OrdersController.cs", src);
    let (arena, root) = csharp::CSharpParser.parse_to_uast(&ctx).expect("parse C#");
    assert_eq!(arena.all_types.len(), 1);
    assert_eq!(arena.all_functions.len(), 1);
    assert_eq!(arena.all_imports.len(), 1);

    let mut has_commented_block = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id)
            && let NodePayload::BlockStatement { has_comment, .. } = &n.payload
            && *has_comment
        {
            has_commented_block = true;
        }
        true
    });
    assert!(has_commented_block, "BlockStatement.has_comment must be preserved");
}

#[test]
fn razor_splices_embedded_csharp_via_registry_and_splice_from() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    reg.register_platform(&DotnetPlatform);

    let src = r#"
@page "/orders/{id}"
@using Acme.Services
@inject IOrderService OrderService

<OrderHeader Title="Orders" />

@code {
    private async Task LoadOrdersAsync()
    {
        await OrderService.GetAllAsync();
    }
}
"#;
    let ctx = ParseContext::new("Pages/Orders.razor", src).with_registry(&reg);
    let (arena, root) = razor::RazorParser.parse_to_uast(&ctx).expect("parse Razor");
    assert!(arena.all_functions.iter().any(|&id| {
        arena.get(id).is_some_and(|n| match &n.payload {
            NodePayload::FunctionDeclaration { name, .. } => {
                arena.slice_trimmed(*name, src) == "LoadOrdersAsync"
            }
            _ => false,
        })
    }));
    let mut has_ui = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id)
            && let NodePayload::UiElement { tag_name, .. } = &n.payload
            && arena.slice_trimmed(*tag_name, src) == "OrderHeader"
        {
            has_ui = true;
        }
        true
    });
    assert!(has_ui);
}

#[test]
fn xaml_fsharp_vb_bicep_emit_pure_uast() {
    let xaml_src = r#"<Window x:Class="Acme.MainWindow" xmlns:c="clr-namespace:Acme.Controls"><c:OrderCard /><Button Click="OnSave" /></Window>"#;
    let (xa, _) = xaml::XamlParser
        .parse_to_uast(&ParseContext::new("MainWindow.axaml", xaml_src))
        .expect("xaml");
    assert!(!xa.all_imports.is_empty());

    let fs_src = "namespace Acme\nopen System\ntype Order = { Id: int }\nlet load x = x\n";
    let (fa, _) = fsharp::FSharpParser
        .parse_to_uast(&ParseContext::new("Order.fs", fs_src))
        .expect("fsharp");
    assert!(!fa.all_types.is_empty());

    let vb_src = "Imports System\nNamespace Acme\nPublic Class OrderService\nPublic Sub Run()\nEnd Sub\nEnd Class\nEnd Namespace\n";
    let (va, _) = vb::VbNetParser
        .parse_to_uast(&ParseContext::new("OrderService.vb", vb_src))
        .expect("vb");
    assert!(!va.all_types.is_empty());

    let bicep_src = "param loc string = 'eastus'\nresource db 'Microsoft.Sql/servers@2022-05-01' = {}\n";
    let (ba, _) = bicep::BicepParser
        .parse_to_uast(&ParseContext::new("main.bicep", bicep_src))
        .expect("bicep");
    assert!(!ba.all_types.is_empty());
}

#[test]
fn csproj_props_and_sln_emit_project_and_workspace_uast() {
    let csproj_src = r#"
<Project Sdk="Microsoft.NET.Sdk.Web">
  <PropertyGroup>
    <TargetFramework>net9.0</TargetFramework>
  </PropertyGroup>
  <ItemGroup>
    <PackageReference Include="Dapper" Version="2.1.35" />
    <PackageReference Include="Microsoft.EntityFrameworkCore" />
    <ProjectReference Include="..\Acme.Core\Acme.Core.csproj" />
  </ItemGroup>
</Project>
"#;
    let (pa, proot) = csproj::CsprojParser
        .parse_manifest_to_uast(&ParseContext::new("src/Acme.Api/Acme.Api.csproj", csproj_src))
        .expect("csproj");
    let mut found_proj = false;
    let mut found_dapper = false;
    let mut found_ref = false;
    pa.walk_preorder_pruning(proot, |id| {
        if let Some(n) = pa.get(id) {
            match &n.payload {
                NodePayload::ProjectDeclaration {
                    name,
                    role_hint,
                    is_test,
                    ..
                } => {
                    assert_eq!(pa.slice_trimmed(*name, csproj_src), "Acme.Api");
                    assert_eq!(*role_hint, ProjectRoleHint::Service);
                    assert!(!is_test);
                    found_proj = true;
                }
                NodePayload::PackageDependency {
                    name,
                    version,
                    is_workspace_inherited,
                    ..
                } => {
                    if pa.slice_trimmed(*name, csproj_src) == "Dapper" {
                        assert_eq!(pa.slice_trimmed(*version, csproj_src), "2.1.35");
                        assert!(!is_workspace_inherited);
                        found_dapper = true;
                    }
                }
                NodePayload::ProjectReference {
                    target_path, kind, ..
                } => {
                    assert_eq!(
                        pa.slice_trimmed(*target_path, csproj_src),
                        r"..\Acme.Core\Acme.Core.csproj"
                    );
                    assert_eq!(*kind, ProjectRefKind::ProjectRef);
                    found_ref = true;
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_proj && found_dapper && found_ref);

    let props_src = r#"
<Project>
  <PropertyGroup><ManagePackageVersionsCentrally>true</ManagePackageVersionsCentrally></PropertyGroup>
  <ItemGroup><PackageVersion Include="Microsoft.EntityFrameworkCore" Version="9.0.0" /></ItemGroup>
</Project>
"#;
    let (psa, psroot) = csproj::CsprojParser
        .parse_manifest_to_uast(&ParseContext::new("Directory.Packages.props", props_src))
        .expect("Directory.Packages.props");
    let mut found_sheet = false;
    psa.walk_preorder_pruning(psroot, |id| {
        if let Some(n) = psa.get(id)
            && let NodePayload::PropertySheetDeclaration { kind, .. } = &n.payload
        {
            assert_eq!(*kind, PropertySheetKind::PackageVersions);
            found_sheet = true;
        }
        true
    });
    assert!(found_sheet);

    let sln_src = r#"
Microsoft Visual Studio Solution File, Format Version 12.00
Project("{FAE04EC0-301F-11D3-BF4B-00C04F79EFBC}") = "Acme.Api", "src\Acme.Api\Acme.Api.csproj", "{11111111-1111-1111-1111-111111111111}"
EndProject
"#;
    let (sa, sroot) = sln::SlnParser
        .parse_manifest_to_uast(&ParseContext::new("Acme.sln", sln_src))
        .expect("sln");
    let mut found_ws = false;
    let mut found_member = false;
    sa.walk_preorder_pruning(sroot, |id| {
        if let Some(n) = sa.get(id) {
            match &n.payload {
                NodePayload::WorkspaceDeclaration { name, .. } => {
                    assert_eq!(sa.slice_trimmed(*name, sln_src), "Acme");
                    found_ws = true;
                }
                NodePayload::ProjectReference {
                    target_path, kind, ..
                } => {
                    assert_eq!(
                        sa.slice_trimmed(*target_path, sln_src),
                        r"src\Acme.Api\Acme.Api.csproj"
                    );
                    assert_eq!(*kind, ProjectRefKind::SolutionMember);
                    found_member = true;
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_ws && found_member);
}

#[test]
fn preferred_parsers_all_resolve_in_registry() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    reg.register_platform(&DotnetPlatform);
    for pp in reg.all_project_parsers() {
        for &pid in pp.preferred_parsers() {
            assert!(
                reg.get_file_parser(pid).is_some(),
                "ProjectParser '{}' references unregistered preferred ParserId '{}'",
                pp.id(),
                pid
            );
        }
    }
}

#[test]
fn csharp_string_literal_is_direct_literal_expression_not_syntax_list() {
    let src = r#"
public class LobbyController {
    [HttpGet("tournament-groups")]
    public void Get() { Log("hello"); }
}
"#;
    let (arena, root) = csharp::CSharpParser
        .parse_to_uast(&ParseContext::new("LobbyController.cs", src))
        .expect("parse C#");

    let mut found_route_lit = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id)
            && let NodePayload::Annotation { name, arguments } = &n.payload
            && arena.slice_trimmed(*name, src) == "HttpGet"
        {
            let args = arena.children_of(*arguments);
            assert_eq!(args.len(), 1);
            let expr_id = match arena.get(args[0]).map(|a| &a.payload) {
                Some(NodePayload::Argument {
                    expression: Some(e),
                    ..
                }) => *e,
                other => panic!("expected Argument with expression, got {other:?}"),
            };
            match arena.get(expr_id).map(|e| &e.payload) {
                Some(NodePayload::LiteralExpression { value, .. }) => {
                    assert_eq!(arena.slice_trimmed(*value, src), "\"tournament-groups\"");
                    found_route_lit = true;
                }
                other => panic!("expected direct LiteralExpression, got {other:?}"),
            }
        }
        true
    });
    assert!(found_route_lit, "expected HttpGet route literal");
}

#[test]
fn csproj_handles_leading_utf8_bom_for_sdk_detection() {
    let src = "\u{feff}<Project Sdk=\"Microsoft.NET.Sdk.Web\">\r\n  <PropertyGroup>\r\n    <TargetFramework>net8.0</TargetFramework>\r\n  </PropertyGroup>\r\n</Project>\r\n";
    let (arena, root) = csproj::CsprojParser
        .parse_manifest_to_uast(&ParseContext::new("Api/Api.csproj", src))
        .expect("parse BOM csproj");

    let mut found_web = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id)
            && let NodePayload::ProjectDeclaration {
                project_type,
                role_hint,
                ..
            } = &n.payload
        {
            assert_eq!(arena.slice_trimmed(*project_type, src), "aspnet");
            assert_eq!(*role_hint, ProjectRoleHint::Service);
            found_web = true;
        }
        true
    });
    assert!(found_web, "expected ProjectDeclaration with aspnet/Service");
}

#[test]
fn csharp_pkg2_grammar_constructs_parse_without_syntax_errors() {
    let src = r#"
using System;
using System.Runtime.CompilerServices;

namespace Acme.Pkg2;

public ref partial struct FastParser
{
    public static string Format(bool async, scoped params ReadOnlySpan<int> items)
    {
        if (async)
        {
            return Format(async: false, items);
        }
        var json = $"{{{string.Join(",", items.ToArray())}}}";
        var isComment = items is [.., 47];
        return isComment ? json : "";
    }

    public static void Write(ref byte destination, int offset, byte token, object op)
    {
        Unsafe.Add(ref destination, offset) = token;
        if (op is string await)
        {
            _ = await.Length;
        }
    }

    public static object QueryWithDiscard(int[] xs, int[] ys) =>
        from _ in xs
        let _ = 1
        join _ in ys on 1 equals 1
        select 42;
}

public union Result(Result.Ok, Result.Err)
{
    public sealed record Ok(int Value);
    public sealed record Err(string Message);
}
"#;
    let ctx = ParseContext::new("FastParser.cs", src);
    let (arena, _root) = csharp::CSharpParser
        .parse_to_uast(&ctx)
        .expect("parse modern C#");
    assert!(
        arena.syntax_errors.is_empty(),
        "unexpected C# syntax errors: {:?}",
        arena.syntax_errors
    );
    assert!(arena.all_types.len() >= 2);
    assert!(arena.all_functions.len() >= 2);
}
