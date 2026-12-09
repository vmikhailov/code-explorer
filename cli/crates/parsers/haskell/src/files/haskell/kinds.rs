use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;

define_node_kinds! {
    pub(crate) struct HaskellKinds {
        apply => "apply",
        bind => "bind",
        case => "case",
        char_lit => "char",
        class => "class",
        conditional => "conditional",
        constructor => "constructor",
        data_constructor => "data_constructor",
        data_constructors => "data_constructors",
        data_type => "data_type",
        declarations => "declarations",
        do_expr => "do",
        field => "field",
        float_lit => "float",
        function => "function",
        header => "header",
        import => "import",
        imports => "imports",
        instance => "instance",
        integer_lit => "integer",
        lambda => "lambda",
        module => "module",
        name => "name",
        newtype => "newtype",
        patterns => "patterns",
        qualified => "qualified",
        record => "record",
        signature => "signature",
        string => "string",
        type_synonym => "type_synonym",
        variable => "variable",
    }
}

static HASKELL_KINDS: LazyLock<HaskellKinds> =
    LazyLock::new(|| HaskellKinds::from_language(&arborium_haskell::language().into()));

#[inline]
pub(crate) fn kinds() -> &'static HaskellKinds {
    &HASKELL_KINDS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_haskell_node_kinds_resolve() {
        let missing = kinds().unresolved_fields();
        assert!(
            missing.is_empty(),
            "unresolved Haskell tree-sitter node kinds: {missing:?}"
        );
    }
}
