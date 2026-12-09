use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;

define_node_kinds! {
    /// Pre-resolved `u16` Tree-sitter `kind_id` table for the Go grammar.
    pub(crate) struct GoKinds {
        named {
            argument_list => "argument_list",
            array_type => "array_type",
            assignment_statement => "assignment_statement",
            binary_expression => "binary_expression",
            block => "block",
            break_statement => "break_statement",
            call_expression => "call_expression",
            channel_type => "channel_type",
            comment => "comment",
            communication_case => "communication_case",
            composite_literal => "composite_literal",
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
            for_clause => "for_clause",
            for_statement => "for_statement",
            func_literal => "func_literal",
            function_declaration => "function_declaration",
            function_type => "function_type",
            generic_type => "generic_type",
            go_statement => "go_statement",
            goto_statement => "goto_statement",
            identifier => "identifier",
            if_statement => "if_statement",
            import_declaration => "import_declaration",
            import_spec => "import_spec",
            import_spec_list => "import_spec_list",
            index_expression => "index_expression",
            int_literal => "int_literal",
            interface_type => "interface_type",
            interpreted_string_literal => "interpreted_string_literal",
            keyed_element => "keyed_element",
            literal_element => "literal_element",
            literal_value => "literal_value",
            map_type => "map_type",
            method_declaration => "method_declaration",
            method_elem => "method_elem",
            nil_lit => "nil",
            package_clause => "package_clause",
            package_identifier => "package_identifier",
            parameter_declaration => "parameter_declaration",
            parameter_list => "parameter_list",
            parenthesized_expression => "parenthesized_expression",
            pointer_type => "pointer_type",
            qualified_type => "qualified_type",
            range_clause => "range_clause",
            raw_string_literal => "raw_string_literal",
            return_statement => "return_statement",
            rune_literal => "rune_literal",
            select_statement => "select_statement",
            selector_expression => "selector_expression",
            short_var_declaration => "short_var_declaration",
            slice_type => "slice_type",
            struct_type => "struct_type",
            true_lit => "true",
            type_alias => "type_alias",
            type_assertion_expression => "type_assertion_expression",
            type_case => "type_case",
            type_conversion_expression => "type_conversion_expression",
            type_declaration => "type_declaration",
            type_elem => "type_elem",
            type_identifier => "type_identifier",
            type_spec => "type_spec",
            type_switch_statement => "type_switch_statement",
            unary_expression => "unary_expression",
            var_declaration => "var_declaration",
            var_spec => "var_spec",
            var_spec_list => "var_spec_list",
            variadic_argument => "variadic_argument",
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
