//! Pre-resolved `u16` Tree-sitter `kind_id` table for the Java grammar.

use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;

define_node_kinds! {
    pub(crate) struct JavaKinds {
        named {
            annotation => "annotation",
            annotation_argument_list => "annotation_argument_list",
            annotation_type_declaration => "annotation_type_declaration",
            annotation_type_element_declaration => "annotation_type_element_declaration",
            argument_list => "argument_list",
            array_access => "array_access",
            array_initializer => "array_initializer",
            assignment_expression => "assignment_expression",
            binary_expression => "binary_expression",
            binary_integer_literal => "binary_integer_literal",
            block => "block",
            block_comment => "block_comment",
            break_statement => "break_statement",
            cast_expression => "cast_expression",
            catch_clause => "catch_clause",
            catch_formal_parameter => "catch_formal_parameter",
            catch_type => "catch_type",
            character_literal => "character_literal",
            class_body => "class_body",
            class_declaration => "class_declaration",
            compact_constructor_declaration => "compact_constructor_declaration",
            constant_declaration => "constant_declaration",
            constructor_body => "constructor_body",
            constructor_declaration => "constructor_declaration",
            continue_statement => "continue_statement",
            decimal_floating_point_literal => "decimal_floating_point_literal",
            decimal_integer_literal => "decimal_integer_literal",
            do_statement => "do_statement",
            element_value_array_initializer => "element_value_array_initializer",
            element_value_pair => "element_value_pair",
            enhanced_for_statement => "enhanced_for_statement",
            enum_body => "enum_body",
            enum_body_declarations => "enum_body_declarations",
            enum_constant => "enum_constant",
            enum_declaration => "enum_declaration",
            explicit_constructor_invocation => "explicit_constructor_invocation",
            expression_statement => "expression_statement",
            extends_interfaces => "extends_interfaces",
            false_lit => "false",
            field_access => "field_access",
            field_declaration => "field_declaration",
            finally_clause => "finally_clause",
            for_statement => "for_statement",
            formal_parameter => "formal_parameter",
            formal_parameters => "formal_parameters",
            generic_type => "generic_type",
            hex_floating_point_literal => "hex_floating_point_literal",
            hex_integer_literal => "hex_integer_literal",
            identifier => "identifier",
            if_statement => "if_statement",
            import_declaration => "import_declaration",
            interface_body => "interface_body",
            interface_declaration => "interface_declaration",
            lambda_expression => "lambda_expression",
            line_comment => "line_comment",
            local_variable_declaration => "local_variable_declaration",
            marker_annotation => "marker_annotation",
            method_declaration => "method_declaration",
            method_invocation => "method_invocation",
            modifiers => "modifiers",
            null_literal => "null_literal",
            object_creation_expression => "object_creation_expression",
            octal_integer_literal => "octal_integer_literal",
            package_declaration => "package_declaration",
            parenthesized_expression => "parenthesized_expression",
            receiver_parameter => "receiver_parameter",
            record_declaration => "record_declaration",
            return_statement => "return_statement",
            scoped_identifier => "scoped_identifier",
            scoped_type_identifier => "scoped_type_identifier",
            spread_parameter => "spread_parameter",
            string_literal => "string_literal",
            super_kw => "super",
            super_interfaces => "super_interfaces",
            superclass => "superclass",
            switch_block => "switch_block",
            switch_expression => "switch_expression",
            synchronized_statement => "synchronized_statement",
            ternary_expression => "ternary_expression",
            this_kw => "this",
            throw_statement => "throw_statement",
            true_lit => "true",
            try_statement => "try_statement",
            try_with_resources_statement => "try_with_resources_statement",
            type_arguments => "type_arguments",
            type_identifier => "type_identifier",
            type_list => "type_list",
            unary_expression => "unary_expression",
            variable_declarator => "variable_declarator",
            while_statement => "while_statement",
            yield_statement => "yield_statement",
        }
        anon {
            asterisk => "*",
            kw_abstract => "abstract",
            kw_default => "default",
            kw_final => "final",
            kw_private => "private",
            kw_protected => "protected",
            kw_public => "public",
            kw_sealed => "sealed",
            kw_static => "static",
            kw_synchronized => "synchronized",
        }
    }
}

static JAVA_KINDS: LazyLock<JavaKinds> =
    LazyLock::new(|| JavaKinds::from_language(&tree_sitter_java::LANGUAGE.into()));

#[inline]
pub(crate) fn kinds() -> &'static JavaKinds {
    &JAVA_KINDS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_java_node_kinds_resolve() {
        let missing = kinds().unresolved_fields();
        assert!(
            missing.is_empty(),
            "unresolved Java tree-sitter node kinds: {missing:?}"
        );
    }
}
