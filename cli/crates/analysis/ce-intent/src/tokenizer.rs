use rustc_hash::FxHashSet;

/// High-level developer intent inferred from a natural-language task prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IntentCategory {
    BugFix,
    Feature,
    Refactor,
    Security,
    Performance,
    Database,
    Api,
    Testing,
    Architecture,
    Infrastructure,
}

impl IntentCategory {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BugFix => "bug_fix",
            Self::Feature => "feature",
            Self::Refactor => "refactor",
            Self::Security => "security",
            Self::Performance => "performance",
            Self::Database => "database",
            Self::Api => "api",
            Self::Testing => "testing",
            Self::Architecture => "architecture",
            Self::Infrastructure => "infrastructure",
        }
    }
}

/// Extracted keywords, code identifiers, and inferred intent categories from a task prompt.
#[derive(Debug, Clone, Default)]
pub struct ParsedTaskQuery {
    /// Deduplicated, normalized lowercase search keywords ordered by specificity.
    pub keywords: Vec<String>,
    /// Explicit code-like identifiers found in the prompt (CamelCase, snake_case, dotted, backticked).
    pub exact_identifiers: Vec<String>,
    /// Inferred high-level intent categories.
    pub intents: Vec<IntentCategory>,
    /// True if the prompt explicitly asks about tests or test coverage.
    pub mentions_tests: bool,
}

/// Parses a natural-language task prompt into keywords, explicit identifiers, and intents.
pub fn parse_task_query(task: &str) -> ParsedTaskQuery {
    let mut exact_identifiers = Vec::new();
    let mut seen_exact: FxHashSet<String> = FxHashSet::default();
    let mut raw_tokens: Vec<String> = Vec::new();
    let mut seen_tokens: FxHashSet<String> = FxHashSet::default();
    let mut intents: Vec<IntentCategory> = Vec::new();
    let mut seen_intents: FxHashSet<IntentCategory> = FxHashSet::default();

    // 1. Extract backtick-quoted spans as high-priority exact identifiers.
    let bytes = task.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`'
            && let Some(rel_end) = task[i + 1..].find('`') {
                let inner = task[i + 1..i + 1 + rel_end].trim();
                if !inner.is_empty() && inner.len() <= 120 && !inner.contains(' ') {
                    let key = inner.to_ascii_lowercase();
                    if seen_exact.insert(key) {
                        exact_identifiers.push(inner.to_string());
                    }
                }
                i = i + 1 + rel_end + 1;
                continue;
            }
        i += 1;
    }

    // 2. Scan whitespace/punctuation-delimited words for identifiers, intents, and sub-tokens.
    for word in task.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                ',' | ';'
                    | '('
                    | ')'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | '"'
                    | '\''
                    | '`'
                    | '?'
                    | '!'
                    | '<'
                    | '>'
                    | '='
                    | '+'
                    | '*'
                    | '|'
                    | '&'
            )
    }) {
        let trimmed = word.trim_matches(|c: char| c == '.' || c == ':' || c == '/' || c == '\\' || c == '-');
        if trimmed.is_empty() {
            continue;
        }

        // Detect code-like identifiers: CamelCase, snake_case, dotted/scoped (`Foo.Bar`, `foo::bar`), or path-like.
        if is_code_identifier(trimmed) {
            let key = trimmed.to_ascii_lowercase();
            if seen_exact.insert(key) {
                exact_identifiers.push(trimmed.to_string());
            }
            // If dotted or double-colon scoped, also add the leaf symbol name.
            if let Some(leaf) = trimmed
                .rsplit(['.', ':', '/', '\\'])
                .next()
                .filter(|s| s.len() >= 3 && *s != trimmed)
            {
                let leaf_key = leaf.to_ascii_lowercase();
                if seen_exact.insert(leaf_key) {
                    exact_identifiers.push(leaf.to_string());
                }
            }
        }

        // Split into normalized lowercase sub-tokens (handling CamelCase, snake_case, kebab-case).
        for sub in split_identifier_tokens(trimmed) {
            classify_intent_token(&sub, &mut intents, &mut seen_intents);
            if !is_stop_word(&sub) && (sub.len() >= 3 || is_kept_short_token(&sub))
                && seen_tokens.insert(sub.clone()) {
                    raw_tokens.push(sub);
                }
        }
    }

    if raw_tokens.is_empty() && exact_identifiers.is_empty() {
        for raw in task.split_whitespace() {
            let clean = raw.trim_matches(|c: char| !c.is_alphanumeric() && c != '_');
            let lower = clean.to_ascii_lowercase();
            if lower.len() >= 2 && !is_stop_word(&lower) && seen_tokens.insert(lower.clone()) {
                raw_tokens.push(lower);
            }
        }
    }

    // Second-chance fallback: if every token in the query was a stop word (e.g. `"Add"`, `"Get"`, `"Create"`),
    // keep the cleaned tokens so symbol lookup still matches methods/types with those names.
    if raw_tokens.is_empty() && exact_identifiers.is_empty() {
        for raw in task.split_whitespace() {
            let clean = raw.trim_matches(|c: char| !c.is_alphanumeric() && c != '_');
            let lower = clean.to_ascii_lowercase();
            if lower.len() >= 2 && seen_tokens.insert(lower.clone()) {
                raw_tokens.push(lower);
                if seen_exact.insert(clean.to_ascii_lowercase()) {
                    exact_identifiers.push(clean.to_string());
                }
            }
        }
    }

    // Order keywords: longer/more specific tokens first, deterministic tie-break.
    raw_tokens.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    raw_tokens.truncate(16);
    exact_identifiers.truncate(12);

    let mentions_tests = seen_intents.contains(&IntentCategory::Testing);

    ParsedTaskQuery {
        keywords: raw_tokens,
        exact_identifiers,
        intents,
        mentions_tests,
    }
}

/// Splits a code identifier or path segment into lowercase sub-tokens
/// (e.g. `SqliteQueryRunner` -> `["sqlite", "query", "runner"]`,
/// `get_task_context` -> `["get", "task", "context"]`).
pub fn split_identifier_tokens(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let chars: Vec<char> = input.chars().collect();

    for (idx, &ch) in chars.iter().enumerate() {
        if !ch.is_alphanumeric() {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            continue;
        }

        let prev_is_lower = idx > 0 && chars[idx - 1].is_lowercase();
        let prev_is_upper = idx > 0 && chars[idx - 1].is_uppercase();
        let next_is_lower = idx + 1 < chars.len() && chars[idx + 1].is_lowercase();

        // Split on camelCase (`aB`) or acronym boundary (`HTMLParser` -> `HTML`, `Parser`).
        if ch.is_uppercase() && !current.is_empty() && (prev_is_lower || (prev_is_upper && next_is_lower)) {
            tokens.push(std::mem::take(&mut current));
        }

        current.push(ch.to_ascii_lowercase());
    }

    if !current.is_empty() {
        tokens.push(current);
    }

    tokens
}

/// Returns `true` if a word looks like an explicit code identifier rather than plain prose.
fn is_code_identifier(word: &str) -> bool {
    if word.len() < 3 {
        return false;
    }
    if word.contains('_') || word.contains("::") {
        return true;
    }
    if word.contains('.') && !word.ends_with('.') && word.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_') {
        return true;
    }
    // Check internal uppercase letter (CamelCase or PascalCase with at least one lowercase).
    let mut has_upper = false;
    let mut has_lower = false;
    let mut has_internal_upper = false;
    for (idx, ch) in word.chars().enumerate() {
        if ch.is_uppercase() {
            has_upper = true;
            if idx > 0 {
                has_internal_upper = true;
            }
        } else if ch.is_lowercase() {
            has_lower = true;
        }
    }
    has_upper && has_lower && has_internal_upper
}

fn classify_intent_token(
    token: &str,
    intents: &mut Vec<IntentCategory>,
    seen: &mut FxHashSet<IntentCategory>,
) {
    let cat = match token {
        "bug" | "fix" | "crash" | "error" | "exception" | "broken" | "failing" | "regression"
        | "stale" | "leak" | "panic" | "deadlock" => Some(IntentCategory::BugFix),
        "feature" | "implement" | "support" | "introduce" | "enable" => Some(IntentCategory::Feature),
        "refactor" | "cleanup" | "extract" | "rename" | "decouple" | "migrate" | "port" => {
            Some(IntentCategory::Refactor)
        }
        "auth" | "security" | "permission" | "token" | "jwt" | "oauth" | "rbac" | "policy"
        | "secret" | "injection" | "csrf" | "xss" => Some(IntentCategory::Security),
        "perf" | "performance" | "slow" | "latency" | "memory" | "alloc" | "cache" | "index"
        | "benchmark" | "optimize" => Some(IntentCategory::Performance),
        "sql" | "db" | "database" | "table" | "schema" | "migration" | "query" | "sqlite"
        | "postgres" | "entity" | "repository" | "lineage" => Some(IntentCategory::Database),
        "api" | "endpoint" | "route" | "controller" | "http" | "rest" | "grpc" | "graphql"
        | "webhook" | "mcp" | "handler" => Some(IntentCategory::Api),
        "test" | "tests" | "testing" | "unit" | "spec" | "assert" | "mock" | "coverage" => {
            Some(IntentCategory::Testing)
        }
        "architecture" | "boundary" | "layer" | "dependency" | "dependencies" | "module"
        | "domain" | "service" | "gate" | "invariant" => Some(IntentCategory::Architecture),
        "terraform" | "docker" | "k8s" | "kubernetes" | "helm" | "deploy" | "ci" | "pipeline"
        | "infra" | "cloud" | "aws" | "azure" | "gcp" => Some(IntentCategory::Infrastructure),
        _ => None,
    };

    if let Some(c) = cat
        && seen.insert(c) {
            intents.push(c);
        }
}

#[inline]
fn is_kept_short_token(token: &str) -> bool {
    matches!(
        token,
        "db" | "ui" | "io" | "id" | "ci" | "cd" | "go" | "js" | "ts" | "cs" | "py" | "rs" | "kt"
    )
}

#[inline]
fn is_stop_word(token: &str) -> bool {
    matches!(
        token,
        "the"
            | "and"
            | "for"
            | "with"
            | "from"
            | "that"
            | "this"
            | "these"
            | "those"
            | "into"
            | "onto"
            | "about"
            | "above"
            | "after"
            | "before"
            | "between"
            | "under"
            | "over"
            | "where"
            | "when"
            | "what"
            | "which"
            | "while"
            | "who"
            | "whom"
            | "how"
            | "why"
            | "all"
            | "any"
            | "some"
            | "each"
            | "every"
            | "both"
            | "more"
            | "most"
            | "other"
            | "such"
            | "only"
            | "own"
            | "same"
            | "than"
            | "too"
            | "very"
            | "can"
            | "will"
            | "just"
            | "should"
            | "could"
            | "would"
            | "must"
            | "may"
            | "might"
            | "need"
            | "needs"
            | "want"
            | "wants"
            | "please"
            | "make"
            | "ensure"
            | "check"
            | "look"
            | "find"
            | "get"
            | "set"
            | "use"
            | "using"
            | "used"
            | "add"
            | "update"
            | "change"
            | "modify"
            | "remove"
            | "delete"
            | "create"
            | "new"
            | "old"
            | "code"
            | "file"
            | "files"
            | "project"
            | "repo"
            | "repository"
            | "codebase"
            | "workspace"
            | "system"
            | "currently"
            | "instead"
            | "without"
            | "through"
            | "across"
            | "around"
            | "have"
            | "has"
            | "had"
            | "does"
            | "did"
            | "are"
            | "was"
            | "were"
            | "been"
            | "being"
            | "not"
            | "but"
            | "also"
    )
}
