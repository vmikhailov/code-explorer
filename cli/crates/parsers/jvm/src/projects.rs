//! JVM project & workspace manifest parsers (`maven`, `gradle`, `sbt`, `clojure_proj`)
//! — pure UAST output, zero `std::fs`.

pub mod clojure_proj;
pub mod gradle;
pub mod maven;
pub mod sbt;
