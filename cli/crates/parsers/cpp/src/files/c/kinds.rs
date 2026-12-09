use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;

define_node_kinds! {
    pub(crate) struct CKinds {
        argument_list => "argument_list",
        assignment_expression => "assignment_expression",
        binary_expression => "binary_expression",
        break_statement => "break_statement",
        call_expression => "call_expression",
        case_statement => "case_statement",
        cast_expression => "cast_expression",
        char_literal => "char_literal",
        comment => "comment",
        compound_statement => "compound_statement",
        conditional_expression => "conditional_expression",
        continue_statement => "continue_statement",
        declaration => "declaration",
        do_statement => "do_statement",
        enum_specifier => "enum_specifier",
        enumerator => "enumerator",
        enumerator_list => "enumerator_list",
        expression_statement => "expression_statement",
        false_lit => "false",
        field_declaration => "field_declaration",
        field_declaration_list => "field_declaration_list",
        field_expression => "field_expression",
        field_identifier => "field_identifier",
        for_statement => "for_statement",
        function_declarator => "function_declarator",
        function_definition => "function_definition",
        identifier => "identifier",
        if_statement => "if_statement",
        init_declarator => "init_declarator",
        initializer_list => "initializer_list",
        null_lit => "null",
        number_literal => "number_literal",
        parameter_declaration => "parameter_declaration",
        parameter_list => "parameter_list",
        parenthesized_expression => "parenthesized_expression",
        pointer_declarator => "pointer_declarator",
        preproc_def => "preproc_def",
        preproc_function_def => "preproc_function_def",
        preproc_include => "preproc_include",
        primitive_type => "primitive_type",
        return_statement => "return_statement",
        sized_type_specifier => "sized_type_specifier",
        storage_class_specifier => "storage_class_specifier",
        string_literal => "string_literal",
        struct_specifier => "struct_specifier",
        subscript_expression => "subscript_expression",
        switch_statement => "switch_statement",
        system_lib_string => "system_lib_string",
        true_lit => "true",
        type_definition => "type_definition",
        type_identifier => "type_identifier",
        type_qualifier => "type_qualifier",
        unary_expression => "unary_expression",
        union_specifier => "union_specifier",
        update_expression => "update_expression",
        while_statement => "while_statement",
    }
}

static C_KINDS: LazyLock<CKinds> =
    LazyLock::new(|| CKinds::from_language(&tree_sitter_c::LANGUAGE.into()));

#[inline]
pub(crate) fn kinds() -> &'static CKinds {
    &C_KINDS
}
