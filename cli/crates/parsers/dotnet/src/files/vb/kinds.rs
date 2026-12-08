use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;

define_node_kinds! {
    pub(crate) struct VbKinds {
        attribute => "attribute",
        class_block => "class_block",
        constructor_declaration => "constructor_declaration",
        enum_block => "enum_block",
        identifier => "identifier",
        implements_clause => "implements_clause",
        imports_statement => "imports_statement",
        inherits_clause => "inherits_clause",
        interface_block => "interface_block",
        method_declaration => "method_declaration",
        module_block => "module_block",
        namespace_block => "namespace_block",
        namespace_name => "namespace_name",
        property_declaration => "property_declaration",
        string_literal => "string_literal",
        structure_block => "structure_block",
    }
}

static VB_KINDS: LazyLock<VbKinds> =
    LazyLock::new(|| VbKinds::from_language(&arborium_vb::language().into()));

#[inline]
pub(crate) fn kinds() -> &'static VbKinds {
    &VB_KINDS
}
