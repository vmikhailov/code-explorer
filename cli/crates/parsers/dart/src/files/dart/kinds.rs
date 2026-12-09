use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;

define_node_kinds! {
    /// Pre-resolved `u16` Tree-sitter `kind_id` table for the Dart grammar.
    pub(crate) struct DartKinds {
        additive_expression => "additive_expression",
        annotation => "annotation",
        argument => "argument",
        argument_part => "argument_part",
        arguments => "arguments",
        assignment_expression => "assignment_expression",
        await_expression => "await_expression",
        block => "block",
        catch_clause => "catch_clause",
        class_body => "class_body",
        class_definition => "class_definition",
        comment => "comment",
        conditional_expression => "conditional_expression",
        const_object_expression => "const_object_expression",
        constant_constructor_signature => "constant_constructor_signature",
        constructor_invocation => "constructor_invocation",
        constructor_signature => "constructor_signature",
        decimal_floating_point_literal => "decimal_floating_point_literal",
        decimal_integer_literal => "decimal_integer_literal",
        declaration => "declaration",
        do_statement => "do_statement",
        documentation_comment => "documentation_comment",
        enum_body => "enum_body",
        enum_constant => "enum_constant",
        enum_declaration => "enum_declaration",
        equality_expression => "equality_expression",
        expression_statement => "expression_statement",
        extension_body => "extension_body",
        extension_declaration => "extension_declaration",
        extension_type_declaration => "extension_type_declaration",
        factory_constructor_signature => "factory_constructor_signature",
        false_lit => "false",
        finally_clause => "finally_clause",
        for_statement => "for_statement",
        formal_parameter => "formal_parameter",
        formal_parameter_list => "formal_parameter_list",
        function_body => "function_body",
        function_expression => "function_expression",
        function_expression_body => "function_expression_body",
        function_signature => "function_signature",
        getter_signature => "getter_signature",
        hex_integer_literal => "hex_integer_literal",
        identifier => "identifier",
        if_statement => "if_statement",
        import_or_export => "import_or_export",
        initialized_variable_definition => "initialized_variable_definition",
        interfaces => "interfaces",
        lambda_expression => "lambda_expression",
        library_export => "library_export",
        list_literal => "list_literal",
        local_function_declaration => "local_function_declaration",
        local_variable_declaration => "local_variable_declaration",
        logical_and_expression => "logical_and_expression",
        logical_or_expression => "logical_or_expression",
        method_signature => "method_signature",
        mixin_declaration => "mixin_declaration",
        mixins => "mixins",
        multiplicative_expression => "multiplicative_expression",
        named_argument => "named_argument",
        new_expression => "new_expression",
        null_literal => "null_literal",
        optional_formal_parameters => "optional_formal_parameters",
        pair => "pair",
        parenthesized_expression => "parenthesized_expression",
        part_directive => "part_directive",
        relational_expression => "relational_expression",
        return_statement => "return_statement",
        selector => "selector",
        set_or_map_literal => "set_or_map_literal",
        setter_signature => "setter_signature",
        static_final_declaration => "static_final_declaration",
        string_literal => "string_literal",
        super_expr => "super",
        superclass => "superclass",
        switch_statement => "switch_statement",
        this_expr => "this",
        throw_expression => "throw_expression",
        true_lit => "true",
        try_statement => "try_statement",
        type_alias => "type_alias",
        type_identifier => "type_identifier",
        unary_expression => "unary_expression",
        while_statement => "while_statement",
    }
}

static DART_KINDS: LazyLock<DartKinds> =
    LazyLock::new(|| DartKinds::from_language(&arborium_dart::language().into()));

#[inline]
pub(crate) fn kinds() -> &'static DartKinds {
    &DART_KINDS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_dart_node_kinds_resolve() {
        let missing = kinds().unresolved_fields();
        assert!(
            missing.is_empty(),
            "unresolved Dart tree-sitter node kinds: {missing:?}"
        );
    }
}
