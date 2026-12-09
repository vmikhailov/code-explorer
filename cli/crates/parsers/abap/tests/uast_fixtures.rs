//! Pure in-memory `&str -> (UastArena, NodeId)` fixture tests for `ce-parser-abap` (zero `std::fs`).

use ce_parser_abap::AbapPlatform;
use ce_parser_abap::files::abap;
use ce_parser_abap::projects::abapgit;
use ce_parser_common::CommonPlatform;
use ce_parser_sdk::{FileParser, ParseContext, ParserRegistry, ProjectParser};
use ce_uast::{FileEntryKind, NodePayload, SqlOperationKind};

#[test]
fn abap_emits_merged_class_methods_opensql_calls_and_urls() {
    let src = r#"
* Order processing class
CLASS zcl_order_service DEFINITION PUBLIC INHERITING FROM zcl_base_service.
  PUBLIC SECTION.
    INTERFACES zif_order_api.
    METHODS fetch_orders.
ENDCLASS.

CLASS zcl_order_service IMPLEMENTATION.
  METHOD fetch_orders.
    SELECT vbeln, netwr FROM vbak INTO TABLE @DATA(lt_orders).
    CALL FUNCTION 'BAPI_SALESORDER_GETLIST'.
    DATA(lv_url) = 'https://sap-gw.internal:8443/odata/orders'.
  ENDMETHOD.
ENDCLASS.
"#;
    let ctx = ParseContext::new("src/zcl_order_service.clas.abap", src);
    let (arena, root) = abap::AbapParser.parse_to_uast(&ctx).expect("parse ABAP");

    assert_eq!(arena.all_types.len(), 1);
    assert_eq!(arena.all_functions.len(), 1);
    assert_eq!(arena.all_calls.len(), 1);

    let mut has_sql = false;
    let mut has_url = false;
    let mut base_count = 0usize;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::SqlStatement { operation, .. } => {
                    assert_eq!(*operation, SqlOperationKind::Select);
                    has_sql = true;
                }
                NodePayload::LiteralExpression { value, .. } => {
                    if arena.slice_trimmed(*value, src).contains("sap-gw.internal") {
                        has_url = true;
                    }
                }
                NodePayload::BaseTypeClause { .. } => {
                    base_count += 1;
                }
                _ => {}
            }
        }
        true
    });
    assert!(has_sql && has_url && base_count == 2);
}

#[test]
fn abapgit_xml_emits_project_properties_deps_and_entries() {
    let xml = r#"
<?xml version="1.0" encoding="utf-8"?>
<asx:abap xmlns:asx="http://www.sap.com/abapxml" version="1.0">
  <asx:values>
    <DATA>
      <MASTER_LANGUAGE>E</MASTER_LANGUAGE>
      <STARTING_FOLDER>/src/</STARTING_FOLDER>
      <FOLDER_LOGIC>PREFIX</FOLDER_LOGIC>
      <IGNORE>
        <item>/.travis.yml</item>
      </IGNORE>
      <REQUIREMENTS>
        <item>
          <COMPONENT>SAP_BASIS</COMPONENT>
          <MIN_RELEASE>750</MIN_RELEASE>
        </item>
      </REQUIREMENTS>
    </DATA>
  </asx:values>
</asx:abap>
"#;
    let (arena, root) = abapgit::AbapGitParser
        .parse_manifest_to_uast(&ParseContext::new(".abapgit.xml", xml))
        .expect("parse .abapgit.xml");

    let mut found_proj = false;
    let mut found_dep = false;
    let mut found_src_dir = false;
    let mut found_excl = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::ProjectDeclaration { ecosystem, .. } => {
                    assert_eq!(arena.slice_trimmed(*ecosystem, xml), "abap");
                    found_proj = true;
                }
                NodePayload::PackageDependency { name, version, .. } => {
                    assert_eq!(arena.slice_trimmed(*name, xml), "SAP_BASIS");
                    assert_eq!(arena.slice_trimmed(*version, xml), "750");
                    found_dep = true;
                }
                NodePayload::FileEntry { path, kind } => {
                    let p = arena.slice_trimmed(*path, xml);
                    if p == "/src/" && *kind == FileEntryKind::Source {
                        found_src_dir = true;
                    }
                    if p == "/.travis.yml" && *kind == FileEntryKind::Excluded {
                        found_excl = true;
                    }
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_proj && found_dep && found_src_dir && found_excl);
}

#[test]
fn preferred_parsers_all_resolve_in_registry() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    reg.register_platform(&AbapPlatform);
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
