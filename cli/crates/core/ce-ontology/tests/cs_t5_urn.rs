//! Tier-5 URN parser tests ported from `CodeExplorer.Tests/UrnTests.cs`.

use ce_ontology::{OntologyError, Urn};

#[test]
fn try_parse_symbol_with_windows_drive_letter_parses_correctly() {
    let raw = "ws:symbol:C:/work/repo/src/Order.cs:Type:Order:42";
    let urn = Urn::try_parse(raw).expect("expected URN to parse");

    assert_eq!(urn.prefix, "ws");
    assert_eq!(urn.domain, "symbol");
    assert_eq!(urn.path, Some("C:/work/repo/src/Order.cs"));
    assert_eq!(urn.kind, Some("Type"));
    assert_eq!(urn.name, Some("Order"));
    assert_eq!(urn.line, Some(42));
    assert!(urn.is_symbol());
    assert_eq!(
        urn.declaring_file_path().as_deref(),
        Some("C:/work/repo/src/Order.cs")
    );
}

#[test]
fn try_parse_symbol_with_generic_type_parses_correctly() {
    let raw = "ws:symbol:src/Order.cs:Type:Dictionary<string, int>:15";
    let urn = Urn::try_parse(raw).expect("expected URN to parse");

    assert_eq!(urn.prefix, "ws");
    assert_eq!(urn.domain, "symbol");
    assert_eq!(urn.path, Some("src/Order.cs"));
    assert_eq!(urn.kind, Some("Type"));
    assert_eq!(urn.name, Some("Dictionary<string, int>"));
    assert_eq!(urn.line, Some(15));
}

#[test]
fn try_parse_symbol_without_line_number_parses_correctly() {
    let raw = "ws:symbol:src/Order.cs:Type:Order";
    let urn = Urn::try_parse(raw).expect("expected URN to parse");

    assert_eq!(urn.prefix, "ws");
    assert_eq!(urn.domain, "symbol");
    assert_eq!(urn.path, Some("src/Order.cs"));
    assert_eq!(urn.kind, Some("Type"));
    assert_eq!(urn.name, Some("Order"));
    assert_eq!(urn.line, None);
}

#[test]
fn try_parse_canonical_urn_ce_resource_parses_correctly() {
    let raw = "urn:ce:default:res:db:postgres:orders_db";
    let urn = Urn::try_parse(raw).expect("expected URN to parse");

    assert_eq!(urn.prefix, "urn:ce:default");
    assert_eq!(urn.domain, "res");
    assert_eq!(urn.sub_domain, Some("db"));
    assert_eq!(urn.kind, Some("postgres"));
    assert_eq!(urn.name, Some("orders_db"));
    assert!(!urn.is_external_or_package());
}

#[test]
fn try_parse_project_urn_parses_correctly() {
    let raw = "ws:project:services/order-service:";
    let urn = Urn::try_parse(raw).expect("expected URN to parse");

    assert_eq!(urn.prefix, "ws");
    assert_eq!(urn.domain, "project");
    assert_eq!(urn.path, Some("services/order-service"));
    assert_eq!(urn.name, Some("order-service"));
    assert!(urn.is_project());
}

#[test]
fn try_parse_endpoint_urn_parses_correctly() {
    let raw = "ws:endpoint:api/orders:POST";
    let urn = Urn::try_parse(raw).expect("expected URN to parse");

    assert_eq!(urn.prefix, "ws");
    assert_eq!(urn.domain, "endpoint");
    assert_eq!(urn.path, Some("api/orders"));
    assert_eq!(urn.kind, Some("POST"));
}

#[test]
fn urn_parse_rejects_empty_and_classifies_external_or_package() {
    assert_eq!(Urn::try_parse("   "), None);
    assert!(matches!(Urn::parse(""), Err(OntologyError::InvalidUrn(_))));
    assert!(Urn::is_external_or_package_id("ws:pkg:serde"));
    assert!(Urn::is_external_or_package_id(
        "urn:ce:default:res:service:external:stripe"
    ));
    assert!(Urn::is_external_or_package_id(
        "urn:ce:default:res:cloud:aws:s3"
    ));
    assert!(!Urn::is_external_or_package_id("ws:symbol:src/lib.rs:Function:run:1"));
}

#[test]
fn urn_handles_multibyte_utf8_and_windows_drive_without_kind_or_member_domain() {
    // Non-ASCII strings whose byte offset 7 lands inside a UTF-8 codepoint must never panic.
    assert!(Urn::try_parse("🎉🎉🎉").is_some());
    assert!(Urn::try_parse("äöüäöü").is_some());

    // Windows drive-letter symbol URN without explicit `kind` segment must preserve `C:/...`.
    let win = Urn::try_parse("ws:sym:C:/src/Foo.cs:MyMethod:42").expect("win sym");
    assert_eq!(win.path, Some("C:/src/Foo.cs"));
    assert_eq!(win.kind, None);
    assert_eq!(win.name, Some("MyMethod"));
    assert_eq!(win.line, Some(42));
    assert_eq!(win.declaring_file_path().as_deref(), Some("C:/src/Foo.cs"));

    // `member` domain parses as a symbol just like `sym`/`function`/`type`.
    let mem = Urn::try_parse("ws:member:src/A.cs:Field:MyField:10").expect("member sym");
    assert!(mem.is_symbol());
    assert_eq!(mem.path, Some("src/A.cs"));
    assert_eq!(mem.kind, Some("Field"));
    assert_eq!(mem.name, Some("MyField"));
    assert_eq!(mem.line, Some(10));
}

#[test]
fn try_parse_compact_fn_ty_and_ws_ty_urns_with_overload_suffixes() {
    let fn_compact =
        Urn::try_parse("fn:e478c661ddc88ceb:Calc.Add#2").expect("compact fn URN");
    assert!(fn_compact.is_symbol(), "compact fn: URN must be a symbol");
    assert_eq!(fn_compact.domain, "fn");
    assert_eq!(fn_compact.name, Some("Calc.Add#2"));

    let ty_compact =
        Urn::try_parse("ty:e7ba674db4b4045c:Calc#3").expect("compact ty URN");
    assert!(ty_compact.is_symbol(), "compact ty: URN must be a symbol");
    assert_eq!(ty_compact.domain, "ty");
    assert_eq!(ty_compact.name, Some("Calc#3"));

    let ws_ty =
        Urn::try_parse("ws:ty:src/Calc.cs:Type:Calc#3").expect("ws:ty: URN");
    assert!(ws_ty.is_symbol(), "ws:ty: URN must be a symbol");
    assert_eq!(ws_ty.domain, "ty");
    assert_eq!(ws_ty.name, Some("Calc#3"));
    assert_eq!(ws_ty.declaring_file_path().as_deref(), Some("src/Calc.cs"));
}
