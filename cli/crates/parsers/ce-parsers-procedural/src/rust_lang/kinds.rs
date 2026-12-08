use std::sync::LazyLock;

use ce_parsers_shared::define_node_kinds;

define_node_kinds! {
    /// Pre-resolved `u16` Tree-sitter `kind_id` table for the Rust grammar.
    pub(crate) struct RustKinds {
        arguments => "arguments",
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
        const_item => "const_item",
        continue_expression => "continue_expression",
        crate_kw => "crate",
        empty_statement => "empty_statement",
        enum_item => "enum_item",
        enum_variant => "enum_variant",
        expression_statement => "expression_statement",
        extern_crate_declaration => "extern_crate_declaration",
        field_declaration => "field_declaration",
        field_declaration_list => "field_declaration_list",
        field_expression => "field_expression",
        field_identifier => "field_identifier",
        float_literal => "float_literal",
        for_expression => "for_expression",
        function_item => "function_item",
        function_signature_item => "function_signature_item",
        generic_function => "generic_function",
        generic_type => "generic_type",
        identifier => "identifier",
        if_expression => "if_expression",
        impl_item => "impl_item",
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
        parameter => "parameter",
        raw_string_literal => "raw_string_literal",
        return_expression => "return_expression",
        scoped_identifier => "scoped_identifier",
        scoped_type_identifier => "scoped_type_identifier",
        scoped_use_list => "scoped_use_list",
        self_kw => "self",
        self_parameter => "self_parameter",
        static_item => "static_item",
        string_literal => "string_literal",
        struct_item => "struct_item",
        super_kw => "super",
        token_tree => "token_tree",
        trait_item => "trait_item",
        type_identifier => "type_identifier",
        type_item => "type_item",
        union_item => "union_item",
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
