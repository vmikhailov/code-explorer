use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;

define_node_kinds! {
    pub(crate) struct OcamlKinds {
        application_expression => "application_expression",
        boolean => "boolean",
        constructor_declaration => "constructor_declaration",
        field_declaration => "field_declaration",
        fun_expression => "fun_expression",
        if_expression => "if_expression",
        infix_expression => "infix_expression",
        let_binding => "let_binding",
        let_expression => "let_expression",
        match_expression => "match_expression",
        module_binding => "module_binding",
        module_definition => "module_definition",
        module_name => "module_name",
        module_path => "module_path",
        module_type_definition => "module_type_definition",
        number => "number",
        open_module => "open_module",
        parameter => "parameter",
        record_declaration => "record_declaration",
        signature => "signature",
        string => "string",
        structure => "structure",
        try_expression => "try_expression",
        type_binding => "type_binding",
        type_definition => "type_definition",
        value_definition => "value_definition",
        value_name => "value_name",
        value_path => "value_path",
        value_specification => "value_specification",
        variant_declaration => "variant_declaration",
    }
}

static OCAML_KINDS: LazyLock<OcamlKinds> =
    LazyLock::new(|| OcamlKinds::from_language(&arborium_ocaml::language().into()));

#[inline]
pub(crate) fn kinds() -> &'static OcamlKinds {
    &OCAML_KINDS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_ocaml_node_kinds_resolve() {
        let missing = kinds().unresolved_fields();
        assert!(
            missing.is_empty(),
            "unresolved OCaml tree-sitter node kinds: {missing:?}"
        );
    }
}
