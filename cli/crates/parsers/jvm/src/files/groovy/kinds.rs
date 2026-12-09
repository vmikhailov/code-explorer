//! Pre-resolved `u16` Tree-sitter `kind_id` table for the Groovy grammar (`arborium-groovy`).

use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;

define_node_kinds! {
    pub(crate) struct GroovyKinds {
        annotation => "annotation",
        class_definition => "class_definition",
        dotted_identifier => "dotted_identifier",
        function_call => "function_call",
        function_declaration => "function_declaration",
        function_definition => "function_definition",
        groovy_import => "groovy_import",
        groovy_package => "groovy_package",
        identifier => "identifier",
        juxt_function_call => "juxt_function_call",
        string => "string",
    }
}

static GROOVY_KINDS: LazyLock<GroovyKinds> =
    LazyLock::new(|| GroovyKinds::from_language(&arborium_groovy::language().into()));

#[inline]
pub(crate) fn kinds() -> &'static GroovyKinds {
    &GROOVY_KINDS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_groovy_node_kinds_resolve() {
        let missing = kinds().unresolved_fields();
        assert!(
            missing.is_empty(),
            "unresolved Groovy tree-sitter node kinds: {missing:?}"
        );
    }
}
