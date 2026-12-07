//! OOP & application language parsers: C#, C++, Dart, Groovy, Java, Kotlin, Objective-C, PHP, Python, Ruby, Swift, TypeScript/JS.

pub mod abap;
pub mod cpp;
pub mod csharp;
pub mod dart;
pub mod groovy;
pub mod java;
pub mod kotlin;
pub mod objc;
pub mod php;
pub mod profiles;
mod profiles_t1;
mod profiles_t2;
pub mod python;
pub mod ruby;
pub mod swift;
pub mod typescript;
pub mod vb;

pub use abap::AbapParser;
pub use cpp::CppParser;
pub use csharp::{CSharpParser, RazorParser, XamlParser};
pub use dart::DartParser;
pub use groovy::GroovyParser;
pub use java::{JavaParser, JvmViewParser};
pub use kotlin::KotlinParser;
pub use objc::ObjcParser;
pub use php::PhpParser;
pub use python::PythonParser;
pub use ruby::RubyParser;
pub use swift::SwiftParser;
pub use typescript::{GraphQLParser, SfcParser, TypeScriptParser};
pub use vb::VbNetParser;

use ce_parsers_shared::ParserRegistry;

/// Registers all OOP & application language parsers into `registry`.
pub fn register_oop_parsers(registry: &mut ParserRegistry) {
    registry.register(AbapParser);
    registry.register(CSharpParser::new());
    registry.register(RazorParser::new());
    registry.register(XamlParser);
    registry.register(CppParser);
    registry.register(DartParser);
    registry.register(GroovyParser);
    registry.register(TypeScriptParser::new());
    registry.register(SfcParser::new());
    registry.register(PythonParser::new());
    registry.register(JavaParser::new());
    registry.register(JvmViewParser);
    registry.register(KotlinParser);
    registry.register(ObjcParser);
    registry.register(PhpParser);
    registry.register(RubyParser);
    registry.register(SwiftParser);
    registry.register(VbNetParser);
}
