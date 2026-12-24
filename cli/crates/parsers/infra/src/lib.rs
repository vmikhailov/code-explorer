//! Pure UAST infrastructure, DevOps, policy, and contract parsers
//! (`docs/architecture/parser-architecture.md`).
//!
//! Enforces the **Single-Output Law** at compile time:
//! - Depends ONLY on `ce-uast`, `ce-parser-sdk`, `ce-parser-common`, and private syntax frontends.
//! - Zero dependency on `ce-ontology`, `ce-semantics`, `ce-indexing`, or any platform crate.
//! - Zero disk I/O (`std::fs`) anywhere inside `src/`.

pub mod ansible;
pub mod bazel;
pub mod ci_pipeline;
pub mod cloudformation;
pub mod cue;
pub mod dbt;
pub mod docker;
pub mod helm_tpl;
pub mod jsonnet;
pub mod kubernetes;
pub mod nix;
pub mod openapi;
pub mod pulumi;
pub mod rego;
pub mod reverse_proxy;
pub mod serverless;
pub mod starlark;
pub mod systemd;
pub mod terraform;
pub(crate) mod uast_util;

use ce_parser_sdk::{ParserId, ParserRegistry, PlatformPlugin};

/// Canonical list of all shared infrastructure/contract parser IDs owned by `ce-parser-infra`.
pub const FILE_PARSER_IDS: &[ParserId] = &[
    docker::ID,
    helm_tpl::ID,
    jsonnet::ID,
    kubernetes::ID,
    terraform::ID,
    cloudformation::ID,
    cue::ID,
    ansible::ID,
    ci_pipeline::ID,
    openapi::ID,
    nix::ID,
    pulumi::ID,
    rego::ID,
    reverse_proxy::ID,
    serverless::ID,
    starlark::ID,
    systemd::ID,
];

/// Infrastructure & contract plugin registering Tier-2 shared parsers.
#[derive(Debug, Default, Clone, Copy)]
pub struct InfraPlatform;

impl PlatformPlugin for InfraPlatform {
    fn name(&self) -> &'static str {
        "infra"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_project_parser(terraform::TerraformProjectParser);
        registry.register_project_parser(dbt::DbtProjectParser);
        registry.register_project_parser(bazel::BazelProjectParser);
        registry.register_project_parser(pulumi::PulumiProjectParser);
        registry.register_project_parser(serverless::ServerlessProjectParser);
        registry.register_shared_file_parser(docker::DockerParser);
        registry.register_shared_file_parser(helm_tpl::HelmTemplateParser);
        registry.register_shared_file_parser(jsonnet::JsonnetParser);
        registry.register_shared_file_parser(kubernetes::KubernetesParser);
        registry.register_shared_file_parser(terraform::TerraformParser);
        registry.register_shared_file_parser(cloudformation::CloudFormationParser);
        registry.register_shared_file_parser(cue::CueParser);
        registry.register_shared_file_parser(ansible::AnsibleParser);
        registry.register_shared_file_parser(ci_pipeline::CiPipelineParser);
        registry.register_shared_file_parser(openapi::OpenApiParser);
        registry.register_shared_file_parser(nix::NixParser);
        registry.register_shared_file_parser(pulumi::PulumiParser);
        registry.register_shared_file_parser(rego::RegoParser);
        registry.register_shared_file_parser(reverse_proxy::ReverseProxyParser);
        registry.register_shared_file_parser(serverless::ServerlessParser);
        registry.register_shared_file_parser(starlark::StarlarkParser);
        registry.register_shared_file_parser(systemd::SystemdParser);
    }
}
