use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;

define_node_kinds! {
    /// Pre-resolved `u16` Tree-sitter `kind_id` table for the Lua grammar.
    pub(crate) struct LuaKinds {
        arguments => "arguments",
        assignment_statement => "assignment_statement",
        binary_expression => "binary_expression",
        block => "block",
        bracket_index_expression => "bracket_index_expression",
        comment => "comment",
        do_statement => "do_statement",
        dot_index_expression => "dot_index_expression",
        else_statement => "else_statement",
        elseif_statement => "elseif_statement",
        expression_list => "expression_list",
        false_lit => "false",
        field => "field",
        for_statement => "for_statement",
        function_call => "function_call",
        function_declaration => "function_declaration",
        function_definition => "function_definition",
        hash_bang_line => "hash_bang_line",
        identifier => "identifier",
        if_statement => "if_statement",
        method_index_expression => "method_index_expression",
        nil_lit => "nil",
        number => "number",
        parameters => "parameters",
        parenthesized_expression => "parenthesized_expression",
        repeat_statement => "repeat_statement",
        return_statement => "return_statement",
        string => "string",
        string_content => "string_content",
        table_constructor => "table_constructor",
        true_lit => "true",
        unary_expression => "unary_expression",
        vararg_expression => "vararg_expression",
        variable_declaration => "variable_declaration",
        variable_list => "variable_list",
        while_statement => "while_statement",
    }
}

static LUA_KINDS: LazyLock<LuaKinds> =
    LazyLock::new(|| LuaKinds::from_language(&arborium_lua::language().into()));

#[inline]
pub(crate) fn kinds() -> &'static LuaKinds {
    &LUA_KINDS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_lua_node_kinds_resolve() {
        let missing = kinds().unresolved_fields();
        assert!(
            missing.is_empty(),
            "unresolved Lua tree-sitter node kinds: {missing:?}"
        );
    }
}
