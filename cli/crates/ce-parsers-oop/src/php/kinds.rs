use std::sync::LazyLock;

use ce_parsers_shared::define_node_kinds;

define_node_kinds! {
    /// Pre-resolved `u16` Tree-sitter `kind_id` table for the PHP grammar.
    pub(crate) struct PhpKinds {
        argument => "argument",
        arguments => "arguments",
        attribute_list => "attribute_list",
        base_clause => "base_clause",
        binary_expression => "binary_expression",
        catch_clause => "catch_clause",
        class_declaration => "class_declaration",
        class_interface_clause => "class_interface_clause",
        comment => "comment",
        compound_statement => "compound_statement",
        conditional_expression => "conditional_expression",
        const_declaration => "const_declaration",
        do_statement => "do_statement",
        else_clause => "else_clause",
        else_if_clause => "else_if_clause",
        encapsed_string => "encapsed_string",
        enum_declaration => "enum_declaration",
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
        member_call_expression => "member_call_expression",
        method_declaration => "method_declaration",
        name => "name",
        namespace_definition => "namespace_definition",
        namespace_name => "namespace_name",
        namespace_use_clause => "namespace_use_clause",
        namespace_use_declaration => "namespace_use_declaration",
        nowdoc => "nowdoc",
        nowdoc_body => "nowdoc_body",
        nullsafe_member_call_expression => "nullsafe_member_call_expression",
        property_promotion_parameter => "property_promotion_parameter",
        require_expression => "require_expression",
        require_once_expression => "require_once_expression",
        scoped_call_expression => "scoped_call_expression",
        simple_parameter => "simple_parameter",
        string => "string",
        switch_block => "switch_block",
        switch_statement => "switch_statement",
        trait_declaration => "trait_declaration",
        try_statement => "try_statement",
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
