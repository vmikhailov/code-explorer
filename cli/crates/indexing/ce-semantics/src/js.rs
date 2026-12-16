//! JavaScript / TypeScript / SFC platform semantics bundle (`ce-semantics/src/js/` — zero `tree-sitter`).

pub mod configs;
pub mod hooks;
pub mod libraries;
pub mod profiles;

use ce_ontology::CallLiteralRole;
use ce_parser_sdk::ParserId;
use ce_uast::enricher::ScopeAnalysisProfile;
use ce_uast::{NodeId, UastArena};

use crate::{
    ExtensionRegistry, LanguageSemanticProfile, LanguageSemantics, PlatformSemantics,
    SemanticFileContext, SemanticsRegistry, UastExtractOutput, classify_call_literal_role_generic,
};

pub use libraries::ts_extension_registry;

/// Registers all JS/TS/SFC language semantics (`typescript`, `sfc`) into [`SemanticsRegistry`].
#[derive(Debug, Default, Clone, Copy)]
pub struct JsSemantics;

impl PlatformSemantics for JsSemantics {
    fn name(&self) -> &'static str {
        "js"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        registry.register(TypeScriptSemantics);
        registry.register(SfcSemantics);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct TypeScriptSemantics;

impl LanguageSemantics for TypeScriptSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("typescript")
    }

    fn scope_profile(&self) -> ScopeAnalysisProfile<'static> {
        profiles::TS_SCOPE_PROFILE
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &profiles::TYPESCRIPT_SEMANTIC_PROFILE
    }

    fn extension_registry(&self) -> Option<&'static ExtensionRegistry> {
        Some(libraries::ts_extension_registry())
    }

    fn requires_live_uast(&self) -> bool {
        true
    }

    fn classify_call_literal_role(
        &self,
        callee: &str,
        value: &str,
        is_numeric: bool,
    ) -> CallLiteralRole {
        classify_js_call_literal_role(callee, value, is_numeric)
    }

    fn apply_uast_semantics<'a>(
        &self,
        arena: &UastArena,
        root: NodeId,
        ctx: &SemanticFileContext<'a>,
        out: &mut UastExtractOutput<'a>,
    ) {
        hooks::apply_ts_uast_semantics(arena, root, ctx, out);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SfcSemantics;

impl LanguageSemantics for SfcSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("sfc")
    }

    fn scope_profile(&self) -> ScopeAnalysisProfile<'static> {
        profiles::TS_SCOPE_PROFILE
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &profiles::TYPESCRIPT_SEMANTIC_PROFILE
    }

    fn extension_registry(&self) -> Option<&'static ExtensionRegistry> {
        Some(libraries::ts_extension_registry())
    }

    fn requires_live_uast(&self) -> bool {
        true
    }

    fn classify_call_literal_role(
        &self,
        callee: &str,
        value: &str,
        is_numeric: bool,
    ) -> CallLiteralRole {
        classify_js_call_literal_role(callee, value, is_numeric)
    }

    fn apply_uast_semantics<'a>(
        &self,
        arena: &UastArena,
        root: NodeId,
        ctx: &SemanticFileContext<'a>,
        out: &mut UastExtractOutput<'a>,
    ) {
        hooks::apply_sfc_uast_semantics(arena, root, ctx, out);
    }
}

fn classify_js_call_literal_role(callee: &str, value: &str, is_numeric: bool) -> CallLiteralRole {
    let lower = callee.to_ascii_lowercase();
    let trimmed_cal = lower.trim_start_matches('@');
    let short = trimmed_cal.rsplit(['.', ':', '/']).next().unwrap_or(trimmed_cal);

    if short == "verbose"
        || trimmed_cal.contains("logger.")
        || trimmed_cal.contains("console.")
    {
        return CallLiteralRole::Logging;
    }
    if matches!(short, "getorthrow" | "getconfig")
        || trimmed_cal.starts_with("config.")
        || trimmed_cal.starts_with("process.env")
    {
        return CallLiteralRole::Config;
    }
    if matches!(short, "createquerybuilder" | "createselectquerybuilder")
        || trimmed_cal.contains("querybuilder")
    {
        return CallLiteralRole::QueryBuilder;
    }
    if matches!(
        short,
        "param" | "query" | "body" | "headers" | "header" | "hostparam"
    ) {
        return CallLiteralRole::ParamBinding;
    }
    if matches!(
        short,
        "controller" | "jsoncontroller" | "post" | "put" | "delete" | "patch" | "head" | "options" | "all"
    ) || callee.trim_start_matches('@') == "Get"
    {
        return CallLiteralRole::Routing;
    }
    if trimmed_cal.contains("form")
        && matches!(
            short,
            "get" | "getrawvalue" | "patchvalue" | "setvalue" | "controls"
        )
        || (callee == "get"
            && !value.starts_with('/')
            && !value.starts_with(':')
            && !value.starts_with("http://")
            && !value.starts_with("https://"))
    {
        return CallLiteralRole::FormAccess;
    }
    if trimmed_cal.contains("localstorage")
        || trimmed_cal.contains("sessionstorage")
        || matches!(short, "getitem" | "setitem" | "removeitem")
    {
        return CallLiteralRole::Storage;
    }
    if trimmed_cal.starts_with("window.")
        || trimmed_cal.starts_with("document.")
        || trimmed_cal.starts_with("navigator.")
        || (short == "open"
            && (value.starts_with("http://") || value.starts_with("https://")))
    {
        return CallLiteralRole::WebAPI;
    }
    if short.ends_with("testid")
        || short.starts_with("getbytestid")
        || short.starts_with("findbytestid")
        || short.starts_with("querybytestid")
    {
        return CallLiteralRole::TestIdentifier;
    }
    if matches!(short, "signal" | "computed")
        || (trimmed_cal.contains("signal") && matches!(short, "set" | "update" | "mutate"))
    {
        return CallLiteralRole::State;
    }
    classify_call_literal_role_generic(callee, value, is_numeric)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn js_call_literal_role_covers_framework_and_ui_categories() {
        assert_eq!(
            classify_js_call_literal_role("@Controller", "campaigns", false),
            CallLiteralRole::Routing
        );
        assert_eq!(
            classify_js_call_literal_role("@Get", ":id", false),
            CallLiteralRole::Routing
        );
        assert_eq!(
            classify_js_call_literal_role("@Param", "id", false),
            CallLiteralRole::ParamBinding
        );
        assert_eq!(
            classify_js_call_literal_role("console.log", "fetching", false),
            CallLiteralRole::Logging
        );
        assert_eq!(
            classify_js_call_literal_role("getOrThrow", "DATABASE_URL", false),
            CallLiteralRole::Config
        );
        assert_eq!(
            classify_js_call_literal_role("createQueryBuilder", "c", false),
            CallLiteralRole::QueryBuilder
        );
        assert_eq!(
            classify_js_call_literal_role("this.form.get", "email", false),
            CallLiteralRole::FormAccess
        );
        assert_eq!(
            classify_js_call_literal_role("getItem", "auth_token", false),
            CallLiteralRole::Storage
        );
        assert_eq!(
            classify_js_call_literal_role("window.open", "https://example.com/help", false),
            CallLiteralRole::WebAPI
        );
        assert_eq!(
            classify_js_call_literal_role("menuTestId", "navbar_menu_id", false),
            CallLiteralRole::TestIdentifier
        );
        assert_eq!(
            classify_js_call_literal_role("signal", "default_state", false),
            CallLiteralRole::State
        );
        assert_eq!(
            classify_js_call_literal_role("processOrder", "HARDCODED_BUSINESS_STATUS", false),
            CallLiteralRole::Business
        );
    }
}
