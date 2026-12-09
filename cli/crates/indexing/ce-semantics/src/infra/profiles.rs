//! Shared semantic profiles for `common` + `infra` languages (`ce-semantics/src/infra/profiles.rs`).

use crate::LanguageSemanticProfile;

/// Generic tier-2 code/IDL/policy semantic profile.
pub static INFRA_TIER2_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    ..LanguageSemanticProfile::EMPTY
};
