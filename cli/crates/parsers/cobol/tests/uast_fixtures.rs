//! Pure in-memory `&str -> (UastArena, NodeId)` fixture tests for `ce-parser-cobol` (zero `std::fs`).

use ce_parser_cobol::CobolPlatform;
use ce_parser_cobol::files::cobol;
use ce_parser_cobol::projects::cobol_proj;
use ce_parser_common::CommonPlatform;
use ce_parser_sdk::{FileParser, ParseContext, ParserRegistry, ProjectParser};
use ce_uast::{FileEntryKind, NodePayload};

#[test]
fn cobol_emits_program_copybooks_paragraphs_calls_and_exec_sql() {
    let src = "\
       IDENTIFICATION DIVISION.
       PROGRAM-ID. ORDERPROC.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       COPY ORDERREC.
       PROCEDURE DIVISION.
       MAIN-PARA.
           PERFORM VALIDATE-ORDER.
           CALL 'BILLINGSVC'.
           EXEC SQL
             SELECT ORDER_ID FROM ORDERS WHERE STATUS = 'OPEN'
           END-EXEC.
           STOP RUN.
       VALIDATE-ORDER.
           DISPLAY 'OK'.
";
    let ctx = ParseContext::new("src/ORDERPROC.cbl", src);
    let (arena, root) = cobol::CobolParser.parse_to_uast(&ctx).expect("parse COBOL");

    assert_eq!(arena.all_types.len(), 1);
    assert_eq!(arena.all_imports.len(), 1);
    assert!(arena.all_functions.len() >= 2);
    assert!(arena.all_calls.len() >= 2);

    let mut has_sql = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id)
            && matches!(n.payload, NodePayload::SqlStatement { .. })
        {
            has_sql = true;
        }
        true
    });
    assert!(has_sql, "EXEC SQL block must lower to SqlStatement");
}

#[test]
fn zapp_yaml_and_cblproj_emit_project_and_copybook_entries() {
    let zapp = r#"
name: order-mainframe
propertyGroups:
  - name: cobol-copybooks
    language: cobol
    libraries:
      - name: syslib
        type: local
        locations:
          - "**/copybooks"
          - "src/cpy"
"#;
    let (arena, root) = cobol_proj::CobolProjectParser
        .parse_manifest_to_uast(&ParseContext::new("zapp.yaml", zapp))
        .expect("parse zapp.yaml");

    let mut found_proj = false;
    let mut entry_count = 0usize;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::ProjectDeclaration {
                    name, ecosystem, ..
                } => {
                    assert_eq!(arena.slice_trimmed(*name, zapp), "order-mainframe");
                    assert_eq!(arena.slice_trimmed(*ecosystem, zapp), "cobol");
                    found_proj = true;
                }
                NodePayload::FileEntry { kind, .. } => {
                    assert_eq!(*kind, FileEntryKind::Source);
                    entry_count += 1;
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_proj && entry_count == 2);
}

#[test]
fn preferred_parsers_all_resolve_in_registry() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    reg.register_platform(&CobolPlatform);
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
