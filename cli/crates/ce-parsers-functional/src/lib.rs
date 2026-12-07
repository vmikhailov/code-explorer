//! Functional language parsers: Clojure, Elixir, Erlang, F#, Haskell, OCaml, Scala.

pub mod clojure;
pub mod elixir;
pub mod erlang;
pub mod fsharp;
pub mod haskell;
pub mod ocaml;
pub mod profiles;
pub mod scala;

pub use clojure::ClojureParser;
pub use elixir::ElixirParser;
pub use erlang::ErlangParser;
pub use fsharp::FSharpParser;
pub use haskell::HaskellParser;
pub use ocaml::OcamlParser;
pub use scala::ScalaParser;

use ce_parsers_shared::ParserRegistry;

/// Registers all functional language parsers into `registry`.
pub fn register_functional_parsers(registry: &mut ParserRegistry) {
    registry.register(ClojureParser);
    registry.register(ElixirParser);
    registry.register(ErlangParser);
    registry.register(FSharpParser);
    registry.register(HaskellParser);
    registry.register(OcamlParser);
    registry.register(ScalaParser);
}
