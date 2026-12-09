use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;

define_node_kinds! {
    pub(crate) struct CobolKinds {
        call_statement => "call_statement",
        copy_statement => "copy_statement",
        evaluate_header => "evaluate_header",
        exec_statement => "exec_statement",
        if_header => "if_header",
        paragraph_header => "paragraph_header",
        perform_procedure => "perform_procedure",
        program_name => "program_name",
        section_header => "section_header",
        string => "string",
    }
}

static COBOL_KINDS: LazyLock<CobolKinds> =
    LazyLock::new(|| CobolKinds::from_language(&arborium_cobol::language().into()));

#[inline]
pub(crate) fn kinds() -> &'static CobolKinds {
    &COBOL_KINDS
}
