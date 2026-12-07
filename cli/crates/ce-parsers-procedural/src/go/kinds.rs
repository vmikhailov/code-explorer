use std::sync::LazyLock;

use ce_parsers_shared::define_node_kinds;

define_node_kinds! {
    /// Pre-resolved `u16` Tree-sitter `kind_id` table for the Go grammar.
    pub(crate) struct GoKinds {
        named {
            binary_expression => "binary_expression",
            block => "block",
            break_statement => "break_statement",
            call_expression => "call_expression",
            comment => "comment",
            communication_case => "communication_case",
            const_declaration => "const_declaration",
            const_spec => "const_spec",
            continue_statement => "continue_statement",
            default_case => "default_case",
            defer_statement => "defer_statement",
            empty_statement => "empty_statement",
            expression_case => "expression_case",
            expression_list => "expression_list",
            expression_statement => "expression_statement",
            expression_switch_statement => "expression_switch_statement",
            fallthrough_statement => "fallthrough_statement",
            false_lit => "false",
            field_declaration => "field_declaration",
            field_declaration_list => "field_declaration_list",
            field_identifier => "field_identifier",
            float_literal => "float_literal",
            for_statement => "for_statement",
            func_literal => "func_literal",
            function_declaration => "function_declaration",
            go_statement => "go_statement",
            goto_statement => "goto_statement",
            identifier => "identifier",
            if_statement => "if_statement",
            import_declaration => "import_declaration",
            import_spec => "import_spec",
            int_literal => "int_literal",
            interface_type => "interface_type",
            interpreted_string_literal => "interpreted_string_literal",
            method_declaration => "method_declaration",
            method_elem => "method_elem",
            nil_lit => "nil",
            package_clause => "package_clause",
            package_identifier => "package_identifier",
            parameter_declaration => "parameter_declaration",
            qualified_type => "qualified_type",
            raw_string_literal => "raw_string_literal",
            return_statement => "return_statement",
            rune_literal => "rune_literal",
            select_statement => "select_statement",
            selector_expression => "selector_expression",
            short_var_declaration => "short_var_declaration",
            struct_type => "struct_type",
            true_lit => "true",
            type_alias => "type_alias",
            type_case => "type_case",
            type_declaration => "type_declaration",
            type_elem => "type_elem",
            type_identifier => "type_identifier",
            type_spec => "type_spec",
            type_switch_statement => "type_switch_statement",
            var_declaration => "var_declaration",
            var_spec => "var_spec",
            variadic_parameter_declaration => "variadic_parameter_declaration",
        }
        anon {
            eq => "=",
        }
    }
}

static GO_KINDS: LazyLock<GoKinds> =
    LazyLock::new(|| GoKinds::from_language(&tree_sitter_go::LANGUAGE.into()));

#[inline]
pub(crate) fn kinds() -> &'static GoKinds {
    &GO_KINDS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_go_node_kinds_resolve() {
        let missing = kinds().unresolved_fields();
        assert!(
            missing.is_empty(),
            "unresolved Go tree-sitter node kinds: {missing:?}"
        );
    }
}
