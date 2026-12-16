use ce_ontology::{NodeKind, RelationshipKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A graph node extracted by a language parser or manifest scanner.
///
/// Uses `Vec<(String, Value)>` for properties so empty property bags perform 0 heap allocations
/// and small property bags remain cache-local and deterministic in insertion order.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractedNode {
    pub id: String,
    pub kind: NodeKind,
    pub name: String,
    pub path: Option<String>,
    pub file_path: Option<String>,
    pub properties: Vec<(String, Value)>,
}

impl ExtractedNode {
    /// Creates a new node with empty path/file_path and empty properties.
    #[inline]
    pub fn new(id: impl Into<String>, kind: NodeKind, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            kind,
            name: name.into(),
            path: None,
            file_path: None,
            properties: Vec::new(),
        }
    }

    #[inline]
    pub fn with_path(mut self, path: impl Into<String>) -> Self {
        self.path = Some(path.into());
        self
    }

    #[inline]
    pub fn with_file_path(mut self, file_path: impl Into<String>) -> Self {
        self.file_path = Some(file_path.into());
        self
    }

    /// Appends or replaces a property key/value pair.
    pub fn with_prop(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.set_prop(key, value);
        self
    }

    /// Sets a property in place (updates existing key if present, otherwise pushes).
    pub fn set_prop(&mut self, key: impl Into<String>, value: impl Into<Value>) {
        let key = key.into();
        let value = value.into();
        if let Some((_, existing)) = self.properties.iter_mut().find(|(k, _)| *k == key) {
            *existing = value;
        } else {
            self.properties.push((key, value));
        }
    }

    /// Sets standard 1-based `start_line`, `end_line`, and `line_count` properties.
    #[inline]
    pub fn with_line_range(mut self, start_line: u32, end_line: u32) -> Self {
        self.set_prop("start_line", start_line);
        self.set_prop("end_line", end_line);
        let count = end_line.saturating_sub(start_line).saturating_add(1);
        self.set_prop("line_count", count);
        self
    }

    /// Sets the `language` property (e.g. `"csharp"`, `"typescript"`, `"rust"`).
    #[inline]
    pub fn with_language(mut self, language: impl Into<String>) -> Self {
        self.set_prop("language", language.into());
        self
    }

    /// Sets the qualified `symbol` property (indexed by `idx_nodes_kind_symbol` in `graph.db` v7).
    #[inline]
    pub fn with_symbol(mut self, symbol: impl Into<String>) -> Self {
        self.set_prop("symbol", symbol.into());
        self
    }

    /// Sets the `visibility` property (e.g. `"public"`, `"private"`, `"internal"`).
    #[inline]
    pub fn with_visibility(mut self, visibility: impl Into<String>) -> Self {
        self.set_prop("visibility", visibility.into());
        self
    }

    /// Sets the `cyclomatic_complexity` property.
    #[inline]
    pub fn with_complexity(mut self, complexity: u32) -> Self {
        self.set_prop("cyclomatic_complexity", complexity);
        self
    }

    /// Looks up a property value by key.
    #[inline]
    pub fn prop(&self, key: &str) -> Option<&Value> {
        self.properties.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    /// Converts properties into a `serde_json::Map<String, Value>`.
    pub fn properties_object(&self) -> serde_json::Map<String, Value> {
        let mut map = serde_json::Map::with_capacity(self.properties.len());
        for (k, v) in &self.properties {
            map.insert(k.clone(), v.clone());
        }
        map
    }

    /// Serializes properties to a JSON object string (`"{}"` when empty, 0 serde overhead).
    pub fn properties_json(&self) -> String {
        if self.properties.is_empty() {
            return "{}".to_owned();
        }
        let map = self.properties_object();
        serde_json::to_string(&Value::Object(map)).unwrap_or_else(|_| "{}".to_owned())
    }
}

/// A directed graph edge between two node IDs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractedEdge {
    pub from_id: String,
    pub to_id: String,
    pub kind: RelationshipKind,
    pub properties: Vec<(String, Value)>,
}

impl ExtractedEdge {
    #[inline]
    pub fn new(
        from_id: impl Into<String>,
        to_id: impl Into<String>,
        kind: RelationshipKind,
    ) -> Self {
        Self {
            from_id: from_id.into(),
            to_id: to_id.into(),
            kind,
            properties: Vec::new(),
        }
    }

    pub fn with_prop(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        let key = key.into();
        let value = value.into();
        if let Some((_, existing)) = self.properties.iter_mut().find(|(k, _)| *k == key) {
            *existing = value;
        } else {
            self.properties.push((key, value));
        }
        self
    }

    /// Serializes edge properties to a JSON object string (`"{}"` when empty).
    pub fn properties_json(&self) -> String {
        if self.properties.is_empty() {
            return "{}".to_owned();
        }
        let mut map = serde_json::Map::with_capacity(self.properties.len());
        for (k, v) in &self.properties {
            map.insert(k.clone(), v.clone());
        }
        serde_json::to_string(&Value::Object(map)).unwrap_or_else(|_| "{}".to_owned())
    }
}

/// A cross-file or intra-file symbol reference emitted by a parser for deferred resolution
/// in `ce-indexing` once all workspace files have been parsed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnresolvedRef {
    pub from_id: String,
    pub target_name: String,
    pub kind: RelationshipKind,
    pub qualifier: Option<String>,
    pub line: Option<u32>,
    pub properties: Vec<(String, Value)>,
}

impl UnresolvedRef {
    #[inline]
    pub fn new(
        from_id: impl Into<String>,
        target_name: impl Into<String>,
        kind: RelationshipKind,
    ) -> Self {
        Self {
            from_id: from_id.into(),
            target_name: target_name.into(),
            kind,
            qualifier: None,
            line: None,
            properties: Vec::new(),
        }
    }

    #[inline]
    pub fn with_qualifier(mut self, qualifier: impl Into<String>) -> Self {
        self.qualifier = Some(qualifier.into());
        self
    }

    #[inline]
    pub fn with_line(mut self, line: u32) -> Self {
        self.line = Some(line);
        self
    }

    pub fn with_prop(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.properties.push((key.into(), value.into()));
        self
    }
}

/// Semantic nature of a function parameter or call argument (ported from C# `ParameterNature`).
pub use ce_ontology::ParameterNature;

/// Parses a canonical [`ParameterNature`] label string (e.g. `"SqlQuery"`, `"TopicOrQueue"`).
#[inline]
pub fn parse_parameter_nature(label: &str) -> Option<ParameterNature> {
    serde_json::from_value(Value::String(label.trim().to_owned())).ok()
}

/// Lightweight Layer 3 function-parameter signal consumed by Layer 5 `SemanticArgumentPropagator`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FnParamSignal {
    pub fn_id: String,
    pub file_path: String,
    pub language: String,
    pub index: usize,
    pub name: String,
    pub data_type: String,
    pub line: u32,
    pub is_test: bool,
    pub nature: Option<ParameterNature>,
    pub sink_callee: Option<String>,
}

/// Lightweight Layer 3 outgoing call-argument signal consumed by Layer 5 `SemanticArgumentPropagator`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CallSliceSignal {
    pub caller_id: String,
    pub file_path: String,
    pub callee: String,
    pub method_name: String,
    pub arg_index: usize,
    pub raw_expr: String,
    pub referenced_param_index: Option<usize>,
    pub line: u32,
    pub col: u32,
    pub is_test: bool,
    pub nature: Option<ParameterNature>,
}

/// Output of parsing a single source file.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ParsedFile {
    pub file_path: String,
    pub language: String,
    pub nodes: Vec<ExtractedNode>,
    pub edges: Vec<ExtractedEdge>,
    pub unresolved_refs: Vec<UnresolvedRef>,
    /// File-scoped `(variable_or_param_name, raw_type_name)` bindings for receiver-typed call resolution.
    #[serde(default)]
    pub var_bindings: Vec<(String, String)>,
    /// Layer 3 function parameter signals for Layer 5 interprocedural `SemanticArgumentPropagator`.
    #[serde(default)]
    pub fn_params: Vec<FnParamSignal>,
    /// Layer 3 outgoing call-argument slices for Layer 5 interprocedural `SemanticArgumentPropagator`.
    #[serde(default)]
    pub call_slices: Vec<CallSliceSignal>,
    /// Fast `(line, arg_index) -> indices into call_slices` lookup avoiding $O(K^2)$ dedup scans.
    #[serde(skip, default)]
    pub(crate) call_slice_by_line: rustc_hash::FxHashMap<(u32, usize), Vec<usize>>,
    #[serde(skip, default)]
    pub semantic_profile: &'static crate::param_catalog::LanguageSemanticProfile,
    pub warnings: Vec<String>,
}

impl ParsedFile {
    #[inline]
    pub fn new(file_path: impl Into<String>, language: impl Into<String>) -> Self {
        Self {
            file_path: file_path.into(),
            language: language.into(),
            nodes: Vec::new(),
            edges: Vec::new(),
            unresolved_refs: Vec::new(),
            var_bindings: Vec::new(),
            fn_params: Vec::new(),
            call_slices: Vec::new(),
            call_slice_by_line: rustc_hash::FxHashMap::default(),
            semantic_profile: &crate::param_catalog::LanguageSemanticProfile::EMPTY,
            warnings: Vec::new(),
        }
    }

    #[inline]
    pub fn with_semantic_profile(
        mut self,
        profile: &'static crate::param_catalog::LanguageSemanticProfile,
    ) -> Self {
        self.semantic_profile = profile;
        self
    }

    #[inline]
    pub fn add_node(&mut self, node: ExtractedNode) {
        self.nodes.push(node);
    }

    #[inline]
    pub fn add_edge(&mut self, edge: ExtractedEdge) {
        self.edges.push(edge);
    }

    #[inline]
    pub fn add_unresolved(&mut self, reference: UnresolvedRef) {
        self.unresolved_refs.push(reference);
    }

    #[inline]
    pub fn add_var_binding(&mut self, var_name: impl Into<String>, raw_type: impl Into<String>) {
        self.var_bindings.push((var_name.into(), raw_type.into()));
    }

    /// Records a Layer 3 outgoing call-argument slice for Layer 5 `SemanticArgumentPropagator`,
    /// resolving direct sink nature via [`crate::resolve_parameter_nature`] and linking any
    /// referenced caller parameter in `self.fn_params`.
    #[allow(clippy::too_many_arguments)]
    pub fn record_call_slice(
        &mut self,
        caller_id: &str,
        callee: &str,
        method_name: &str,
        arg_index: u32,
        raw_expr: &str,
        line: u32,
        col: u32,
        is_test: bool,
    ) {
        if is_test || arg_index >= 6 {
            return;
        }
        let expr = raw_expr.trim();
        if expr.is_empty() {
            return;
        }
        let direct_nature = self
            .semantic_profile
            .resolve_parameter_nature(callee, arg_index)
            .or_else(|| {
                self.semantic_profile
                    .resolve_parameter_nature(method_name, arg_index)
            });
        let max_len = if direct_nature.is_some() { 16_384 } else { 256 };
        if expr.len() > max_len {
            return;
        }

        // Match standalone identifier tokens inside `expr` (including `${param}`, excluding `param.prop`)
        // against the enclosing function's parameters.
        let mut referenced_param_index: Option<usize> = None;
        for p in self.fn_params.iter_mut().rev() {
            if p.fn_id != caller_id {
                break;
            }
            if !p.name.is_empty() && contains_standalone_ident(expr, &p.name) {
                if referenced_param_index.is_none() {
                    referenced_param_index = Some(p.index);
                }
                if let Some(nat) = direct_nature
                    && p.nature.is_none()
                {
                    p.nature = Some(nat);
                    p.sink_callee = Some(callee.to_owned());
                }
            }
        }

        let root_ident = expr
            .trim_start_matches(['&', '*', '!'])
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .next()
            .unwrap_or("");

        if direct_nature.is_none() && referenced_param_index.is_none() {
            // Still record string-literal / identifier / dotted-constant args passed to user functions so
            // Layer 5 can color and constant-fold them once the callee's parameter is colored.
            let is_quoted = (expr.starts_with('"') && expr.ends_with('"'))
                || (expr.starts_with('\'') && expr.ends_with('\''))
                || (expr.starts_with('`') && expr.ends_with('`'));
            let is_ident_or_path = !root_ident.is_empty()
                && expr
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'$'));
            if !is_quoted && !is_ident_or_path {
                return;
            }
        }

        let slice_idx = self.call_slices.len();
        self.call_slices.push(CallSliceSignal {
            caller_id: caller_id.to_owned(),
            file_path: self.file_path.clone(),
            callee: callee.to_owned(),
            method_name: method_name.to_owned(),
            arg_index: arg_index as usize,
            raw_expr: expr.to_owned(),
            referenced_param_index,
            line,
            col,
            is_test,
            nature: direct_nature,
        });
        self.call_slice_by_line
            .entry((line, arg_index as usize))
            .or_default()
            .push(slice_idx);
    }

    #[inline]
    pub fn add_warning(&mut self, warning: impl Into<String>) {
        self.warnings.push(warning.into());
    }

    /// Merges another `ParsedFile`'s extracted items into `self`.
    pub fn merge(&mut self, mut other: ParsedFile) {
        self.nodes.append(&mut other.nodes);
        self.edges.append(&mut other.edges);
        self.unresolved_refs.append(&mut other.unresolved_refs);
        self.var_bindings.append(&mut other.var_bindings);
        self.fn_params.append(&mut other.fn_params);
        let base = self.call_slices.len();
        for (offset, slice) in other.call_slices.iter().enumerate() {
            self.call_slice_by_line
                .entry((slice.line, slice.arg_index))
                .or_default()
                .push(base + offset);
        }
        self.call_slices.append(&mut other.call_slices);
        self.warnings.append(&mut other.warnings);
    }
}

fn contains_standalone_ident(expr: &str, target: &str) -> bool {
    let bytes = expr.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if !(bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
            i += 1;
        }
        if start > 0 && bytes[start - 1] == b'.' {
            continue;
        }
        let next_idx = if i < bytes.len() && bytes[i] == b'?' { i + 1 } else { i };
        if next_idx < bytes.len() && (bytes[next_idx] == b'.' || bytes[next_idx] == b'(') {
            continue;
        }
        if &expr[start..i] == target {
            return true;
        }
    }
    false
}
