use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;

define_node_kinds! {
    /// Pre-resolved `u16` Tree-sitter `kind_id` table for the C# grammar.
    pub(crate) struct CSharpKinds {
        named {
            accessor_declaration => "accessor_declaration",
        accessor_list => "accessor_list",
        alias_qualified_name => "alias_qualified_name",
        argument => "argument",
        argument_list => "argument_list",
        arrow_expression_clause => "arrow_expression_clause",
        assignment_expression => "assignment_expression",
        attribute => "attribute",
        attribute_argument => "attribute_argument",
        attribute_argument_list => "attribute_argument_list",
        attribute_list => "attribute_list",
        await_expression => "await_expression",
        base_list => "base_list",
        binary_expression => "binary_expression",
        block => "block",
        boolean_literal => "boolean_literal",
        break_statement => "break_statement",
        catch_clause => "catch_clause",
        catch_declaration => "catch_declaration",
        character_literal => "character_literal",
        class_declaration => "class_declaration",
        comment => "comment",
        compilation_unit => "compilation_unit",
        conditional_expression => "conditional_expression",
        constructor_declaration => "constructor_declaration",
        continue_statement => "continue_statement",
        conversion_operator_declaration => "conversion_operator_declaration",
        declaration_list => "declaration_list",
        delegate_declaration => "delegate_declaration",
        destructor_declaration => "destructor_declaration",
        do_statement => "do_statement",
        empty_statement => "empty_statement",
        enum_declaration => "enum_declaration",
        enum_member_declaration => "enum_member_declaration",
        enum_member_declaration_list => "enum_member_declaration_list",
        escape_sequence => "escape_sequence",
        event_declaration => "event_declaration",
        event_field_declaration => "event_field_declaration",
        expression_statement => "expression_statement",
        field_declaration => "field_declaration",
        file_scoped_namespace_declaration => "file_scoped_namespace_declaration",
        finally_clause => "finally_clause",
        for_statement => "for_statement",
        foreach_statement => "foreach_statement",
        generic_name => "generic_name",
        global_statement => "global_statement",
        goto_statement => "goto_statement",
        identifier => "identifier",
        if_statement => "if_statement",
        implicit_object_creation_expression => "implicit_object_creation_expression",
        indexer_declaration => "indexer_declaration",
        integer_literal => "integer_literal",
        interface_declaration => "interface_declaration",
        interpolated_string_expression => "interpolated_string_expression",
        interpolation => "interpolation",
        interpolation_alignment_clause => "interpolation_alignment_clause",
        interpolation_brace => "interpolation_brace",
        interpolation_format_clause => "interpolation_format_clause",
        interpolation_quote => "interpolation_quote",
        interpolation_start => "interpolation_start",
        invocation_expression => "invocation_expression",
        lambda_expression => "lambda_expression",
        local_declaration_statement => "local_declaration_statement",
        local_function_statement => "local_function_statement",
        lock_statement => "lock_statement",
        member_access_expression => "member_access_expression",
        method_declaration => "method_declaration",
        modifier => "modifier",
        namespace_declaration => "namespace_declaration",
        null_literal => "null_literal",
        object_creation_expression => "object_creation_expression",
        operator_declaration => "operator_declaration",
        parameter => "parameter",
        parameter_list => "parameter_list",
        preproc_if => "preproc_if",
        preproc_region => "preproc_region",
        property_declaration => "property_declaration",
        qualified_name => "qualified_name",
        raw_string_literal => "raw_string_literal",
        real_literal => "real_literal",
        record_declaration => "record_declaration",
        return_statement => "return_statement",
        string_content => "string_content",
        string_literal => "string_literal",
        struct_declaration => "struct_declaration",
        switch_body => "switch_body",
        switch_expression => "switch_expression",
        switch_expression_arm => "switch_expression_arm",
        switch_section => "switch_section",
        switch_statement => "switch_statement",
        throw_expression => "throw_expression",
        throw_statement => "throw_statement",
        try_statement => "try_statement",
        using_directive => "using_directive",
        using_statement => "using_statement",
        variable_declaration => "variable_declaration",
        variable_declarator => "variable_declarator",
        verbatim_string_literal => "verbatim_string_literal",
        while_statement => "while_statement",
        yield_statement => "yield_statement",
        }
        anon {
            await_kw => "await",
        }
    }
}

static CSHARP_KINDS: LazyLock<CSharpKinds> =
    LazyLock::new(|| CSharpKinds::from_language(&tree_sitter_c_sharp::LANGUAGE.into()));

#[inline]
pub(crate) fn kinds() -> &'static CSharpKinds {
    &CSHARP_KINDS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_csharp_node_kinds_resolve() {
        let missing = kinds().unresolved_fields();
        assert!(
            missing.is_empty(),
            "unresolved C# tree-sitter node kinds: {missing:?}"
        );
    }
}
