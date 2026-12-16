//! Shared `common` + `infra` semantics bundle (`ce-semantics/src/infra/` — zero `tree-sitter`).
//!
//! Covers all 16 shared schema, script, build, cloud, policy, and contract parsers:
//! - Common (`ce-parser-common`): `proto`, `graphql`, `thrift`, `prisma`, `shell`, `make`
//! - Infra (`ce-parser-infra`): `docker`, `kubernetes`, `terraform`, `cloudformation`,
//!   `ansible`, `ci_pipeline`, `openapi`, `nix`, `rego`, `starlark`

pub mod common_hooks;
pub mod infra_hooks;
pub mod profiles;
pub mod terraform;

use ce_parser_sdk::ParserId;
use ce_uast::{NodeId, UastArena};

use crate::{
    LanguageSemanticProfile, LanguageSemantics, PlatformSemantics, SemanticFileContext,
    SemanticsRegistry, UastExtractOutput,
};

/// Registers all 16 `common` + `infra` [`LanguageSemantics`] implementations into
/// [`SemanticsRegistry`].
#[derive(Debug, Default, Clone, Copy)]
pub struct InfraSemantics;

impl PlatformSemantics for InfraSemantics {
    fn name(&self) -> &'static str {
        "infra"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        // Common shared parsers
        registry.register(ProtoSemantics);
        registry.register(GraphqlSemantics);
        registry.register(ThriftSemantics);
        registry.register(AvroSemantics);
        registry.register(WsdlSemantics);
        registry.register(CypherSemantics);
        registry.register(KqlSemantics);
        registry.register(HttpFileSemantics);
        registry.register(GherkinSemantics);
        registry.register(PrismaSemantics);
        registry.register(ShellSemantics);
        registry.register(MakeSemantics);

        // Infra parsers
        registry.register(DockerSemantics);
        registry.register(HelmTemplateSemantics);
        registry.register(JsonnetSemantics);
        registry.register(KubernetesSemantics);
        registry.register(TerraformSemantics);
        registry.register(CloudFormationSemantics);
        registry.register(AnsibleSemantics);
        registry.register(CiPipelineSemantics);
        registry.register(OpenApiSemantics);
        registry.register(NixSemantics);
        registry.register(PulumiSemantics);
        registry.register(RegoSemantics);
        registry.register(ReverseProxySemantics);
        registry.register(ServerlessSemantics);
        registry.register(StarlarkSemantics);
        registry.register(SystemdSemantics);
    }
}

macro_rules! impl_infra_semantics {
    ($struct_name:ident, $id:expr, $profile:expr, $hook:path) => {
        impl_infra_semantics!($struct_name, $id, $profile, $hook, true);
    };
    ($struct_name:ident, $id:expr, $profile:expr, $hook:path, $requires_live:expr) => {
        #[derive(Debug, Default, Clone, Copy)]
        pub struct $struct_name;

        impl LanguageSemantics for $struct_name {
            #[inline]
            fn parser_id(&self) -> ParserId {
                ParserId($id)
            }

            #[inline]
            fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
                $profile
            }

            #[inline]
            fn requires_live_uast(&self) -> bool {
                $requires_live
            }

            fn apply_uast_semantics<'a>(
                &self,
                arena: &UastArena,
                root: NodeId,
                ctx: &SemanticFileContext<'a>,
                out: &mut UastExtractOutput<'a>,
            ) {
                $hook(arena, root, ctx, out);
            }
        }
    };
}

// Common shared parsers
impl_infra_semantics!(
    ProtoSemantics,
    "proto",
    &profiles::INFRA_TIER2_PROFILE,
    common_hooks::apply_proto_uast_semantics
);
impl_infra_semantics!(
    GraphqlSemantics,
    "graphql",
    &profiles::INFRA_TIER2_PROFILE,
    common_hooks::apply_graphql_uast_semantics
);
impl_infra_semantics!(
    ThriftSemantics,
    "thrift",
    &profiles::INFRA_TIER2_PROFILE,
    common_hooks::apply_thrift_uast_semantics
);
impl_infra_semantics!(
    AvroSemantics,
    "avro",
    &profiles::INFRA_TIER2_PROFILE,
    common_hooks::apply_avro_uast_semantics
);
impl_infra_semantics!(
    PrismaSemantics,
    "prisma",
    &profiles::INFRA_TIER2_PROFILE,
    common_hooks::apply_prisma_uast_semantics
);
impl_infra_semantics!(
    ShellSemantics,
    "shell",
    &profiles::INFRA_TIER2_PROFILE,
    common_hooks::apply_shell_uast_semantics
);
impl_infra_semantics!(
    MakeSemantics,
    "make",
    &profiles::INFRA_TIER2_PROFILE,
    common_hooks::apply_make_uast_semantics
);

// Infra parsers
impl_infra_semantics!(
    DockerSemantics,
    "docker",
    &LanguageSemanticProfile::EMPTY,
    infra_hooks::apply_docker_uast_semantics
);
impl_infra_semantics!(
    KubernetesSemantics,
    "kubernetes",
    &LanguageSemanticProfile::EMPTY,
    infra_hooks::apply_kubernetes_uast_semantics
);
impl_infra_semantics!(
    TerraformSemantics,
    "terraform",
    &LanguageSemanticProfile::EMPTY,
    terraform::apply_terraform_uast_semantics
);
impl_infra_semantics!(
    CloudFormationSemantics,
    "cloudformation",
    &profiles::INFRA_TIER2_PROFILE,
    infra_hooks::apply_cloudformation_uast_semantics
);
impl_infra_semantics!(
    AnsibleSemantics,
    "ansible",
    &profiles::INFRA_TIER2_PROFILE,
    infra_hooks::apply_ansible_uast_semantics
);
impl_infra_semantics!(
    CiPipelineSemantics,
    "ci_pipeline",
    &LanguageSemanticProfile::EMPTY,
    infra_hooks::apply_ci_pipeline_uast_semantics
);
impl_infra_semantics!(
    OpenApiSemantics,
    "openapi",
    &LanguageSemanticProfile::EMPTY,
    infra_hooks::apply_openapi_uast_semantics
);
impl_infra_semantics!(
    NixSemantics,
    "nix",
    &profiles::INFRA_TIER2_PROFILE,
    infra_hooks::apply_nix_uast_semantics
);
impl_infra_semantics!(
    PulumiSemantics,
    "pulumi",
    &LanguageSemanticProfile::EMPTY,
    infra_hooks::apply_pulumi_uast_semantics
);
impl_infra_semantics!(
    RegoSemantics,
    "rego",
    &profiles::INFRA_TIER2_PROFILE,
    infra_hooks::apply_rego_uast_semantics
);
impl_infra_semantics!(
    ReverseProxySemantics,
    "reverse_proxy",
    &LanguageSemanticProfile::EMPTY,
    infra_hooks::apply_reverse_proxy_uast_semantics
);
impl_infra_semantics!(
    ServerlessSemantics,
    "serverless",
    &LanguageSemanticProfile::EMPTY,
    infra_hooks::apply_serverless_uast_semantics
);
impl_infra_semantics!(
    StarlarkSemantics,
    "starlark",
    &profiles::INFRA_TIER2_PROFILE,
    infra_hooks::apply_starlark_uast_semantics
);
impl_infra_semantics!(
    WsdlSemantics,
    "wsdl",
    &profiles::INFRA_TIER2_PROFILE,
    common_hooks::apply_wsdl_uast_semantics
);
impl_infra_semantics!(
    CypherSemantics,
    "cypher",
    &profiles::INFRA_TIER2_PROFILE,
    common_hooks::apply_cypher_uast_semantics
);
impl_infra_semantics!(
    KqlSemantics,
    "kql",
    &profiles::INFRA_TIER2_PROFILE,
    common_hooks::apply_kql_uast_semantics
);
impl_infra_semantics!(
    HttpFileSemantics,
    "http_file",
    &profiles::INFRA_TIER2_PROFILE,
    common_hooks::apply_http_file_uast_semantics
);
impl_infra_semantics!(
    GherkinSemantics,
    "gherkin",
    &profiles::INFRA_TIER2_PROFILE,
    common_hooks::apply_gherkin_uast_semantics,
    false
);
impl_infra_semantics!(
    SystemdSemantics,
    "systemd",
    &LanguageSemanticProfile::EMPTY,
    infra_hooks::apply_systemd_uast_semantics
);
impl_infra_semantics!(
    HelmTemplateSemantics,
    "helm_tpl",
    &LanguageSemanticProfile::EMPTY,
    infra_hooks::apply_helm_tpl_uast_semantics,
    false
);
impl_infra_semantics!(
    JsonnetSemantics,
    "jsonnet",
    &profiles::INFRA_TIER2_PROFILE,
    infra_hooks::apply_jsonnet_uast_semantics,
    false
);
