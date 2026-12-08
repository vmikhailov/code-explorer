//! Infrastructure, schema, build-graph, policy, and script parsers:
//! Terraform/HCL, Azure Bicep, Protobuf, GraphQL, Nix, CMake, Make, Bazel/Starlark,
//! OPA Rego, SQL, Bash/PowerShell/Batch, Android Manifest.

pub mod android;
pub mod ansible;
pub mod ci_pipeline;
pub mod cloudformation;
pub mod cmake;
pub mod docker;
pub mod graphql;
pub mod kubernetes;
pub mod make;
pub mod markdown;
pub mod nix;
pub mod openapi;
pub mod prisma;
pub mod profiles;
pub mod protobuf;
pub mod rego;
pub mod script;
pub mod sql;
pub mod starlark;
pub mod terraform;
pub mod thrift;
mod uast_util;

pub use android::AndroidParser;
pub use ansible::AnsibleParser;
pub use ci_pipeline::CiPipelineParser;
pub use cloudformation::CloudFormationParser;
pub use cmake::CmakeParser;
pub use docker::DockerParser;
pub use graphql::GraphqlParser;
pub use kubernetes::KubernetesParser;
pub use make::MakeParser;
pub use markdown::MarkdownParser;
pub use nix::NixParser;
pub use openapi::OpenApiParser;
pub use prisma::PrismaParser;
pub use protobuf::ProtobufParser;
pub use rego::RegoParser;
pub use script::ScriptParser;
pub use sql::SqlParser;
pub use starlark::StarlarkParser;
pub use terraform::TerraformParser;
pub use thrift::ThriftParser;

use ce_parsers_shared::ParserRegistry;

/// Registers all infrastructure, schema, build, policy, CI/CD, API-spec, doc & script parsers into `registry`.
pub fn register_infra_parsers(registry: &mut ParserRegistry) {
    registry.register(TerraformParser);
    registry.register(ProtobufParser);
    registry.register(ThriftParser);
    registry.register(GraphqlParser);
    registry.register(PrismaParser);
    registry.register(NixParser);
    registry.register(CmakeParser);
    registry.register(MakeParser);
    registry.register(StarlarkParser);
    registry.register(RegoParser);
    registry.register(SqlParser);
    registry.register(ScriptParser);
    registry.register(AndroidParser);
    // Order matters for YAML path matchers: specific CI / OpenAPI / Ansible / Docker / K8s before broad CFN YAML matcher
    registry.register(CiPipelineParser);
    registry.register(OpenApiParser);
    registry.register(AnsibleParser);
    registry.register(DockerParser);
    registry.register(KubernetesParser);
    registry.register(CloudFormationParser);
    registry.register(MarkdownParser);
}

/// Registers the canonical workspace-scan infrastructure parsers matching C# `BuiltInParserAssemblyLoader`:
/// Terraform/HCL, SQL, Shell/PowerShell/Batch scripts, Android Manifest, and standalone OpenAPI specs.
pub fn register_workspace_infra_parsers(registry: &mut ParserRegistry) {
    registry.register(TerraformParser);
    registry.register(SqlParser);
    registry.register(ScriptParser);
    registry.register(AndroidParser);
    registry.register(OpenApiParser);
}

#[cfg(test)]
mod infra_tests;
