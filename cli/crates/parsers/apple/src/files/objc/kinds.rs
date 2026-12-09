use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;

define_node_kinds! {
    pub(crate) struct ObjcKinds {
        argument_list => "argument_list",
        assignment_expression => "assignment_expression",
        binary_expression => "binary_expression",
        call_expression => "call_expression",
        catch_clause => "catch_clause",
        class_implementation => "class_implementation",
        class_interface => "class_interface",
        comment => "comment",
        compound_statement => "compound_statement",
        declaration => "declaration",
        do_statement => "do_statement",
        expression_statement => "expression_statement",
        field_expression => "field_expression",
        for_statement => "for_statement",
        function_declarator => "function_declarator",
        function_definition => "function_definition",
        identifier => "identifier",
        if_statement => "if_statement",
        init_declarator => "init_declarator",
        message_expression => "message_expression",
        method_declaration => "method_declaration",
        method_definition => "method_definition",
        method_parameter => "method_parameter",
        module_import => "module_import",
        number_literal => "number_literal",
        parameter_declaration => "parameter_declaration",
        parameter_list => "parameter_list",
        parenthesized_expression => "parenthesized_expression",
        preproc_include => "preproc_include",
        primitive_type => "primitive_type",
        property_declaration => "property_declaration",
        protocol_declaration => "protocol_declaration",
        protocol_reference_list => "protocol_reference_list",
        return_statement => "return_statement",
        string_literal => "string_literal",
        switch_statement => "switch_statement",
        system_lib_string => "system_lib_string",
        try_statement => "try_statement",
        type_identifier => "type_identifier",
        unary_expression => "unary_expression",
        while_statement => "while_statement",
    }
}

static OBJC_KINDS: LazyLock<ObjcKinds> =
    LazyLock::new(|| ObjcKinds::from_language(&arborium_objc::language().into()));

#[inline]
pub(crate) fn kinds() -> &'static ObjcKinds {
    &OBJC_KINDS
}
