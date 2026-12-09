use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;

define_node_kinds! {
    pub(crate) struct ErlangKinds {
        anonymous_fun => "anonymous_fun",
        atom => "atom",
        behaviour_attribute => "behaviour_attribute",
        binary_op_expr => "binary_op_expr",
        call => "call",
        case_expr => "case_expr",
        catch_expr => "catch_expr",
        clause_body => "clause_body",
        comment => "comment",
        export_attribute => "export_attribute",
        expr_args => "expr_args",
        float => "float",
        fun_decl => "fun_decl",
        function_clause => "function_clause",
        if_expr => "if_expr",
        import_attribute => "import_attribute",
        integer => "integer",
        list => "list",
        map_expr => "map_expr",
        match_expr => "match_expr",
        module_attribute => "module_attribute",
        pp_define => "pp_define",
        pp_include => "pp_include",
        pp_include_lib => "pp_include_lib",
        receive_expr => "receive_expr",
        record_decl => "record_decl",
        record_field => "record_field",
        remote => "remote",
        remote_module => "remote_module",
        spec => "spec",
        string => "string",
        try_expr => "try_expr",
        tuple => "tuple",
        unary_op_expr => "unary_op_expr",
        var => "var",
    }
}

static ERLANG_KINDS: LazyLock<ErlangKinds> =
    LazyLock::new(|| ErlangKinds::from_language(&arborium_erlang::language().into()));

#[inline]
pub(crate) fn kinds() -> &'static ErlangKinds {
    &ERLANG_KINDS
}
