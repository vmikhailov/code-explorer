use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;

define_node_kinds! {
    pub(crate) struct FSharpKinds {
        application_expression => "application_expression",
        attribute => "attribute",
        attributes => "attributes",
        class_inherits_decl => "class_inherits_decl",
        enum_type_defn => "enum_type_defn",
        function_declaration_left => "function_declaration_left",
        function_or_value_defn => "function_or_value_defn",
        identifier => "identifier",
        import_decl => "import_decl",
        interface_implementation => "interface_implementation",
        interface_type_defn => "interface_type_defn",
        long_identifier => "long_identifier",
        long_identifier_or_op => "long_identifier_or_op",
        member_defn => "member_defn",
        method_or_prop_defn => "method_or_prop_defn",
        module_defn => "module_defn",
        named_module => "named_module",
        namespace => "namespace",
        record_type_defn => "record_type_defn",
        string => "string",
        type_abbrev_defn => "type_abbrev_defn",
        type_attribute => "type_attribute",
        type_attributes => "type_attributes",
        type_definition => "type_definition",
        type_name => "type_name",
        union_type_defn => "union_type_defn",
    }
}

static FSHARP_KINDS: LazyLock<FSharpKinds> =
    LazyLock::new(|| FSharpKinds::from_language(&arborium_fsharp::language().into()));

#[inline]
pub(crate) fn kinds() -> &'static FSharpKinds {
    &FSHARP_KINDS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_fsharp_node_kinds_resolve() {
        let missing = kinds().unresolved_fields();
        assert!(
            missing.is_empty(),
            "unresolved F# tree-sitter node kinds: {missing:?}"
        );
    }
}
