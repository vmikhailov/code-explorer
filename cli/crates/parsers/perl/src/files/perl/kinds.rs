use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;

define_node_kinds! {
    /// Pre-resolved `u16` Tree-sitter `kind_id` table for the Perl grammar.
    pub(crate) struct PerlKinds {
        ambiguous_function_call_expression => "ambiguous_function_call_expression",
        anonymous_array_expression => "anonymous_array_expression",
        anonymous_hash_expression => "anonymous_hash_expression",
        anonymous_method_expression => "anonymous_method_expression",
        anonymous_subroutine_expression => "anonymous_subroutine_expression",
        array => "array",
        assignment_expression => "assignment_expression",
        attribute => "attribute",
        attribute_name => "attribute_name",
        attribute_value => "attribute_value",
        attrlist => "attrlist",
        bareword => "bareword",
        binary_expression => "binary_expression",
        block => "block",
        block_statement => "block_statement",
        boolean => "boolean",
        class_statement => "class_statement",
        comment => "comment",
        conditional_expression => "conditional_expression",
        conditional_statement => "conditional_statement",
        cstyle_for_statement => "cstyle_for_statement",
        else_clause => "else",
        elsif_clause => "elsif",
        equality_expression => "equality_expression",
        expression_statement => "expression_statement",
        for_statement => "for_statement",
        func0op_call_expression => "func0op_call_expression",
        func1op_call_expression => "func1op_call_expression",
        function => "function",
        function_call_expression => "function_call_expression",
        hash => "hash",
        identifier => "identifier",
        interpolated_string_literal => "interpolated_string_literal",
        list_expression => "list_expression",
        logical_not_expression => "logical_not_expression",
        loop_statement => "loop_statement",
        lowprec_logical_expression => "lowprec_logical_expression",
        mandatory_parameter => "mandatory_parameter",
        method => "method",
        method_call_expression => "method_call_expression",
        method_declaration_statement => "method_declaration_statement",
        named_parameter => "named_parameter",
        number => "number",
        optional_parameter => "optional_parameter",
        package => "package",
        package_statement => "package_statement",
        parenthesized_expression => "parenthesized_expression",
        pod => "pod",
        quoted_word_list => "quoted_word_list",
        relational_expression => "relational_expression",
        require_expression => "require_expression",
        return_expression => "return_expression",
        role_statement => "role_statement",
        scalar => "scalar",
        signature => "signature",
        slurpy_parameter => "slurpy_parameter",
        string_content => "string_content",
        string_literal => "string_literal",
        subroutine_declaration_statement => "subroutine_declaration_statement",
        try_statement => "try_statement",
        unary_expression => "unary_expression",
        undef_expression => "undef_expression",
        use_statement => "use_statement",
        variable_declaration => "variable_declaration",
    }
}

static PERL_KINDS: LazyLock<PerlKinds> =
    LazyLock::new(|| PerlKinds::from_language(&ts_parser_perl::LANGUAGE.into()));

#[inline]
pub(crate) fn kinds() -> &'static PerlKinds {
    &PERL_KINDS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_perl_node_kinds_resolve() {
        let missing = kinds().unresolved_fields();
        assert!(
            missing.is_empty(),
            "unresolved Perl tree-sitter node kinds: {missing:?}"
        );
    }
}
