use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;

define_node_kinds! {
    /// Pre-resolved `u16` Tree-sitter `kind_id` table for the Zig (`arborium-zig`) grammar.
    pub(crate) struct ZigKinds {
        named {
            assign_expr => "AssignExpr",
        binary_expr => "BinaryExpr",
        block => "Block",
        block_expr => "BlockExpr",
        block_expr_stmt => "BlockExprStatement",
        builtin_id => "BUILTINIDENTIFIER",
        char_lit => "CHAR_LITERAL",
        container_decl => "ContainerDecl",
        container_decl_type => "ContainerDeclType",
        container_doc_comment => "container_doc_comment",
        container_field => "ContainerField",
        decl => "Decl",
        doc_comment => "doc_comment",
        field_init => "FieldInit",
        field_or_fn_call => "FieldOrFnCall",
        float_lit => "FLOAT",
        fn_call_args => "FnCallArguments",
        fn_proto => "FnProto",
        for_expr => "ForExpr",
        for_stmt => "ForStatement",
        grouped_expr => "GroupedExpr",
        identifier => "IDENTIFIER",
        if_expr => "IfExpr",
        if_prefix => "IfPrefix",
        if_stmt => "IfStatement",
        init_list => "InitList",
        int_lit => "INTEGER",
        line_comment => "line_comment",
        line_string => "LINESTRING",
        loop_expr => "LoopExpr",
        loop_stmt => "LoopStatement",
        param_decl => "ParamDecl",
        param_decl_list => "ParamDeclList",
        param_type => "ParamType",
        statement => "Statement",
        string_lit => "STRINGLITERALSINGLE",
        suffix_expr => "SuffixExpr",
        switch_expr => "SwitchExpr",
        switch_prong => "SwitchProng",
        test_decl => "TestDecl",
        unary_expr => "UnaryExpr",
        var_decl => "VarDecl",
        while_expr => "WhileExpr",
        while_stmt => "WhileStatement",
        }
        anon {
            eq_tok => "=",
        }
    }
}

static ZIG_KINDS: LazyLock<ZigKinds> =
    LazyLock::new(|| ZigKinds::from_language(&arborium_zig::language().into()));

#[inline]
pub(crate) fn kinds() -> &'static ZigKinds {
    &ZIG_KINDS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_zig_node_kinds_resolve() {
        let missing = kinds().unresolved_fields();
        assert!(
            missing.is_empty(),
            "unresolved Zig tree-sitter node kinds: {missing:?}"
        );
    }
}
