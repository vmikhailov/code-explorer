use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;

define_node_kinds! {
    /// Pre-resolved `u16` Tree-sitter `kind_id` table for the Ruby grammar.
    pub(crate) struct RubyKinds {
        argument_list => "argument_list",
        array => "array",
        assignment => "assignment",
        begin => "begin",
        binary => "binary",
        block => "block",
        block_parameter => "block_parameter",
        body_statement => "body_statement",
        call => "call",
        case => "case",
        case_match => "case_match",
        class => "class",
        class_variable => "class_variable",
        comment => "comment",
        conditional => "conditional",
        constant => "constant",
        do_block => "do_block",
        element_reference => "element_reference",
        else_clause => "else",
        elsif_clause => "elsif",
        ensure_clause => "ensure",
        false_lit => "false",
        float => "float",
        for_stmt => "for",
        global_variable => "global_variable",
        hash => "hash",
        hash_key_symbol => "hash_key_symbol",
        hash_splat_parameter => "hash_splat_parameter",
        identifier => "identifier",
        if_modifier => "if_modifier",
        if_stmt => "if",
        instance_variable => "instance_variable",
        integer => "integer",
        keyword_parameter => "keyword_parameter",
        lambda => "lambda",
        method => "method",
        method_parameters => "method_parameters",
        module => "module",
        nil_lit => "nil",
        operator_assignment => "operator_assignment",
        optional_parameter => "optional_parameter",
        pair => "pair",
        parenthesized_statements => "parenthesized_statements",
        regex => "regex",
        rescue_clause => "rescue",
        return_stmt => "return",
        scope_resolution => "scope_resolution",
        self_expr => "self",
        simple_symbol => "simple_symbol",
        singleton_method => "singleton_method",
        splat_parameter => "splat_parameter",
        string => "string",
        string_content => "string_content",
        super_expr => "super",
        superclass => "superclass",
        then_clause => "then",
        true_lit => "true",
        unary => "unary",
        unless_modifier => "unless_modifier",
        unless_stmt => "unless",
        until_stmt => "until",
        while_stmt => "while",
    }
}

static RUBY_KINDS: LazyLock<RubyKinds> =
    LazyLock::new(|| RubyKinds::from_language(&tree_sitter_ruby::LANGUAGE.into()));

#[inline]
pub(crate) fn kinds() -> &'static RubyKinds {
    &RUBY_KINDS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_ruby_node_kinds_resolve() {
        let missing = kinds().unresolved_fields();
        assert!(
            missing.is_empty(),
            "unresolved Ruby tree-sitter node kinds: {missing:?}"
        );
    }
}
