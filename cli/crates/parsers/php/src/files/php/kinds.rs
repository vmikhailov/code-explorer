use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;

define_node_kinds! {
    /// Pre-resolved `u16` Tree-sitter `kind_id` table for the PHP grammar.
    pub(crate) struct PhpKinds {
        abstract_modifier => "abstract_modifier",
        anonymous_function => "anonymous_function",
        argument => "argument",
        arguments => "arguments",
        array_creation_expression => "array_creation_expression",
        array_element_initializer => "array_element_initializer",
        arrow_function => "arrow_function",
        assignment_expression => "assignment_expression",
        attribute => "attribute",
        attribute_group => "attribute_group",
        attribute_list => "attribute_list",
        augmented_assignment_expression => "augmented_assignment_expression",
        base_clause => "base_clause",
        binary_expression => "binary_expression",
        boolean => "boolean",
        cast_expression => "cast_expression",
        catch_clause => "catch_clause",
        class_declaration => "class_declaration",
        class_interface_clause => "class_interface_clause",
        colon_block => "colon_block",
        comment => "comment",
        compound_statement => "compound_statement",
        conditional_expression => "conditional_expression",
        const_declaration => "const_declaration",
        const_element => "const_element",
        declaration_list => "declaration_list",
        do_statement => "do_statement",
        else_clause => "else_clause",
        else_if_clause => "else_if_clause",
        encapsed_string => "encapsed_string",
        enum_case => "enum_case",
        enum_declaration => "enum_declaration",
        enum_declaration_list => "enum_declaration_list",
        expression_statement => "expression_statement",
        final_modifier => "final_modifier",
        finally_clause => "finally_clause",
        float => "float",
        for_statement => "for_statement",
        foreach_statement => "foreach_statement",
        formal_parameters => "formal_parameters",
        function_call_expression => "function_call_expression",
        function_definition => "function_definition",
        heredoc => "heredoc",
        heredoc_body => "heredoc_body",
        if_statement => "if_statement",
        include_expression => "include_expression",
        include_once_expression => "include_once_expression",
        integer => "integer",
        interface_declaration => "interface_declaration",
        match_expression => "match_expression",
        member_access_expression => "member_access_expression",
        member_call_expression => "member_call_expression",
        method_declaration => "method_declaration",
        name => "name",
        named_type => "named_type",
        namespace_definition => "namespace_definition",
        namespace_name => "namespace_name",
        namespace_use_clause => "namespace_use_clause",
        namespace_use_declaration => "namespace_use_declaration",
        namespace_use_group => "namespace_use_group",
        nowdoc => "nowdoc",
        nowdoc_body => "nowdoc_body",
        null => "null",
        nullsafe_member_access_expression => "nullsafe_member_access_expression",
        nullsafe_member_call_expression => "nullsafe_member_call_expression",
        object_creation_expression => "object_creation_expression",
        optional_type => "optional_type",
        parenthesized_expression => "parenthesized_expression",
        php_tag => "php_tag",
        primitive_type => "primitive_type",
        property_declaration => "property_declaration",
        property_element => "property_element",
        property_promotion_parameter => "property_promotion_parameter",
        qualified_name => "qualified_name",
        readonly_modifier => "readonly_modifier",
        reference_assignment_expression => "reference_assignment_expression",
        reference_modifier => "reference_modifier",
        require_expression => "require_expression",
        require_once_expression => "require_once_expression",
        return_statement => "return_statement",
        scoped_call_expression => "scoped_call_expression",
        scoped_property_access_expression => "scoped_property_access_expression",
        simple_parameter => "simple_parameter",
        static_modifier => "static_modifier",
        string => "string",
        subscript_expression => "subscript_expression",
        switch_block => "switch_block",
        switch_statement => "switch_statement",
        text => "text",
        throw_expression => "throw_expression",
        trait_declaration => "trait_declaration",
        try_statement => "try_statement",
        unary_op_expression => "unary_op_expression",
        union_type => "union_type",
        variable_name => "variable_name",
        variadic_parameter => "variadic_parameter",
        visibility_modifier => "visibility_modifier",
        while_statement => "while_statement",
    }
}

static PHP_KINDS: LazyLock<PhpKinds> =
    LazyLock::new(|| PhpKinds::from_language(&tree_sitter_php::LANGUAGE_PHP.into()));

#[inline]
pub(crate) fn kinds() -> &'static PhpKinds {
    &PHP_KINDS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_php_node_kinds_resolve() {
        let missing = kinds().unresolved_fields();
        assert!(
            missing.is_empty(),
            "unresolved PHP tree-sitter node kinds: {missing:?}"
        );
    }
}
