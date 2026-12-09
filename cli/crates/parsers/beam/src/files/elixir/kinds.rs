use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;

define_node_kinds! {
    pub(crate) struct ElixirKinds {
        after_block => "after_block",
        alias => "alias",
        anonymous_function => "anonymous_function",
        arguments => "arguments",
        atom => "atom",
        binary_operator => "binary_operator",
        boolean => "boolean",
        call => "call",
        catch_block => "catch_block",
        comment => "comment",
        do_block => "do_block",
        dot => "dot",
        else_block => "else_block",
        float => "float",
        identifier => "identifier",
        integer => "integer",
        interpolation => "interpolation",
        keywords => "keywords",
        list => "list",
        map => "map",
        nil => "nil",
        pair => "pair",
        rescue_block => "rescue_block",
        stab_clause => "stab_clause",
        string => "string",
        tuple => "tuple",
        unary_operator => "unary_operator",
    }
}

static ELIXIR_KINDS: LazyLock<ElixirKinds> =
    LazyLock::new(|| ElixirKinds::from_language(&arborium_elixir::language().into()));

#[inline]
pub(crate) fn kinds() -> &'static ElixirKinds {
    &ELIXIR_KINDS
}
