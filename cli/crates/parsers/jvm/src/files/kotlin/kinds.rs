//! Pre-resolved `u16` Tree-sitter `kind_id` table for the Kotlin grammar (`fwcd/tree-sitter-kotlin`).

use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;

define_node_kinds! {
    pub(crate) struct KotlinKinds {
        additive_expression => "additive_expression",
        annotated_lambda => "annotated_lambda",
        annotation => "annotation",
        as_expression => "as_expression",
        bin_literal => "bin_literal",
        boolean_literal => "boolean_literal",
        call_expression => "call_expression",
        call_suffix => "call_suffix",
        catch_block => "catch_block",
        character_literal => "character_literal",
        class_body => "class_body",
        class_declaration => "class_declaration",
        class_parameter => "class_parameter",
        companion_object => "companion_object",
        comparison_expression => "comparison_expression",
        conjunction_expression => "conjunction_expression",
        control_structure_body => "control_structure_body",
        delegation_specifier => "delegation_specifier",
        disjunction_expression => "disjunction_expression",
        do_while_statement => "do_while_statement",
        elvis_expression => "elvis_expression",
        enum_class_body => "enum_class_body",
        equality_expression => "equality_expression",
        finally_block => "finally_block",
        for_statement => "for_statement",
        function_body => "function_body",
        function_declaration => "function_declaration",
        function_type => "function_type",
        function_value_parameters => "function_value_parameters",
        hex_literal => "hex_literal",
        identifier => "identifier",
        if_expression => "if_expression",
        import_header => "import_header",
        import_list => "import_list",
        infix_expression => "infix_expression",
        integer_literal => "integer_literal",
        lambda_literal => "lambda_literal",
        line_comment => "line_comment",
        long_literal => "long_literal",
        modifiers => "modifiers",
        multiline_comment => "multiline_comment",
        multiplicative_expression => "multiplicative_expression",
        navigation_expression => "navigation_expression",
        navigation_suffix => "navigation_suffix",
        not_nullable_type => "not_nullable_type",
        null_literal => "null_literal",
        nullable_type => "nullable_type",
        object_declaration => "object_declaration",
        package_header => "package_header",
        parameter => "parameter",
        parameter_modifiers => "parameter_modifiers",
        parenthesized_type => "parenthesized_type",
        primary_constructor => "primary_constructor",
        property_declaration => "property_declaration",
        range_expression => "range_expression",
        real_literal => "real_literal",
        simple_identifier => "simple_identifier",
        statements => "statements",
        string_literal => "string_literal",
        try_expression => "try_expression",
        type_arguments => "type_arguments",
        type_identifier => "type_identifier",
        unsigned_literal => "unsigned_literal",
        user_type => "user_type",
        value_argument => "value_argument",
        value_arguments => "value_arguments",
        variable_declaration => "variable_declaration",
        when_entry => "when_entry",
        when_expression => "when_expression",
        when_subject => "when_subject",
        while_statement => "while_statement",
    }
}

static KOTLIN_KINDS: LazyLock<KotlinKinds> =
    LazyLock::new(|| KotlinKinds::from_language(&tree_sitter_kotlin::LANGUAGE.into()));

#[inline]
pub(crate) fn kinds() -> &'static KotlinKinds {
    &KOTLIN_KINDS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_kotlin_node_kinds_resolve() {
        let missing = kinds().unresolved_fields();
        assert!(
            missing.is_empty(),
            "unresolved Kotlin tree-sitter node kinds: {missing:?}"
        );
    }
}
