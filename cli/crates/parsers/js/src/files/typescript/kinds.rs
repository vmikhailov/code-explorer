//! Pre-resolved `u16` Tree-sitter `kind_id` table for TypeScript / TSX / JavaScript grammars.

use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;
use tree_sitter::Language;

define_node_kinds! {
    /// Pre-resolved `u16` Tree-sitter `kind_id` table for TypeScript / TSX / JavaScript grammars.
    ///
    /// Grammar-specific node kinds (e.g. `interface_declaration` in JS or `jsx_element` in `.ts`)
    /// resolve to `0`; always match with `id != 0`.
    pub(crate) struct TsKinds {
        named {
            abstract_class_declaration => "abstract_class_declaration",
            abstract_method_signature => "abstract_method_signature",
            accessibility_modifier => "accessibility_modifier",
            ambient_declaration => "ambient_declaration",
            arguments => "arguments",
            array => "array",
            array_pattern => "array_pattern",
            array_type => "array_type",
            arrow_function => "arrow_function",
            as_expression => "as_expression",
            assignment_expression => "assignment_expression",
            assignment_pattern => "assignment_pattern",
            augmented_assignment_expression => "augmented_assignment_expression",
            await_expression => "await_expression",
            binary_expression => "binary_expression",
            break_statement => "break_statement",
            call_expression => "call_expression",
            catch_clause => "catch_clause",
            class_body => "class_body",
            class_declaration => "class_declaration",
            class_expr => "class",
            class_heritage => "class_heritage",
            comment => "comment",
            continue_statement => "continue_statement",
            decorator => "decorator",
            do_statement => "do_statement",
            else_clause => "else_clause",
            empty_statement => "empty_statement",
            enum_assignment => "enum_assignment",
            enum_body => "enum_body",
            enum_declaration => "enum_declaration",
            escape_sequence => "escape_sequence",
            export_clause => "export_clause",
            export_statement => "export_statement",
            expression_statement => "expression_statement",
            extends_clause => "extends_clause",
            extends_type_clause => "extends_type_clause",
            false_lit => "false",
            field_definition => "field_definition",
            finally_clause => "finally_clause",
            for_in_statement => "for_in_statement",
            for_statement => "for_statement",
            formal_parameters => "formal_parameters",
            function_declaration => "function_declaration",
            function_expression => "function_expression",
            generator_function => "generator_function",
            generator_function_declaration => "generator_function_declaration",
            generic_type => "generic_type",
            identifier => "identifier",
            if_statement => "if_statement",
            implements_clause => "implements_clause",
            import => "import",
            import_clause => "import_clause",
            import_statement => "import_statement",
            instantiation_expression => "instantiation_expression",
            interface_body => "interface_body",
            interface_declaration => "interface_declaration",
            internal_module => "internal_module",
            intersection_type => "intersection_type",
            jsx_attribute => "jsx_attribute",
            jsx_element => "jsx_element",
            jsx_expression => "jsx_expression",
            jsx_fragment => "jsx_fragment",
            jsx_opening_element => "jsx_opening_element",
            jsx_self_closing_element => "jsx_self_closing_element",
            jsx_text => "jsx_text",
            lexical_declaration => "lexical_declaration",
            literal_type => "literal_type",
            member_expression => "member_expression",
            meta_property => "meta_property",
            method_definition => "method_definition",
            method_signature => "method_signature",
            module => "module",
            namespace_import => "namespace_import",
            new_expression => "new_expression",
            non_null_expression => "non_null_expression",
            null_lit => "null",
            number => "number",
            object => "object",
            object_assignment_pattern => "object_assignment_pattern",
            object_pattern => "object_pattern",
            object_type => "object_type",
            optional_parameter => "optional_parameter",
            pair => "pair",
            pair_pattern => "pair_pattern",
            parenthesized_expression => "parenthesized_expression",
            parenthesized_type => "parenthesized_type",
            private_property_identifier => "private_property_identifier",
            program => "program",
            property_definition => "property_definition",
            property_identifier => "property_identifier",
            property_signature => "property_signature",
            public_field_definition => "public_field_definition",
            regex => "regex",
            required_parameter => "required_parameter",
            rest_parameter => "rest_parameter",
            rest_pattern => "rest_pattern",
            return_statement => "return_statement",
            satisfies_expression => "satisfies_expression",
            shorthand_property_identifier => "shorthand_property_identifier",
            shorthand_property_identifier_pattern => "shorthand_property_identifier_pattern",
            spread_element => "spread_element",
            statement_block => "statement_block",
            string => "string",
            string_fragment => "string_fragment",
            subscript_expression => "subscript_expression",
            super_kw => "super",
            switch_body => "switch_body",
            switch_statement => "switch_statement",
            template_string => "template_string",
            template_substitution => "template_substitution",
            ternary_expression => "ternary_expression",
            this_kw => "this",
            throw_statement => "throw_statement",
            true_lit => "true",
            try_statement => "try_statement",
            type_alias_declaration => "type_alias_declaration",
            type_annotation => "type_annotation",
            type_arguments => "type_arguments",
            type_assertion => "type_assertion",
            type_identifier => "type_identifier",
            unary_expression => "unary_expression",
            undefined_lit => "undefined",
            union_type => "union_type",
            variable_declaration => "variable_declaration",
            variable_declarator => "variable_declarator",
            while_statement => "while_statement",
            with_statement => "with_statement",
            yield_expression => "yield_expression",
        }
        anon {
            default_kw => "default",
            star_tok => "*",
        }
    }
}

pub(crate) static TS_LANGUAGE: LazyLock<Language> =
    LazyLock::new(|| tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into());
pub(crate) static TSX_LANGUAGE: LazyLock<Language> =
    LazyLock::new(|| tree_sitter_typescript::LANGUAGE_TSX.into());
pub(crate) static JS_LANGUAGE: LazyLock<Language> =
    LazyLock::new(|| tree_sitter_javascript::LANGUAGE.into());

pub(crate) static TS_KINDS: LazyLock<TsKinds> =
    LazyLock::new(|| TsKinds::from_language(&TS_LANGUAGE));
pub(crate) static TSX_KINDS: LazyLock<TsKinds> =
    LazyLock::new(|| TsKinds::from_language(&TSX_LANGUAGE));
pub(crate) static JS_KINDS: LazyLock<TsKinds> =
    LazyLock::new(|| TsKinds::from_language(&JS_LANGUAGE));

impl TsKinds {
    #[inline]
    pub(crate) fn is_loop_stmt(&self, id: u16) -> bool {
        id != 0
            && (id == self.for_statement
                || id == self.for_in_statement
                || id == self.while_statement
                || id == self.do_statement)
    }

    #[inline]
    pub(crate) fn is_function_expr(&self, id: u16) -> bool {
        id != 0
            && (id == self.arrow_function
                || id == self.function_expression
                || id == self.generator_function)
    }
}
