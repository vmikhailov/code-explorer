//! Pre-resolved `u16` Tree-sitter `kind_id` table for the Clojure grammar (`arborium-clojure`).

use std::sync::LazyLock;

use ce_parser_sdk::define_node_kinds;

define_node_kinds! {
    pub(crate) struct ClojureKinds {
        list_lit => "list_lit",
        str_lit => "str_lit",
        sym_lit => "sym_lit",
        vec_lit => "vec_lit",
    }
}

static CLOJURE_KINDS: LazyLock<ClojureKinds> =
    LazyLock::new(|| ClojureKinds::from_language(&arborium_clojure::language().into()));

#[inline]
pub(crate) fn kinds() -> &'static ClojureKinds {
    &CLOJURE_KINDS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_clojure_node_kinds_resolve() {
        let missing = kinds().unresolved_fields();
        assert!(
            missing.is_empty(),
            "unresolved Clojure tree-sitter node kinds: {missing:?}"
        );
    }
}
