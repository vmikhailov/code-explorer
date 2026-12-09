//! Pre-resolved `u16` Tree-sitter `kind_id` table for the Kotlin grammar (`tree-sitter-kotlin-ng`).

use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;

define_node_kinds! {
    pub(crate) struct KotlinKinds {
        annotated_lambda => "annotated_lambda",
        annotation => "annotation",
        binary_expression => "binary_expression",
        block => "block",
        block_comment => "block_comment",
        call_expression => "call_expression",
        catch_block => "catch_block",
        class_declaration => "class_declaration",
        class_parameter => "class_parameter",
        companion_object => "companion_object",
        delegation_specifier => "delegation_specifier",
        delegation_specifiers => "delegation_specifiers",
        do_while_statement => "do_while_statement",
        finally_block => "finally_block",
        float_literal => "float_literal",
        for_statement => "for_statement",
        function_body => "function_body",
        function_declaration => "function_declaration",
        function_type => "function_type",
        function_value_parameters => "function_value_parameters",
        identifier => "identifier",
        if_expression => "if_expression",
        import => "import",
        lambda_literal => "lambda_literal",
        line_comment => "line_comment",
        modifiers => "modifiers",
        multiline_string_literal => "multiline_string_literal",
        navigation_expression => "navigation_expression",
        nullable_type => "nullable_type",
        number_literal => "number_literal",
        object_declaration => "object_declaration",
        package_header => "package_header",
        parameter => "parameter",
        parenthesized_type => "parenthesized_type",
        primary_constructor => "primary_constructor",
        property_declaration => "property_declaration",
        qualified_identifier => "qualified_identifier",
        string_literal => "string_literal",
        try_expression => "try_expression",
        type_ => "type",
        type_arguments => "type_arguments",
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
    LazyLock::new(|| KotlinKinds::from_language(&tree_sitter_kotlin_ng::LANGUAGE.into()));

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
