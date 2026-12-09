//! Pure-UAST, strictly-typed bridge connecting all 21 `ce-semantics` platform bundles
//! into `ce-indexer-v2`'s [`SemanticsRegistry`] with zero `serde_json::Value` properties.

use std::sync::{Arc, LazyLock};

use ce_ontology::{
    BrokerKind, CacheEngineKind, CallLiteralRole, DatabaseEngineKind, EndpointProtocol,
    EndpointVerb,
};
use ce_parser_sdk::ParserId;
use ce_semantics::{
    abap::AbapSemantics, apple::AppleSemantics, beam::BeamSemantics, cobol::CobolSemantics,
    coldfusion::ColdfusionSemantics, cpp::CppSemantics, dart::DartSemantics,
    dotnet::DotnetSemantics, go::GoSemantics, haskell::HaskellSemantics, infra::InfraSemantics,
    js::JsSemantics, jvm::JvmSemantics, lua::LuaSemantics, ocaml::OcamlSemantics,
    perl::PerlSemantics, php::PhpSemantics, python::PythonSemantics, ruby::RubySemantics,
    rust::RustSemantics, zig::ZigSemantics, DecoratorAction,
    LanguageSemantics as CeLanguageSemantics, SemanticsRegistry as CeSemanticsRegistry,
};
use ce_uast::enricher::ScopeAnalysisProfile;

use crate::semantics::{
    CallSemanticAction, CallSemanticRule, DecoratorEndpointRule, ExtensionRuleSet,
    LanguageSemanticProfile, LanguageSemantics, SemanticsRegistry,
};

/// Compiled once per process so repeated scans in long-running `ce mcp` / `ce serve`
/// processes never leak profile allocations or recompile all 21 platform bundles.
static ALL_PLATFORM_ADAPTERS: LazyLock<Vec<Arc<dyn LanguageSemantics>>> = LazyLock::new(|| {
    let mut ce_reg = CeSemanticsRegistry::new();
    ce_reg
        .register_platform(&AbapSemantics)
        .register_platform(&AppleSemantics)
        .register_platform(&BeamSemantics)
        .register_platform(&CobolSemantics)
        .register_platform(&ColdfusionSemantics)
        .register_platform(&CppSemantics)
        .register_platform(&DartSemantics)
        .register_platform(&DotnetSemantics)
        .register_platform(&GoSemantics)
        .register_platform(&HaskellSemantics)
        .register_platform(&InfraSemantics)
        .register_platform(&JsSemantics)
        .register_platform(&JvmSemantics)
        .register_platform(&LuaSemantics)
        .register_platform(&OcamlSemantics)
        .register_platform(&PerlSemantics)
        .register_platform(&PhpSemantics)
        .register_platform(&PythonSemantics)
        .register_platform(&RubySemantics)
        .register_platform(&RustSemantics)
        .register_platform(&ZigSemantics);

    ce_reg
        .entries()
        .map(|(_id, sem)| Arc::new(CeSemanticsAdapter::new(Arc::clone(sem))) as Arc<dyn LanguageSemantics>)
        .collect()
});

/// Registers all 21 `ce-semantics` platform bundles into a v2 [`SemanticsRegistry`].
pub fn register_all_platforms(target: &mut SemanticsRegistry) {
    for adapter in ALL_PLATFORM_ADAPTERS.iter() {
        target.register_shared(Arc::clone(adapter));
    }
}

struct CeSemanticsAdapter {
    inner: Arc<dyn CeLanguageSemantics>,
    profile: &'static LanguageSemanticProfile,
    rules: Option<ExtensionRuleSet>,
}

impl CeSemanticsAdapter {
    fn new(inner: Arc<dyn CeLanguageSemantics>) -> Self {
        let ce_prof = inner.semantic_profile();
        let ext_reg = inner.extension_registry();

        let mut sql_sink_methods: Vec<&'static str> =
            LanguageSemanticProfile::EMPTY.sql_sink_methods.to_vec();
        let mut http_client_methods: Vec<&'static str> =
            LanguageSemanticProfile::EMPTY.http_client_methods.to_vec();
        let mut entity_set_wrappers: Vec<&'static str> =
            LanguageSemanticProfile::EMPTY.entity_set_wrappers.to_vec();

        if let Some(reg) = ext_reg {
            for ext in reg.extensions() {
                for r in ext.sql_sink_rules {
                    for &m in r.methods {
                        if !sql_sink_methods.contains(&m) {
                            sql_sink_methods.push(m);
                        }
                    }
                }
                for r in ext.outbound_http_rules {
                    for &m in r.methods {
                        if !http_client_methods.contains(&m) {
                            http_client_methods.push(m);
                        }
                    }
                }
                for r in ext.entity_set_rules {
                    for &w in r.wrapper_types {
                        if !entity_set_wrappers.contains(&w) {
                            entity_set_wrappers.push(w);
                        }
                    }
                }
            }
        }

        let mut cache_read = Vec::new();
        cache_read.extend_from_slice(ce_prof.cache_read_through_methods);
        cache_read.extend_from_slice(ce_prof.cache_read_methods);
        if cache_read.is_empty() {
            cache_read.extend_from_slice(LanguageSemanticProfile::EMPTY.cache_read_methods);
        }

        let cache_write = if ce_prof.cache_write_methods.is_empty() {
            LanguageSemanticProfile::EMPTY.cache_write_methods
        } else {
            ce_prof.cache_write_methods
        };
        let cache_inv = if ce_prof.cache_invalidate_methods.is_empty() {
            LanguageSemanticProfile::EMPTY.cache_invalidate_methods
        } else {
            ce_prof.cache_invalidate_methods
        };
        let test_anns = if ce_prof.test_annotations.is_empty() {
            LanguageSemanticProfile::EMPTY.test_annotations
        } else {
            ce_prof.test_annotations
        };
        let tx_methods = if ce_prof.explicit_tx_methods.is_empty() {
            LanguageSemanticProfile::EMPTY.transaction_methods
        } else {
            ce_prof.explicit_tx_methods
        };
        let auth_anns = if ce_prof.auth_annotations.is_empty() {
            LanguageSemanticProfile::EMPTY.auth_annotations
        } else {
            ce_prof.auth_annotations
        };

        let leaked_profile: &'static LanguageSemanticProfile =
            Box::leak(Box::new(LanguageSemanticProfile {
                test_annotations: test_anns,
                transaction_methods: tx_methods,
                transaction_annotations: LanguageSemanticProfile::EMPTY.transaction_annotations,
                cache_read_methods: Box::leak(cache_read.into_boxed_slice()),
                cache_write_methods: cache_write,
                cache_invalidate_methods: cache_inv,
                auth_annotations: auth_anns,
                job_annotations: LanguageSemanticProfile::EMPTY.job_annotations,
                cqrs_publish_methods: LanguageSemanticProfile::EMPTY.cqrs_publish_methods,
                cqrs_handler_bases: LanguageSemanticProfile::EMPTY.cqrs_handler_bases,
                db_context_bases: LanguageSemanticProfile::EMPTY.db_context_bases,
                entity_set_wrappers: Box::leak(entity_set_wrappers.into_boxed_slice()),
                sql_sink_methods: Box::leak(sql_sink_methods.into_boxed_slice()),
                http_client_methods: Box::leak(http_client_methods.into_boxed_slice()),
                route_mount_methods: LanguageSemanticProfile::EMPTY.route_mount_methods,
                global_prefix_methods: LanguageSemanticProfile::EMPTY.global_prefix_methods,
            }));

        let rules = ext_reg.map(compile_extension_rules);
        Self {
            inner,
            profile: leaked_profile,
            rules,
        }
    }
}

impl LanguageSemantics for CeSemanticsAdapter {
    fn parser_id(&self) -> ParserId {
        self.inner.parser_id()
    }

    fn scope_profile(&self) -> ScopeAnalysisProfile<'static> {
        self.inner.scope_profile()
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        self.profile
    }

    fn extension_rules(&self) -> Option<&ExtensionRuleSet> {
        self.rules.as_ref()
    }

    fn classify_call_literal_role(
        &self,
        callee: &str,
        value: &str,
        is_numeric: bool,
    ) -> CallLiteralRole {
        self.inner
            .classify_call_literal_role(callee, value, is_numeric)
    }
}

fn compile_extension_rules(reg: &ce_semantics::ExtensionRegistry) -> ExtensionRuleSet {
    let mut out = ExtensionRuleSet::default();

    for ext in reg.extensions() {
        let req_pkgs: &'static [&'static str] = if ext.is_built_in {
            &[]
        } else {
            ext.supported_patterns
        };

        for r in ext.data_store_rules {
            if let Some(cache_eng) = CacheEngineKind::from_label(r.db_engine) {
                for &m in r.methods {
                    out.call_rules.push(CallSemanticRule {
                        required_packages: req_pkgs,
                        receiver_hints: r.receiver_hints,
                        method: m,
                        action: CallSemanticAction::CacheEngine { engine: cache_eng },
                    });
                }
            } else if let Some(db_eng) = DatabaseEngineKind::from_label(r.db_engine) {
                for &m in r.methods {
                    out.call_rules.push(CallSemanticRule {
                        required_packages: req_pkgs,
                        receiver_hints: r.receiver_hints,
                        method: m,
                        action: CallSemanticAction::DatabaseEngine { engine: db_eng },
                    });
                }
            }
        }

        for r in ext.messaging_rules {
            let broker = if r.broker.trim().is_empty() {
                None
            } else {
                Some(BrokerKind::from_label(r.broker).unwrap_or(BrokerKind::Generic))
            };
            for &m in r.publish_methods {
                out.call_rules.push(CallSemanticRule {
                    required_packages: req_pkgs,
                    receiver_hints: r.receiver_hints,
                    method: m,
                    action: CallSemanticAction::PublishTopic {
                        broker,
                        channel_arg: r.topic_arg_index,
                    },
                });
            }
            for &m in r.subscribe_methods {
                out.call_rules.push(CallSemanticRule {
                    required_packages: req_pkgs,
                    receiver_hints: r.receiver_hints,
                    method: m,
                    action: CallSemanticAction::SubscribeTopic {
                        broker,
                        channel_arg: r.topic_arg_index,
                    },
                });
            }
        }

        for r in ext.outbound_http_rules {
            for &m in r.methods {
                out.call_rules.push(CallSemanticRule {
                    required_packages: req_pkgs,
                    receiver_hints: r.receiver_hints,
                    method: m,
                    action: CallSemanticAction::ExternalCall {
                        verb: infer_http_verb(m),
                        protocol: EndpointProtocol::Rest,
                        target_arg: r.url_arg_index,
                    },
                });
            }
        }

        for r in ext.http_route_rules {
            for &m in r.methods {
                out.call_rules.push(CallSemanticRule {
                    required_packages: req_pkgs,
                    receiver_hints: r.receiver_hints,
                    method: m,
                    action: CallSemanticAction::ExposeEndpoint {
                        verb: infer_http_verb(m).unwrap_or(EndpointVerb::Get),
                        protocol: EndpointProtocol::Rest,
                        route_arg: r.route_arg_index,
                        framework: ext.name,
                    },
                });
            }
        }

        for r in ext.decorator_rules {
            match r.action {
                DecoratorAction::ServerEndpoint {
                    http_method,
                    framework,
                    ..
                } => {
                    let verb = EndpointVerb::from_token_ci(http_method).unwrap_or(EndpointVerb::Get);
                    for &ann in r.names {
                        out.decorator_endpoints.push(DecoratorEndpointRule {
                            annotation: ann,
                            verb,
                            protocol: EndpointProtocol::Rest,
                            framework,
                        });
                    }
                }
                DecoratorAction::TypedEndpoint {
                    http_method,
                    protocol,
                    framework,
                    ..
                } => {
                    let verb = EndpointVerb::from_token_ci(http_method).unwrap_or(EndpointVerb::Get);
                    let proto = EndpointProtocol::from_label(protocol);
                    for &ann in r.names {
                        out.decorator_endpoints.push(DecoratorEndpointRule {
                            annotation: ann,
                            verb,
                            protocol: proto,
                            framework,
                        });
                    }
                }
                _ => {}
            }
        }
    }

    out
}

/// Infers an HTTP verb from identifier word tokens (splitting on `_`/`-`/`.` and camelCase
/// boundaries) so words like `model`, `target`, `output`, and `header` never false-match.
fn infer_http_verb(method: &str) -> Option<EndpointVerb> {
    let bytes = method.as_bytes();
    let mut start: Option<usize> = None;
    for i in 0..=bytes.len() {
        let split = if i == bytes.len() {
            true
        } else {
            let b = bytes[i];
            if !b.is_ascii_alphanumeric() {
                true
            } else if let Some(s) = start
                && i > s
            {
                let prev = bytes[i - 1];
                let next_lower = bytes.get(i + 1).is_some_and(u8::is_ascii_lowercase);
                (prev.is_ascii_lowercase() && b.is_ascii_uppercase())
                    || (prev.is_ascii_uppercase() && b.is_ascii_uppercase() && next_lower)
            } else {
                false
            }
        };
        if split {
            if let Some(s) = start {
                let tok = &method[s..i];
                if tok.eq_ignore_ascii_case("del") {
                    return Some(EndpointVerb::Delete);
                }
                if let Some(v) = EndpointVerb::from_token_ci(tok)
                    && matches!(
                        v,
                        EndpointVerb::Get
                            | EndpointVerb::Post
                            | EndpointVerb::Put
                            | EndpointVerb::Delete
                            | EndpointVerb::Patch
                            | EndpointVerb::Head
                            | EndpointVerb::Options
                    )
                {
                    return Some(v);
                }
            }
            start = if i < bytes.len() && bytes[i].is_ascii_alphanumeric() {
                Some(i)
            } else {
                None
            };
        } else if start.is_none() {
            start = Some(i);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infer_http_verb_respects_identifier_boundaries() {
        assert_eq!(infer_http_verb("MapGet"), Some(EndpointVerb::Get));
        assert_eq!(infer_http_verb("get_async"), Some(EndpointVerb::Get));
        assert_eq!(infer_http_verb("httpDelete"), Some(EndpointVerb::Delete));
        assert_eq!(infer_http_verb("HTTPPost"), Some(EndpointVerb::Post));
        assert_eq!(infer_http_verb("del"), Some(EndpointVerb::Delete));
        assert_eq!(infer_http_verb("sendPatch"), Some(EndpointVerb::Patch));
        assert_eq!(infer_http_verb("model"), None);
        assert_eq!(infer_http_verb("target"), None);
        assert_eq!(infer_http_verb("output"), None);
        assert_eq!(infer_http_verb("header"), None);
    }
}
