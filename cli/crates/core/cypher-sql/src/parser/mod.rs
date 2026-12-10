pub mod lexer;
#[allow(clippy::module_inception)]
pub mod parser;
pub mod token;

pub use parser::Parser;
