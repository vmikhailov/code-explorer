use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;

define_node_kinds! {
    /// Pre-resolved `u16` Tree-sitter `kind_id` table for the Rust grammar.
    pub(crate) struct RustKinds {
        arguments => "arguments",
        array_expression => "array_expression",
        array_type => "array_type",
        assignment_expression => "assignment_expression",
        async_block => "async_block",
        attribute => "attribute",
        attribute_item => "attribute_item",
        await_expression => "await_expression",
        binary_expression => "binary_expression",
        block => "block",
        block_comment => "block_comment",
        boolean_literal => "boolean_literal",
        break_expression => "break_expression",
        call_expression => "call_expression",
        char_literal => "char_literal",
        closure_expression => "closure_expression",
        closure_parameters => "closure_parameters",
        compound_assignment_expr => "compound_assignment_expr",
        const_item => "const_item",
        continue_expression => "continue_expression",
        crate_kw => "crate",
        declaration_list => "declaration_list",
        doc_comment => "doc_comment",
        else_clause => "else_clause",
        empty_statement => "empty_statement",
        enum_item => "enum_item",
        enum_variant => "enum_variant",
        enum_variant_list => "enum_variant_list",
        expression_statement => "expression_statement",
        extern_crate_declaration => "extern_crate_declaration",
        field_declaration => "field_declaration",
        field_declaration_list => "field_declaration_list",
        field_expression => "field_expression",
        field_identifier => "field_identifier",
        field_initializer => "field_initializer",
        field_initializer_list => "field_initializer_list",
        float_literal => "float_literal",
        for_expression => "for_expression",
        function_item => "function_item",
        function_modifiers => "function_modifiers",
        function_signature_item => "function_signature_item",
        function_type => "function_type",
        generic_function => "generic_function",
        generic_type => "generic_type",
        identifier => "identifier",
        if_expression => "if_expression",
        impl_item => "impl_item",
        index_expression => "index_expression",
        inner_attribute_item => "inner_attribute_item",
        integer_literal => "integer_literal",
        let_declaration => "let_declaration",
        line_comment => "line_comment",
        loop_expression => "loop_expression",
        macro_definition => "macro_definition",
        macro_invocation => "macro_invocation",
        match_arm => "match_arm",
        match_block => "match_block",
        match_expression => "match_expression",
        mod_item => "mod_item",
        mut_pattern => "mut_pattern",
        mutable_specifier => "mutable_specifier",
        parameter => "parameter",
        parameters => "parameters",
        parenthesized_expression => "parenthesized_expression",
        pointer_type => "pointer_type",
        primitive_type => "primitive_type",
        raw_string_literal => "raw_string_literal",
        reference_expression => "reference_expression",
        reference_type => "reference_type",
        return_expression => "return_expression",
        scoped_identifier => "scoped_identifier",
        scoped_type_identifier => "scoped_type_identifier",
        scoped_use_list => "scoped_use_list",
        self_kw => "self",
        self_parameter => "self_parameter",
        static_item => "static_item",
        string_literal => "string_literal",
        struct_expression => "struct_expression",
        struct_item => "struct_item",
        super_kw => "super",
        token_tree => "token_tree",
        trait_bounds => "trait_bounds",
        trait_item => "trait_item",
        try_expression => "try_expression",
        tuple_expression => "tuple_expression",
        tuple_type => "tuple_type",
        type_cast_expression => "type_cast_expression",
        type_identifier => "type_identifier",
        type_item => "type_item",
        unary_expression => "unary_expression",
        union_item => "union_item",
        unsafe_block => "unsafe_block",
        use_as_clause => "use_as_clause",
        use_declaration => "use_declaration",
        use_list => "use_list",
        use_wildcard => "use_wildcard",
        variadic_parameter => "variadic_parameter",
        visibility_modifier => "visibility_modifier",
        while_expression => "while_expression",
    }
}

static RUST_KINDS: LazyLock<RustKinds> =
    LazyLock::new(|| RustKinds::from_language(&tree_sitter_rust::LANGUAGE.into()));

#[inline]
pub(crate) fn kinds() -> &'static RustKinds {
    &RUST_KINDS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_rust_node_kinds_resolve() {
        let missing = kinds().unresolved_fields();
        assert!(
            missing.is_empty(),
            "unresolved Rust tree-sitter node kinds: {missing:?}"
        );
    }
}
