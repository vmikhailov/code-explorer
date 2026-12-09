use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;

define_node_kinds! {
    pub(crate) struct SwiftKinds {
        array_literal => "array_literal",
        assignment => "assignment",
        attribute => "attribute",
        boolean_literal => "boolean_literal",
        call_expression => "call_expression",
        call_suffix => "call_suffix",
        catch_block => "catch_block",
        class_body => "class_body",
        class_declaration => "class_declaration",
        comment => "comment",
        control_transfer_statement => "control_transfer_statement",
        defer_statement => "defer_statement",
        deinit_declaration => "deinit_declaration",
        dictionary_literal => "dictionary_literal",
        do_statement => "do_statement",
        enum_class_body => "enum_class_body",
        enum_entry => "enum_entry",
        for_statement => "for_statement",
        function_body => "function_body",
        function_declaration => "function_declaration",
        guard_statement => "guard_statement",
        identifier => "identifier",
        if_statement => "if_statement",
        import_declaration => "import_declaration",
        inheritance_specifier => "inheritance_specifier",
        init_declaration => "init_declaration",
        integer_literal => "integer_literal",
        interpolated_expression => "interpolated_expression",
        lambda_literal => "lambda_literal",
        line_string_literal => "line_string_literal",
        modifiers => "modifiers",
        multi_line_string_literal => "multi_line_string_literal",
        multiline_comment => "multiline_comment",
        navigation_expression => "navigation_expression",
        navigation_suffix => "navigation_suffix",
        nil => "nil",
        parameter => "parameter",
        pattern => "pattern",
        property_declaration => "property_declaration",
        protocol_body => "protocol_body",
        protocol_declaration => "protocol_declaration",
        protocol_function_declaration => "protocol_function_declaration",
        protocol_property_declaration => "protocol_property_declaration",
        real_literal => "real_literal",
        repeat_while_statement => "repeat_while_statement",
        simple_identifier => "simple_identifier",
        statements => "statements",
        switch_entry => "switch_entry",
        switch_statement => "switch_statement",
        ternary_expression => "ternary_expression",
        throw_statement => "throw_statement",
        tuple_expression => "tuple_expression",
        type_annotation => "type_annotation",
        type_identifier => "type_identifier",
        user_type => "user_type",
        value_argument => "value_argument",
        value_arguments => "value_arguments",
        while_statement => "while_statement",
    }
}

static SWIFT_KINDS: LazyLock<SwiftKinds> =
    LazyLock::new(|| SwiftKinds::from_language(&tree_sitter_swift::LANGUAGE.into()));

#[inline]
pub(crate) fn kinds() -> &'static SwiftKinds {
    &SWIFT_KINDS
}
