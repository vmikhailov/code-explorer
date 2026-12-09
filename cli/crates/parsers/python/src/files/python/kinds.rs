//! Pre-resolved `u16` Tree-sitter `kind_id` table for the Python grammar.

use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;

define_node_kinds! {
    /// Pre-resolved `u16` Tree-sitter `kind_id` table for the Python grammar.
    pub(crate) struct PythonKinds {
        aliased_import => "aliased_import",
        argument_list => "argument_list",
        as_pattern => "as_pattern",
        assignment => "assignment",
        attribute => "attribute",
        augmented_assignment => "augmented_assignment",
        await_expr => "await",
        binary_operator => "binary_operator",
        block => "block",
        boolean_operator => "boolean_operator",
        break_statement => "break_statement",
        call => "call",
        class_definition => "class_definition",
        comment => "comment",
        comparison_operator => "comparison_operator",
        concatenated_string => "concatenated_string",
        conditional_expression => "conditional_expression",
        continue_statement => "continue_statement",
        decorated_definition => "decorated_definition",
        decorator => "decorator",
        default_parameter => "default_parameter",
        dictionary => "dictionary",
        dictionary_splat_pattern => "dictionary_splat_pattern",
        dotted_name => "dotted_name",
        elif_clause => "elif_clause",
        else_clause => "else_clause",
        escape_sequence => "escape_sequence",
        except_clause => "except_clause",
        except_group_clause => "except_group_clause",
        expression_statement => "expression_statement",
        false_lit => "false",
        finally_clause => "finally_clause",
        float => "float",
        for_statement => "for_statement",
        function_definition => "function_definition",
        identifier => "identifier",
        if_statement => "if_statement",
        import_from_statement => "import_from_statement",
        import_statement => "import_statement",
        integer => "integer",
        interpolation => "interpolation",
        keyword_argument => "keyword_argument",
        keyword_separator => "keyword_separator",
        lambda => "lambda",
        list => "list",
        list_splat_pattern => "list_splat_pattern",
        match_statement => "match_statement",
        module => "module",
        none_lit => "none",
        not_operator => "not_operator",
        pair => "pair",
        parameters => "parameters",
        parenthesized_expression => "parenthesized_expression",
        pass_statement => "pass_statement",
        positional_separator => "positional_separator",
        raise_statement => "raise_statement",
        relative_import => "relative_import",
        return_statement => "return_statement",
        set => "set",
        string => "string",
        string_content => "string_content",
        subscript => "subscript",
        true_lit => "true",
        try_statement => "try_statement",
        tuple => "tuple",
        typed_default_parameter => "typed_default_parameter",
        typed_parameter => "typed_parameter",
        unary_operator => "unary_operator",
        while_statement => "while_statement",
        wildcard_import => "wildcard_import",
        with_statement => "with_statement",
        yield_expr => "yield",
    }
}

static PYTHON_KINDS: LazyLock<PythonKinds> =
    LazyLock::new(|| PythonKinds::from_language(&tree_sitter_python::LANGUAGE.into()));

#[inline]
pub(crate) fn kinds() -> &'static PythonKinds {
    &PYTHON_KINDS
}
