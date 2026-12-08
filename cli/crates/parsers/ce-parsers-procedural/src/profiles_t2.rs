//! Per-language [`LanguageSemanticProfile`] definitions for procedural languages.

use ce_parsers_shared::LanguageSemanticProfile;

pub static GENERIC_CODE_TIER2_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    ..LanguageSemanticProfile::EMPTY
};
