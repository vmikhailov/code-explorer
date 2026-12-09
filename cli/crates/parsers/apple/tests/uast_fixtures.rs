//! Pure in-memory `&str -> (UastArena, NodeId)` fixture tests for `ce-parser-apple` (zero `std::fs`).

use ce_parser_apple::ApplePlatform;
use ce_parser_apple::files::{objc, swift};
use ce_parser_apple::projects::swift_pm::SwiftPmParser;
use ce_parser_common::CommonPlatform;
use ce_parser_sdk::{FileParser, ParseContext, ParserRegistry, ProjectParser};
use ce_uast::{NodePayload, ProjectRoleHint};

#[test]
fn swift_emits_imports_types_bases_methods_and_calls() {
    let src = r#"
import Foundation

protocol OrderStore {
    func load(id: String) -> Int
}

public class OrderClient: OrderStore {
    public let baseUrl: String

    public init(baseUrl: String) {
        self.baseUrl = baseUrl
    }

    public func load(id: String) -> Int {
        do {
            let url = URL(string: "https://api.orders.internal/v1/items")
            return fetch(url)
        } catch {
            // ignored
            return 0
        }
    }
}
"#;
    let ctx = ParseContext::new("Sources/OrderClient.swift", src);
    let (arena, root) = swift::SwiftParser.parse_to_uast(&ctx).expect("parse Swift");
    assert_eq!(arena.all_imports.len(), 1);
    assert_eq!(arena.all_types.len(), 2);
    assert!(arena.all_functions.len() >= 3);
    assert!(!arena.all_calls.is_empty());

    let mut found_base = false;
    let mut found_catch = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::BaseTypeClause { type_ref, .. } => {
                    if let Some(tr) = arena.get(*type_ref)
                        && let NodePayload::TypeReference { name, .. } = &tr.payload
                        && arena.slice_trimmed(*name, src) == "OrderStore"
                    {
                        found_base = true;
                    }
                }
                NodePayload::CatchClause { .. } => found_catch = true,
                _ => {}
            }
        }
        true
    });
    assert!(found_base && found_catch);
}

#[test]
fn objc_emits_imports_interfaces_properties_methods_and_message_sends() {
    let src = r#"
#import <Foundation/Foundation.h>
@import UIKit;

@protocol SyncDelegate <NSObject>
- (void)didFinishSync;
@end

@interface OrdersClient : NSObject <SyncDelegate>
@property (nonatomic, copy) NSString *baseUrl;
- (void)fetchOrders;
@end

@implementation OrdersClient
- (void)fetchOrders {
    NSURL *url = [NSURL URLWithString:@"https://api.orders.internal/v1/items"];
    [self didFinishSync];
}
@end
"#;
    let ctx = ParseContext::new("Sources/OrdersClient.m", src);
    let (arena, root) = objc::ObjcParser.parse_to_uast(&ctx).expect("parse ObjC");
    assert_eq!(arena.all_imports.len(), 2);
    assert_eq!(arena.all_types.len(), 3);
    assert!(arena.all_functions.len() >= 3);
    assert!(!arena.all_calls.is_empty());

    let mut found_prop = false;
    let mut found_base = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::MemberDeclaration { name, .. } => {
                    if arena.slice_trimmed(*name, src) == "baseUrl" {
                        found_prop = true;
                    }
                }
                NodePayload::BaseTypeClause { type_ref, .. } => {
                    if let Some(tr) = arena.get(*type_ref)
                        && let NodePayload::TypeReference { name, .. } = &tr.payload
                        && arena.slice_trimmed(*name, src) == "NSObject"
                    {
                        found_base = true;
                    }
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_prop && found_base);
}

#[test]
fn swift_pm_podfile_and_pbxproj_emit_project_uast() {
    let pkg_src = r#"
// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "OrderService",
    dependencies: [
        .package(url: "https://github.com/vapor/vapor.git", from: "4.89.0"),
    ],
    targets: [
        .executableTarget(name: "App"),
    ]
)
"#;
    let (pa, proot) = SwiftPmParser
        .parse_manifest_to_uast(&ParseContext::new("Package.swift", pkg_src))
        .expect("Package.swift");
    let mut found_proj = false;
    let mut found_vapor = false;
    pa.walk_preorder_pruning(proot, |id| {
        if let Some(n) = pa.get(id) {
            match &n.payload {
                NodePayload::ProjectDeclaration {
                    name, role_hint, ..
                } => {
                    assert_eq!(pa.slice_trimmed(*name, pkg_src), "OrderService");
                    assert_eq!(*role_hint, ProjectRoleHint::Service);
                    found_proj = true;
                }
                NodePayload::PackageDependency { name, version, .. }
                    if pa.slice_trimmed(*name, pkg_src) == "vapor" =>
                {
                    assert_eq!(pa.slice_trimmed(*version, pkg_src), "4.89.0");
                    found_vapor = true;
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_proj && found_vapor);

    let pod_src = r#"
platform :ios, '16.0'
target 'ShopApp' do
  pod 'Alamofire', '~> 5.8'
end
"#;
    let (poda, podroot) = SwiftPmParser
        .parse_manifest_to_uast(&ParseContext::new("Podfile", pod_src))
        .expect("Podfile");
    let mut found_pod = false;
    poda.walk_preorder_pruning(podroot, |id| {
        if let Some(n) = poda.get(id)
            && let NodePayload::PackageDependency { name, .. } = &n.payload
            && poda.slice_trimmed(*name, pod_src) == "Alamofire"
        {
            found_pod = true;
        }
        true
    });
    assert!(found_pod);

    let pbx_src = r#"
// !$*UTF8*$!
{
    productName = ShopApp;
    PRODUCT_BUNDLE_IDENTIFIER = com.acme.shop;
    path = AppDelegate.swift;
    repositoryURL = "https://github.com/Alamofire/Alamofire.git";
}
"#;
    let (pbxa, pbxroot) = SwiftPmParser
        .parse_manifest_to_uast(&ParseContext::new("ShopApp.xcodeproj/project.pbxproj", pbx_src))
        .expect("pbxproj");
    let mut found_pbx_file = false;
    pbxa.walk_preorder_pruning(pbxroot, |id| {
        if let Some(n) = pbxa.get(id)
            && let NodePayload::FileEntry { path, .. } = &n.payload
            && pbxa.slice_trimmed(*path, pbx_src) == "AppDelegate.swift"
        {
            found_pbx_file = true;
        }
        true
    });
    assert!(found_pbx_file);
}

#[test]
fn preferred_parsers_all_resolve_in_registry() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    reg.register_platform(&ApplePlatform);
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
