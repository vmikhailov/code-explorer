//! Pre-resolved `u16` Tree-sitter `kind_id` table for the Scala grammar (`tree-sitter-scala`).

use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;

define_node_kinds! {
    pub(crate) struct ScalaKinds {
        call_expression => "call_expression",
        class_definition => "class_definition",
        enum_definition => "enum_definition",
        extends_clause => "extends_clause",
        function_declaration => "function_declaration",
        function_definition => "function_definition",
        identifier => "identifier",
        import_declaration => "import_declaration",
        object_definition => "object_definition",
        package_clause => "package_clause",
        package_identifier => "package_identifier",
        string => "string",
        trait_definition => "trait_definition",
        type_identifier => "type_identifier",
    }
}

static SCALA_KINDS: LazyLock<ScalaKinds> =
    LazyLock::new(|| ScalaKinds::from_language(&tree_sitter_scala::LANGUAGE.into()));

#[inline]
pub(crate) fn kinds() -> &'static ScalaKinds {
    &SCALA_KINDS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_scala_node_kinds_resolve() {
        let missing = kinds().unresolved_fields();
        assert!(
            missing.is_empty(),
            "unresolved Scala tree-sitter node kinds: {missing:?}"
        );
    }
}
