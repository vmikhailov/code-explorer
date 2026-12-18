//! Zero-regex, bijectively reversible canonical route, topic, table, DSN, and RPC sub-parsers.
//!
//! Normalizes multi-framework syntax dialects into a single canonical grammar while strictly
//! preserving static segment names (`/users` and `/user` are never collapsed).

use rustc_hash::FxHashMap;

/// Semantic type of a route parameter slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RouteParamType {
    #[default]
    Any,
    Int,
    Float,
    Uuid,
    Bool,
    Date,
    String,
    WildcardPath,
}

impl RouteParamType {
    #[inline]
    pub const fn to_canonical_str(self) -> &'static str {
        match self {
            Self::Any => "any",
            Self::Int => "int",
            Self::Float => "float",
            Self::Uuid => "uuid",
            Self::Bool => "bool",
            Self::Date => "date",
            Self::String => "string",
            Self::WildcardPath => "path",
        }
    }

    pub fn parse(raw: &str) -> Self {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Self::Any;
        }
        let lower = trimmed.to_ascii_lowercase();
        let Some(canon) = crate::lexicon::canonical()
            .route_param_types
            .get(lower.as_str())
            .copied()
        else {
            return Self::Any;
        };
        const VARIANTS: [RouteParamType; 7] = [
            RouteParamType::Int,
            RouteParamType::Float,
            RouteParamType::Uuid,
            RouteParamType::Bool,
            RouteParamType::Date,
            RouteParamType::String,
            RouteParamType::WildcardPath,
        ];
        VARIANTS
            .into_iter()
            .find(|v| v.to_canonical_str() == canon)
            .unwrap_or(Self::Any)
    }
}

/// Structural classifier for unresolved template/placeholder/config-expression topic names.
/// Used across `ce-semantics` (`apply_messaging_rules`) and downstream crates (`TargetRefKind::TemplateExpr`).
pub fn is_unresolved_template_topic(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.contains(['{', '}']) {
        return true;
    }
    if (trimmed.starts_with('<') && trimmed.ends_with('>'))
        || (trimmed.len() > 2 && trimmed.starts_with('%') && trimmed.ends_with('%'))
    {
        return true;
    }
    if trimmed
        .as_bytes()
        .windows(2)
        .any(|w| (w[0] == b'$' && w[1] == b'(') || (w[0] == b'%' && matches!(w[1], b's' | b'd' | b'v' | b'q' | b'r' | b'i')))
    {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    crate::lexicon::canonical()
        .expr_prefixes
        .iter()
        .any(|p| lower.starts_with(p))
}

/// Source or target HTTP route syntax dialect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RouteDialect {
    #[default]
    Auto,
    Canonical,
    AspNet,
    ColonParam,
    FlaskAngle,
    NextBracket,
    OutboundClient,
}

/// Single parsed segment of a canonical HTTP route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanonicalRouteSegment {
    pub text: String,
    pub is_parameter: bool,
    pub param_type: RouteParamType,
    pub has_explicit_type: bool,
    pub is_literal: bool,
    pub is_wildcard: bool,
}

impl CanonicalRouteSegment {
    #[inline]
    pub fn static_seg(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_parameter: false,
            param_type: RouteParamType::Any,
            has_explicit_type: false,
            is_literal: false,
            is_wildcard: false,
        }
    }

    #[inline]
    pub fn parameter(
        name: impl Into<String>,
        param_type: RouteParamType,
        has_explicit_type: bool,
        is_literal: bool,
        is_wildcard: bool,
    ) -> Self {
        Self {
            text: name.into(),
            is_parameter: true,
            param_type,
            has_explicit_type,
            is_literal,
            is_wildcard: is_wildcard || param_type == RouteParamType::WildcardPath,
        }
    }
}

/// Parsed canonical HTTP route with structural and typed shapes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanonicalRoute {
    pub raw_route: String,
    pub canonical_template: String,
    pub canonical_shape: String,
    pub typed_shape: String,
    pub segments: Vec<CanonicalRouteSegment>,
    pub has_leading_slash: bool,
    pub has_trailing_slash: bool,
    pub query_string: Option<String>,
}

/// Zero-regex, bijectively reversible canonical HTTP route parser and formatter.
pub struct RouteCanonicalParser;

impl RouteCanonicalParser {
    pub fn may_have_named_parameters(raw_route: &str) -> bool {
        raw_route
            .bytes()
            .any(|b| matches!(b, b'{' | b':' | b'<' | b'['))
    }

    pub fn parse(
        raw_route: &str,
        dialect: RouteDialect,
        handler_param_types: Option<&FxHashMap<String, RouteParamType>>,
    ) -> CanonicalRoute {
        if raw_route.is_empty() {
            return CanonicalRoute {
                raw_route: String::new(),
                canonical_template: "/".to_owned(),
                canonical_shape: "/".to_owned(),
                typed_shape: "/".to_owned(),
                segments: Vec::new(),
                has_leading_slash: true,
                has_trailing_slash: false,
                query_string: None,
            };
        }

        let mut span = raw_route.trim();
        if span.is_empty() {
            return CanonicalRoute {
                raw_route: raw_route.to_owned(),
                canonical_template: "/".to_owned(),
                canonical_shape: "/".to_owned(),
                typed_shape: "/".to_owned(),
                segments: Vec::new(),
                has_leading_slash: true,
                has_trailing_slash: false,
                query_string: None,
            };
        }

        let mut query_string = None;
        if let Some(q_idx) = span.find('?') {
            query_string = Some(span[q_idx + 1..].to_owned());
            span = &span[..q_idx];
        }

        if span.is_empty() || span == "/" {
            return CanonicalRoute {
                raw_route: raw_route.to_owned(),
                canonical_template: "/".to_owned(),
                canonical_shape: "/".to_owned(),
                typed_shape: "/".to_owned(),
                segments: Vec::new(),
                has_leading_slash: true,
                has_trailing_slash: false,
                query_string,
            };
        }

        let has_leading_slash = span.starts_with('/');
        let has_trailing_slash = span.len() > 1 && span.ends_with('/');
        let trimmed = span.trim_matches('/');

        let mut segments = Vec::with_capacity(8);
        for seg in trimmed.split('/') {
            if !seg.is_empty() {
                segments.push(parse_route_segment(seg, dialect, handler_param_types));
            }
        }

        let canonical_template =
            build_canonical_string(&segments, has_leading_slash, has_trailing_slash, 0);
        let canonical_shape =
            build_canonical_string(&segments, has_leading_slash, has_trailing_slash, 1);
        let typed_shape =
            build_canonical_string(&segments, has_leading_slash, has_trailing_slash, 2);

        CanonicalRoute {
            raw_route: raw_route.to_owned(),
            canonical_template,
            canonical_shape,
            typed_shape,
            segments,
            has_leading_slash,
            has_trailing_slash,
            query_string,
        }
    }

    pub fn to_canonical(
        raw_route: &str,
        dialect: RouteDialect,
        handler_param_types: Option<&FxHashMap<String, RouteParamType>>,
    ) -> String {
        Self::parse(raw_route, dialect, handler_param_types).canonical_template
    }

    pub fn to_canonical_shape(raw_route: &str, dialect: RouteDialect) -> String {
        Self::parse(raw_route, dialect, None).canonical_shape
    }

    pub fn from_canonical(canonical_route: &str, target_dialect: RouteDialect) -> String {
        let parsed = Self::parse(canonical_route, RouteDialect::Canonical, None);
        Self::format(&parsed, target_dialect)
    }

    pub fn format(route: &CanonicalRoute, target_dialect: RouteDialect) -> String {
        if route.segments.is_empty() {
            return append_query("/", route.query_string.as_deref());
        }

        let mut out = String::with_capacity(route.canonical_template.len() + 8);
        if route.has_leading_slash {
            out.push('/');
        }
        for (i, seg) in route.segments.iter().enumerate() {
            if i > 0 {
                out.push('/');
            }
            if !seg.is_parameter {
                out.push_str(&seg.text);
            } else {
                format_parameter_segment(&mut out, seg, target_dialect);
            }
        }
        if route.has_trailing_slash {
            out.push('/');
        }
        append_query(&out, route.query_string.as_deref())
    }

    #[inline]
    pub fn are_types_compatible(caller_type: RouteParamType, endpoint_type: RouteParamType) -> bool {
        if caller_type == RouteParamType::Any || endpoint_type == RouteParamType::Any {
            return true;
        }
        if caller_type == RouteParamType::WildcardPath
            || endpoint_type == RouteParamType::WildcardPath
        {
            return true;
        }
        if caller_type == endpoint_type {
            return true;
        }
        if endpoint_type == RouteParamType::String {
            return true;
        }
        if endpoint_type == RouteParamType::Float && caller_type == RouteParamType::Int {
            return true;
        }
        false
    }

    pub fn are_routes_type_compatible(
        caller_route: &CanonicalRoute,
        endpoint_route: &CanonicalRoute,
    ) -> bool {
        let min_len = caller_route.segments.len().min(endpoint_route.segments.len());
        for i in 0..min_len {
            let caller_seg = &caller_route.segments[i];
            let ep_seg = &endpoint_route.segments[i];
            if caller_seg.is_wildcard || ep_seg.is_wildcard {
                return true;
            }
            if caller_seg.is_parameter
                && ep_seg.is_parameter
                && !Self::are_types_compatible(caller_seg.param_type, ep_seg.param_type)
            {
                return false;
            }
        }
        true
    }

    pub fn map_language_type_to_route_param_type(
        raw_type_text: &str,
        decorator_or_pipe_text: Option<&str>,
    ) -> RouteParamType {
        if let Some(pipe) = decorator_or_pipe_text {
            const PIPE_TYPES: &[(&str, RouteParamType)] = &[
                ("parseuuidpipe", RouteParamType::Uuid),
                ("parseintpipe", RouteParamType::Int),
                ("parsefloatpipe", RouteParamType::Float),
                ("parseboolpipe", RouteParamType::Bool),
            ];
            let low = pipe.to_ascii_lowercase();
            if let Some(&(_, ty)) = PIPE_TYPES.iter().find(|&&(pat, _)| low.contains(pat)) {
                return ty;
            }
        }

        let mut span = raw_type_text.trim();
        if span.is_empty() {
            return RouteParamType::Any;
        }
        if let Some(open) = span.rfind('<')
            && let Some(close_rel) = span[open + 1..].find('>')
        {
            span = span[open + 1..open + 1 + close_rel].trim();
        }
        if span.len() > 1 && span.ends_with('?') {
            span = span[..span.len() - 1].trim();
        }
        if let Some(dot) = span.rfind('.')
            && dot + 1 < span.len()
        {
            span = &span[dot + 1..];
        }
        if let Some(colon) = span.rfind(':')
            && colon + 1 < span.len()
        {
            span = &span[colon + 1..];
        }
        RouteParamType::parse(span)
    }

    /// Scores an outbound route call against a server endpoint template using canonical segments
    /// and strict parameter type compatibility (`0.0` on structural or type mismatch).
    pub fn score_endpoint_match(
        call_route: &str,
        call_method: Option<&str>,
        endpoint_template: &str,
        endpoint_method: Option<&str>,
    ) -> f64 {
        let parsed_call = Self::parse(call_route, RouteDialect::OutboundClient, None);
        let parsed_ep = Self::parse(endpoint_template, RouteDialect::Auto, None);
        Self::score_parsed_endpoint_match(&parsed_call, call_method, &parsed_ep, endpoint_method)
    }

    pub fn score_parsed_endpoint_match(
        parsed_call: &CanonicalRoute,
        call_method: Option<&str>,
        parsed_ep: &CanonicalRoute,
        endpoint_method: Option<&str>,
    ) -> f64 {
        if parsed_call.segments.is_empty() || parsed_ep.segments.is_empty() {
            return 0.0;
        }
        let has_wildcard = parsed_ep.segments.iter().any(|s| s.is_wildcard)
            || parsed_call.segments.iter().any(|s| s.is_wildcard);
        if !has_wildcard && parsed_call.segments.len() != parsed_ep.segments.len() {
            return 0.0;
        }
        if !Self::are_routes_type_compatible(parsed_call, parsed_ep) {
            return 0.0;
        }

        let mut matched = 0usize;
        let min_len = parsed_call.segments.len().min(parsed_ep.segments.len());
        for i in 0..min_len {
            let cs = &parsed_call.segments[i];
            let es = &parsed_ep.segments[i];
            if cs.is_parameter || es.is_parameter {
                if !Self::are_types_compatible(cs.param_type, es.param_type) {
                    return 0.0;
                }
                matched += 1;
            } else if cs.text.eq_ignore_ascii_case(&es.text) {
                matched += 1;
            } else {
                return 0.0;
            }
        }

        let denom = parsed_call.segments.len() + parsed_ep.segments.len() - matched;
        if denom == 0 {
            return 0.0;
        }
        let mut score = (matched as f64 / denom as f64) * 80.0;
        if parsed_call.canonical_shape == parsed_ep.canonical_shape {
            score = 80.0;
        }
        if let (Some(cm), Some(em)) = (call_method, endpoint_method)
            && !cm.is_empty()
            && !em.is_empty()
        {
            if cm.eq_ignore_ascii_case(em) {
                score += 20.0;
            } else {
                score -= 20.0;
            }
        }
        score.max(0.0)
    }

    /// Checks whether an outbound canonical route and endpoint canonical route match in shape and types.
    pub fn is_canonical_route_match(
        caller_route: &CanonicalRoute,
        endpoint_route: &CanonicalRoute,
    ) -> bool {
        caller_route.canonical_shape == endpoint_route.canonical_shape
            && Self::are_routes_type_compatible(caller_route, endpoint_route)
    }

    /// Pairs aligned parameter slots `(caller_slot_name, endpoint_slot_name)` across matched routes
    /// for cross-service `Parameter -[:FLOWS_TO]-> Parameter` propagation.
    pub fn align_parameter_slots(
        caller_route: &CanonicalRoute,
        endpoint_route: &CanonicalRoute,
    ) -> Vec<(String, String)> {
        if !Self::is_canonical_route_match(caller_route, endpoint_route) {
            return Vec::new();
        }
        let mut pairs = Vec::new();
        for (cs, es) in caller_route.segments.iter().zip(endpoint_route.segments.iter()) {
            if cs.is_parameter
                && es.is_parameter
                && !cs.is_literal
                && !cs.text.is_empty()
                && !es.text.is_empty()
            {
                pairs.push((cs.text.clone(), es.text.clone()));
            }
        }
        pairs
    }
}

fn parse_route_segment(
    seg: &str,
    dialect: RouteDialect,
    handler_param_types: Option<&FxHashMap<String, RouteParamType>>,
) -> CanonicalRouteSegment {
    // 1. JS / Template interpolation: ${id} or ${id:type}
    if seg.len() >= 4 && seg.starts_with("${") && seg.ends_with('}') {
        return parse_brace_body(&seg[2..seg.len() - 1], handler_param_types);
    }

    // 2. Brace syntax: {id}, {id:guid}, {*slug}, {**slug}, {*slug:path}, {=42:int}
    if seg.len() >= 2 && seg.starts_with('{') && seg.ends_with('}') {
        let inner = &seg[1..seg.len() - 1];
        if inner.is_empty() {
            return CanonicalRouteSegment::parameter("", RouteParamType::Any, false, false, false);
        }
        return parse_brace_body(inner, handler_param_types);
    }

    // 3. Flask / Werkzeug angle syntax: <id>, <int:id>, <path:subpath>
    if seg.len() >= 3 && seg.starts_with('<') && seg.ends_with('>') {
        let inner = &seg[1..seg.len() - 1];
        if let Some(colon_idx) = inner.find(':')
            && colon_idx > 0
        {
            let type_str = &inner[..colon_idx];
            let param_name = &inner[colon_idx + 1..];
            let parsed_type = RouteParamType::parse(type_str);
            let is_wild = parsed_type == RouteParamType::WildcardPath;
            return CanonicalRouteSegment::parameter(
                param_name,
                parsed_type,
                true,
                false,
                is_wild,
            );
        }
        return enrich_with_handler_type(inner, RouteParamType::Any, false, handler_param_types);
    }

    // 4. Next.js / SvelteKit bracket syntax: [id], [...slug], [[...slug]], [id:int]
    if seg.len() >= 3 && seg.starts_with('[') && seg.ends_with(']') {
        let inner = &seg[1..seg.len() - 1];
        if inner.starts_with("[...") && inner.ends_with(']') && inner.len() > 5 {
            let catch_all = &inner[4..inner.len() - 1];
            return CanonicalRouteSegment::parameter(
                catch_all,
                RouteParamType::WildcardPath,
                true,
                false,
                true,
            );
        }
        if let Some(catch_all) = inner.strip_prefix("...")
            && !catch_all.is_empty()
        {
            return CanonicalRouteSegment::parameter(
                catch_all,
                RouteParamType::WildcardPath,
                true,
                false,
                true,
            );
        }
        if let Some(colon_idx) = inner.find(':')
            && colon_idx > 0
        {
            let param_name = &inner[..colon_idx];
            let parsed_type = RouteParamType::parse(&inner[colon_idx + 1..]);
            return CanonicalRouteSegment::parameter(param_name, parsed_type, true, false, false);
        }
        return enrich_with_handler_type(inner, RouteParamType::Any, false, handler_param_types);
    }

    // 5. Express / NestJS / Gin colon syntax: :id, :id(int), :id([0-9]+)
    if seg.len() >= 2
        && let Some(body) = seg.strip_prefix(':')
    {
        if let Some(paren_open) = body.find('(')
            && paren_open > 0
            && body.ends_with(')')
        {
            let param_name = &body[..paren_open];
            let constraint = &body[paren_open + 1..body.len() - 1];
            let parsed_type = if constraint == "[0-9]+" || constraint == r"\d+" {
                RouteParamType::Int
            } else {
                RouteParamType::parse(constraint)
            };
            return CanonicalRouteSegment::parameter(
                param_name,
                parsed_type,
                parsed_type != RouteParamType::Any,
                false,
                false,
            );
        }
        return enrich_with_handler_type(body, RouteParamType::Any, false, handler_param_types);
    }

    // 6. Wildcard segment: * or *filepath
    if let Some(rest) = seg.strip_prefix('*') {
        if rest.is_empty() {
            return CanonicalRouteSegment::parameter("*", RouteParamType::Any, false, false, false);
        }
        return CanonicalRouteSegment::parameter(
            rest,
            RouteParamType::WildcardPath,
            true,
            false,
            true,
        );
    }

    // 7. Printf/Sprintf format specifier: %d, %s, %v, %f
    if seg.len() == 2 && seg.starts_with('%') {
        let spec = seg.as_bytes()[1].to_ascii_lowercase();
        return match spec {
            b'd' | b'i' | b'u' => {
                CanonicalRouteSegment::parameter(seg, RouteParamType::Int, true, false, false)
            }
            b'f' | b'g' => {
                CanonicalRouteSegment::parameter(seg, RouteParamType::Float, true, false, false)
            }
            b's' | b'v' => {
                CanonicalRouteSegment::parameter(seg, RouteParamType::Any, false, false, false)
            }
            _ => CanonicalRouteSegment::static_seg(seg),
        };
    }

    // 8. OutboundClient literal classification
    if dialect == RouteDialect::OutboundClient
        && let Some(lit_type) = try_classify_outbound_literal(seg)
    {
        return CanonicalRouteSegment::parameter(seg, lit_type, true, true, false);
    }

    // 9. Static segment — preserved verbatim
    CanonicalRouteSegment::static_seg(seg)
}

fn parse_brace_body(
    inner: &str,
    handler_param_types: Option<&FxHashMap<String, RouteParamType>>,
) -> CanonicalRouteSegment {
    if let Some(rest) = inner.strip_prefix('=')
        && !rest.is_empty()
    {
        if let Some(colon_idx) = rest.rfind(':')
            && colon_idx > 0
        {
            let lit_text = &rest[..colon_idx];
            let lit_type = RouteParamType::parse(&rest[colon_idx + 1..]);
            return CanonicalRouteSegment::parameter(lit_text, lit_type, true, true, false);
        }
        return CanonicalRouteSegment::parameter(rest, RouteParamType::Any, false, true, false);
    }

    if let Some(mut rest) = inner.strip_prefix('*') {
        if let Some(r2) = rest.strip_prefix('*') {
            rest = r2;
        }
        let wild_name = match rest.find(':') {
            Some(c) if c > 0 => &rest[..c],
            _ => rest,
        };
        let name = if wild_name.is_empty() { "*" } else { wild_name };
        return CanonicalRouteSegment::parameter(
            name,
            RouteParamType::WildcardPath,
            true,
            false,
            true,
        );
    }

    if let Some(c_idx) = inner.find(':')
        && c_idx > 0
    {
        let param_name = &inner[..c_idx];
        let parsed_type = RouteParamType::parse(&inner[c_idx + 1..]);
        let is_wild = parsed_type == RouteParamType::WildcardPath;
        return CanonicalRouteSegment::parameter(
            param_name,
            parsed_type,
            parsed_type != RouteParamType::Any,
            false,
            is_wild,
        );
    }

    enrich_with_handler_type(inner, RouteParamType::Any, false, handler_param_types)
}

fn enrich_with_handler_type(
    param_name: &str,
    default_type: RouteParamType,
    has_explicit_type: bool,
    handler_param_types: Option<&FxHashMap<String, RouteParamType>>,
) -> CanonicalRouteSegment {
    if !has_explicit_type
        && let Some(map) = handler_param_types
        && let Some(&enriched) = map
            .get(param_name)
            .or_else(|| {
                map.iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(param_name))
                    .map(|(_, v)| v)
            })
            .filter(|&&t| t != RouteParamType::Any)
    {
        let is_wild = enriched == RouteParamType::WildcardPath;
        return CanonicalRouteSegment::parameter(param_name, enriched, true, false, is_wild);
    }
    CanonicalRouteSegment::parameter(param_name, default_type, has_explicit_type, false, false)
}

fn build_canonical_string(
    segments: &[CanonicalRouteSegment],
    has_leading_slash: bool,
    has_trailing_slash: bool,
    mode: u8,
) -> String {
    if segments.is_empty() {
        return "/".to_owned();
    }
    let mut out = String::with_capacity(segments.len() * 12);
    if has_leading_slash {
        out.push('/');
    }
    for (i, seg) in segments.iter().enumerate() {
        if i > 0 {
            out.push('/');
        }
        if !seg.is_parameter {
            out.push_str(&seg.text);
            continue;
        }
        match mode {
            1 => {
                out.push_str(if seg.is_wildcard { "{*}" } else { "{}" });
            }
            2 => {
                if seg.is_wildcard {
                    out.push_str("{*:path}");
                } else if seg.param_type != RouteParamType::Any {
                    out.push('{');
                    out.push(':');
                    out.push_str(seg.param_type.to_canonical_str());
                    out.push('}');
                } else {
                    out.push_str("{}");
                }
            }
            _ => format_parameter_segment(&mut out, seg, RouteDialect::Canonical),
        }
    }
    if has_trailing_slash {
        out.push('/');
    }
    out
}

fn format_parameter_segment(
    out: &mut String,
    seg: &CanonicalRouteSegment,
    target_dialect: RouteDialect,
) {
    let has_type = seg.has_explicit_type && seg.param_type != RouteParamType::Any;
    match target_dialect {
        RouteDialect::ColonParam => {
            if seg.is_wildcard {
                out.push('*');
                out.push_str(&seg.text);
            } else if has_type {
                out.push(':');
                out.push_str(&seg.text);
                out.push('(');
                out.push_str(seg.param_type.to_canonical_str());
                out.push(')');
            } else {
                out.push(':');
                out.push_str(&seg.text);
            }
        }
        RouteDialect::FlaskAngle => {
            if seg.is_wildcard {
                out.push_str("<path:");
                out.push_str(&seg.text);
                out.push('>');
            } else if has_type {
                out.push('<');
                out.push_str(seg.param_type.to_canonical_str());
                out.push(':');
                out.push_str(&seg.text);
                out.push('>');
            } else {
                out.push('<');
                out.push_str(&seg.text);
                out.push('>');
            }
        }
        RouteDialect::NextBracket => {
            if seg.is_wildcard {
                out.push_str("[...");
                out.push_str(&seg.text);
                out.push(']');
            } else if has_type {
                out.push('[');
                out.push_str(&seg.text);
                out.push(':');
                out.push_str(seg.param_type.to_canonical_str());
                out.push(']');
            } else {
                out.push('[');
                out.push_str(&seg.text);
                out.push(']');
            }
        }
        RouteDialect::AspNet => {
            if seg.is_wildcard {
                out.push_str("{*");
                out.push_str(&seg.text);
                out.push('}');
            } else if has_type {
                out.push('{');
                out.push_str(&seg.text);
                out.push(':');
                out.push_str(map_to_aspnet_constraint(seg.param_type));
                out.push('}');
            } else {
                out.push('{');
                out.push_str(&seg.text);
                out.push('}');
            }
        }
        RouteDialect::OutboundClient => {
            if seg.is_literal || seg.text == "*" {
                out.push_str(&seg.text);
            } else if has_type {
                out.push_str("${");
                out.push_str(&seg.text);
                out.push(':');
                out.push_str(seg.param_type.to_canonical_str());
                out.push('}');
            } else {
                out.push_str("${");
                out.push_str(&seg.text);
                out.push('}');
            }
        }
        RouteDialect::Canonical | RouteDialect::Auto => {
            if seg.is_wildcard {
                out.push_str("{*");
                out.push_str(&seg.text);
                out.push_str(":path}");
            } else if seg.is_literal {
                out.push_str("{=");
                out.push_str(&seg.text);
                out.push(':');
                out.push_str(seg.param_type.to_canonical_str());
                out.push('}');
            } else if has_type {
                out.push('{');
                out.push_str(&seg.text);
                out.push(':');
                out.push_str(seg.param_type.to_canonical_str());
                out.push('}');
            } else {
                out.push('{');
                out.push_str(&seg.text);
                out.push('}');
            }
        }
    }
}

#[inline]
const fn map_to_aspnet_constraint(param_type: RouteParamType) -> &'static str {
    match param_type {
        RouteParamType::Uuid => "guid",
        RouteParamType::Date => "datetime",
        RouteParamType::String => "alpha",
        _ => param_type.to_canonical_str(),
    }
}

fn try_classify_outbound_literal(s: &str) -> Option<RouteParamType> {
    if is_uuid_literal(s) {
        return Some(RouteParamType::Uuid);
    }
    if is_iso_date_literal(s) {
        return Some(RouteParamType::Date);
    }
    if is_integer_literal(s) {
        return Some(RouteParamType::Int);
    }
    if is_float_literal(s) {
        return Some(RouteParamType::Float);
    }
    if s.eq_ignore_ascii_case("true") || s.eq_ignore_ascii_case("false") {
        return Some(RouteParamType::Bool);
    }
    None
}

fn is_integer_literal(s: &str) -> bool {
    if s.is_empty() || s.len() > 20 {
        return false;
    }
    let digits = s.strip_prefix('-').unwrap_or(s);
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

fn is_float_literal(s: &str) -> bool {
    if s.len() < 3 || s.len() > 24 {
        return false;
    }
    let body = s.strip_prefix('-').unwrap_or(s);
    if body.len() < 3 {
        return false;
    }
    let Some((left, right)) = body.split_once('.') else {
        return false;
    };
    !left.is_empty()
        && !right.is_empty()
        && left.bytes().all(|b| b.is_ascii_digit())
        && right.bytes().all(|b| b.is_ascii_digit())
}

fn is_uuid_literal(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 36 {
        return false;
    }
    if b[8] != b'-' || b[13] != b'-' || b[18] != b'-' || b[23] != b'-' {
        return false;
    }
    b.iter()
        .enumerate()
        .all(|(i, ch)| matches!(i, 8 | 13 | 18 | 23) || ch.is_ascii_hexdigit())
}

fn is_iso_date_literal(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 {
        return false;
    }
    if b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    b.iter()
        .enumerate()
        .all(|(i, ch)| matches!(i, 4 | 7) || ch.is_ascii_digit())
}

fn append_query(path: &str, query: Option<&str>) -> String {
    match query {
        Some(q) if !q.is_empty() => format!("{path}?{q}"),
        _ => path.to_owned(),
    }
}

// ===========================================================================
// Topic Canonical Parser
// ===========================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TopicDialect {
    #[default]
    Auto,
    Canonical,
    Plain,
    GcpPubSubTopic,
    GcpPubSubSubscription,
    AwsArn,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanonicalTopic {
    pub raw_topic: String,
    pub canonical_template: String,
    pub canonical_shape: String,
    pub topic_name: String,
    pub provider: Option<String>,
    pub project_or_region: Option<String>,
    pub account_id: Option<String>,
    pub service_kind: Option<String>,
}

pub struct TopicCanonicalParser;

fn parse_provider_topic_uri(raw_topic: &str, span: &str) -> Option<CanonicalTopic> {
    let body = span.strip_prefix("topic://")?;
    let (provider, rest) = body.split_once('/')?;
    if provider == "gcp" {
        let mut parts = rest.splitn(3, '/');
        if let (Some(proj), Some(kind), Some(tname)) = (parts.next(), parts.next(), parts.next()) {
            return Some(CanonicalTopic {
                raw_topic: raw_topic.to_owned(),
                canonical_template: span.to_owned(),
                canonical_shape: format!("topic:{tname}"),
                topic_name: tname.to_owned(),
                provider: Some("gcp".to_owned()),
                project_or_region: Some(proj.to_owned()),
                account_id: None,
                service_kind: Some(kind.to_owned()),
            });
        }
    } else if provider == "aws" {
        let mut parts = rest.splitn(4, '/');
        if let (Some(svc), Some(region), Some(acct), Some(tname)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        {
            return Some(CanonicalTopic {
                raw_topic: raw_topic.to_owned(),
                canonical_template: span.to_owned(),
                canonical_shape: format!("topic:{tname}"),
                topic_name: tname.to_owned(),
                provider: Some("aws".to_owned()),
                project_or_region: Some(region.to_owned()),
                account_id: Some(acct.to_owned()),
                service_kind: Some(svc.to_owned()),
            });
        }
    }
    None
}

fn parse_gcp_project_topic(raw_topic: &str, span: &str) -> Option<CanonicalTopic> {
    let prefix_match = span.len() > 9
        && span
            .as_bytes()
            .get(..9)
            .is_some_and(|b| b.eq_ignore_ascii_case(b"projects/"));
    if !prefix_match {
        return None;
    }
    let after = &span[9..];
    let mut parts = after.splitn(3, '/');
    let (Some(proj), Some(kind_raw), Some(tname)) = (parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    if proj.is_empty()
        || tname.is_empty()
        || (!kind_raw.eq_ignore_ascii_case("topics")
            && !kind_raw.eq_ignore_ascii_case("subscriptions"))
    {
        return None;
    }
    let kind = kind_raw.to_ascii_lowercase();
    Some(CanonicalTopic {
        raw_topic: raw_topic.to_owned(),
        canonical_template: format!("topic://gcp/{proj}/{kind}/{tname}"),
        canonical_shape: format!("topic:{tname}"),
        topic_name: tname.to_owned(),
        provider: Some("gcp".to_owned()),
        project_or_region: Some(proj.to_owned()),
        account_id: None,
        service_kind: Some(kind),
    })
}

fn parse_aws_arn_topic(raw_topic: &str, span: &str) -> Option<CanonicalTopic> {
    let prefix_match = span.len() > 8
        && span
            .as_bytes()
            .get(..8)
            .is_some_and(|b| b.eq_ignore_ascii_case(b"arn:aws:"));
    if !prefix_match {
        return None;
    }
    let after = &span[8..];
    let mut parts = after.splitn(4, ':');
    let (Some(svc_raw), Some(region), Some(acct), Some(tname)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    if svc_raw.is_empty() || region.is_empty() || acct.is_empty() {
        return None;
    }
    let svc = svc_raw.to_ascii_lowercase();
    Some(CanonicalTopic {
        raw_topic: raw_topic.to_owned(),
        canonical_template: format!("topic://aws/{svc}/{region}/{acct}/{tname}"),
        canonical_shape: format!("topic:{tname}"),
        topic_name: tname.to_owned(),
        provider: Some("aws".to_owned()),
        project_or_region: Some(region.to_owned()),
        account_id: Some(acct.to_owned()),
        service_kind: Some(svc),
    })
}

impl TopicCanonicalParser {
    pub fn parse(raw_topic: &str, _dialect: TopicDialect) -> CanonicalTopic {
        let span = raw_topic.trim();
        if span.is_empty() {
            return CanonicalTopic {
                raw_topic: raw_topic.to_owned(),
                canonical_template: "topic:".to_owned(),
                canonical_shape: "topic:".to_owned(),
                topic_name: String::new(),
                provider: None,
                project_or_region: None,
                account_id: None,
                service_kind: None,
            };
        }

        if let Some(parsed) = parse_provider_topic_uri(raw_topic, span) {
            return parsed;
        }

        if let Some(plain_name) = span.strip_prefix("topic:")
            && !span.starts_with("topic://")
        {
            let tpl = format!("topic:{plain_name}");
            return CanonicalTopic {
                raw_topic: raw_topic.to_owned(),
                canonical_template: tpl.clone(),
                canonical_shape: tpl,
                topic_name: plain_name.to_owned(),
                provider: None,
                project_or_region: None,
                account_id: None,
                service_kind: None,
            };
        }

        if let Some(parsed) = parse_gcp_project_topic(raw_topic, span)
            .or_else(|| parse_aws_arn_topic(raw_topic, span))
        {
            return parsed;
        }

        let tpl = format!("topic:{span}");
        CanonicalTopic {
            raw_topic: raw_topic.to_owned(),
            canonical_template: tpl.clone(),
            canonical_shape: tpl,
            topic_name: span.to_owned(),
            provider: None,
            project_or_region: None,
            account_id: None,
            service_kind: None,
        }
    }

    pub fn to_canonical(raw_topic: &str, dialect: TopicDialect) -> String {
        Self::parse(raw_topic, dialect).canonical_template
    }

    pub fn from_canonical(canonical_topic: &str, target_dialect: TopicDialect) -> String {
        let parsed = Self::parse(canonical_topic, TopicDialect::Canonical);
        Self::format(&parsed, target_dialect)
    }

    pub fn format(topic: &CanonicalTopic, target_dialect: TopicDialect) -> String {
        match target_dialect {
            TopicDialect::GcpPubSubTopic => format!(
                "projects/{}/topics/{}",
                topic.project_or_region.as_deref().unwrap_or("default"),
                topic.topic_name
            ),
            TopicDialect::GcpPubSubSubscription => format!(
                "projects/{}/subscriptions/{}",
                topic.project_or_region.as_deref().unwrap_or("default"),
                topic.topic_name
            ),
            TopicDialect::AwsArn => format!(
                "arn:aws:{}:{}:{}:{}",
                topic.service_kind.as_deref().unwrap_or("sns"),
                topic.project_or_region.as_deref().unwrap_or("us-east-1"),
                topic.account_id.as_deref().unwrap_or("000000000000"),
                topic.topic_name
            ),
            TopicDialect::Plain => topic.topic_name.clone(),
            _ => topic.canonical_template.clone(),
        }
    }
}

// ===========================================================================
// Table Canonical Parser
// ===========================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TableDialect {
    #[default]
    Auto,
    Canonical,
    Plain,
    TSqlBracket,
    AnsiDoubleQuote,
    MySqlBacktick,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanonicalTable {
    pub raw_table: String,
    pub canonical_template: String,
    pub canonical_shape: String,
    pub table_name: String,
    pub schema: Option<String>,
    pub catalog: Option<String>,
}

pub struct TableCanonicalParser;

impl TableCanonicalParser {
    pub fn parse(
        raw_table: &str,
        _dialect: TableDialect,
        explicit_schema: Option<&str>,
    ) -> CanonicalTable {
        let mut span = raw_table.trim();
        if span.is_empty() {
            return CanonicalTable {
                raw_table: raw_table.to_owned(),
                canonical_template: "table:".to_owned(),
                canonical_shape: "table:".to_owned(),
                table_name: String::new(),
                schema: None,
                catalog: None,
            };
        }
        if let Some(rest) = span.strip_prefix("table:") {
            span = rest;
        }

        let parts = split_qualified_table_parts(span);
        let (catalog, schema, table_name) = match parts.as_slice() {
            [c, s, t, ..] => (
                Some(c.clone()),
                Some(s.clone()),
                t.clone(),
            ),
            [s, t] => (None, Some(s.clone()), t.clone()),
            [t] => (None, explicit_schema.map(str::to_owned), t.clone()),
            [] => (None, explicit_schema.map(str::to_owned), span.to_owned()),
        };

        let mut canonical_template = String::from("table:");
        if let Some(ref cat) = catalog
            && !cat.is_empty()
        {
            canonical_template.push_str(cat);
            canonical_template.push('.');
        }
        if let Some(ref sch) = schema
            && !sch.is_empty()
        {
            canonical_template.push_str(sch);
            canonical_template.push('.');
        }
        canonical_template.push_str(&table_name);
        let canonical_shape = format!("table:{}", table_name.to_ascii_lowercase());

        CanonicalTable {
            raw_table: raw_table.to_owned(),
            canonical_template,
            canonical_shape,
            table_name,
            schema,
            catalog,
        }
    }

    pub fn to_canonical(
        raw_table: &str,
        dialect: TableDialect,
        explicit_schema: Option<&str>,
    ) -> String {
        Self::parse(raw_table, dialect, explicit_schema).canonical_template
    }

    pub fn from_canonical(canonical_table: &str, target_dialect: TableDialect) -> String {
        let parsed = Self::parse(canonical_table, TableDialect::Canonical, None);
        Self::format(&parsed, target_dialect)
    }

    pub fn format(table: &CanonicalTable, target_dialect: TableDialect) -> String {
        if matches!(target_dialect, TableDialect::Canonical | TableDialect::Auto) {
            return table.canonical_template.clone();
        }
        let mut out = String::with_capacity(table.canonical_template.len() + 8);
        if let Some(ref cat) = table.catalog
            && !cat.is_empty()
        {
            append_table_part(&mut out, cat, target_dialect);
            out.push('.');
        }
        if let Some(ref sch) = table.schema
            && !sch.is_empty()
        {
            append_table_part(&mut out, sch, target_dialect);
            out.push('.');
        }
        append_table_part(&mut out, &table.table_name, target_dialect);
        out
    }
}

fn append_table_part(out: &mut String, part: &str, dialect: TableDialect) {
    match dialect {
        TableDialect::TSqlBracket => {
            out.push('[');
            out.push_str(part);
            out.push(']');
        }
        TableDialect::AnsiDoubleQuote => {
            out.push('"');
            out.push_str(part);
            out.push('"');
        }
        TableDialect::MySqlBacktick => {
            out.push('`');
            out.push_str(part);
            out.push('`');
        }
        _ => out.push_str(part),
    }
}

fn split_qualified_table_parts(s: &str) -> Vec<String> {
    let mut result = Vec::with_capacity(3);
    let bytes = s.as_bytes();
    let mut start = 0usize;
    let mut in_bracket = false;
    let mut in_quote = false;
    let mut in_backtick = false;

    for i in 0..=bytes.len() {
        if i == bytes.len() || (bytes[i] == b'.' && !in_bracket && !in_quote && !in_backtick) {
            let raw = s[start..i].trim();
            let unq = unquote_table_part(raw);
            if !unq.is_empty() {
                result.push(unq.to_owned());
            }
            start = i + 1;
            continue;
        }
        let b = bytes[i];
        if b == b'[' && !in_quote && !in_backtick {
            in_bracket = true;
        } else if b == b']' && in_bracket {
            in_bracket = false;
        } else if b == b'"' && !in_bracket && !in_backtick {
            in_quote = !in_quote;
        } else if b == b'`' && !in_bracket && !in_quote {
            in_backtick = !in_backtick;
        }
    }
    result
}

fn unquote_table_part(part: &str) -> &str {
    if part.len() >= 2
        && ((part.starts_with('[') && part.ends_with(']'))
            || (part.starts_with('"') && part.ends_with('"'))
            || (part.starts_with('`') && part.ends_with('`')))
    {
        return &part[1..part.len() - 1];
    }
    part
}

// ===========================================================================
// DSN Canonical Parser
// ===========================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DsnDialect {
    #[default]
    Auto,
    Canonical,
    Uri,
    Jdbc,
    AdoNet,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanonicalDsn {
    pub raw_dsn: String,
    pub canonical_template: String,
    pub canonical_shape: String,
    pub engine: String,
    pub host: String,
    pub port: Option<u16>,
    pub database: String,
    pub username: Option<String>,
}

pub struct DsnCanonicalParser;

impl DsnCanonicalParser {
    pub fn parse(raw_dsn: &str, dialect: DsnDialect, default_engine: Option<&str>) -> CanonicalDsn {
        let def_engine = default_engine.unwrap_or("postgresql");
        let mut span = raw_dsn.trim();
        if span.is_empty() {
            return CanonicalDsn {
                raw_dsn: raw_dsn.to_owned(),
                canonical_template: "dsn://".to_owned(),
                canonical_shape: "db:".to_owned(),
                engine: def_engine.to_owned(),
                host: "localhost".to_owned(),
                port: None,
                database: String::new(),
                username: None,
            };
        }

        if let Some(body) = span.strip_prefix("dsn://")
            && let Some((eng, rest)) = body.split_once('/')
        {
            let engine = normalize_dsn_engine(eng);
            return parse_dsn_authority_and_db(raw_dsn, &engine, rest);
        }

        if dialect == DsnDialect::AdoNet || (span.contains('=') && !span.contains("://")) {
            return parse_ado_net_dsn(raw_dsn, span, def_engine);
        }

        if span
            .as_bytes()
            .get(..5)
            .is_some_and(|b| b.eq_ignore_ascii_case(b"jdbc:"))
        {
            span = &span[5..];
        }

        if let Some((eng, rest)) = span.split_once("://") {
            let engine = normalize_dsn_engine(eng);
            return parse_dsn_authority_and_db(raw_dsn, &engine, rest);
        }

        let fallback_engine = normalize_dsn_engine(def_engine);
        default_canonical_dsn(raw_dsn, span, fallback_engine)
    }

    pub fn to_canonical(
        raw_dsn: &str,
        dialect: DsnDialect,
        default_engine: Option<&str>,
    ) -> String {
        Self::parse(raw_dsn, dialect, default_engine).canonical_template
    }

    pub fn from_canonical(canonical_dsn: &str, target_dialect: DsnDialect) -> String {
        let parsed = Self::parse(canonical_dsn, DsnDialect::Canonical, None);
        Self::format(&parsed, target_dialect)
    }

    pub fn format(dsn: &CanonicalDsn, target_dialect: DsnDialect) -> String {
        let port_part = dsn.port.map(|p| format!(":{p}")).unwrap_or_default();
        let user_part = dsn
            .username
            .as_deref()
            .filter(|u| !u.is_empty())
            .map(|u| format!("{u}@"))
            .unwrap_or_default();
        match target_dialect {
            DsnDialect::Uri => format!(
                "{}://{user_part}{}{port_part}/{}",
                dsn.engine, dsn.host, dsn.database
            ),
            DsnDialect::Jdbc => format!(
                "jdbc:{}://{user_part}{}{port_part}/{}",
                dsn.engine, dsn.host, dsn.database
            ),
            DsnDialect::AdoNet => {
                let mut out = format!("Host={}", dsn.host);
                if let Some(p) = dsn.port {
                    out.push_str(&format!(";Port={p}"));
                }
                out.push_str(&format!(";Database={}", dsn.database));
                if let Some(ref u) = dsn.username
                    && !u.is_empty()
                {
                    out.push_str(&format!(";Username={u}"));
                }
                out
            }
            _ => dsn.canonical_template.clone(),
        }
    }
}

fn parse_dsn_authority_and_db(raw_dsn: &str, engine: &str, rest: &str) -> CanonicalDsn {
    let before_q = rest.split('?').next().unwrap_or(rest);
    let (mut authority, database) = match before_q.split_once('/') {
        Some((a, d)) => (a, d.to_owned()),
        None => (before_q, String::new()),
    };

    let mut username = None;
    if let Some((user_info, host_part)) = authority.split_once('@') {
        let u = user_info.split(':').next().unwrap_or(user_info);
        username = Some(u.to_owned());
        authority = host_part;
    }

    let (host, port) = if let Some((h, p_str)) = authority.rsplit_once(':')
        && !h.is_empty()
        && let Ok(p) = p_str.parse::<u16>()
    {
        (h.to_owned(), Some(p))
    } else if authority.is_empty() {
        ("localhost".to_owned(), None)
    } else {
        (authority.to_owned(), None)
    };

    build_canonical_dsn(raw_dsn, engine, host, port, database, username)
}

fn apply_ado_kv_field(
    key: &str,
    val: &str,
    host: &mut String,
    port: &mut Option<u16>,
    database: &mut String,
    username: &mut Option<String>,
) {
    const HOST_KEYS: &[&str] = &["host", "server", "data source"];
    const DB_KEYS: &[&str] = &["database", "initial catalog"];
    const USER_KEYS: &[&str] = &["username", "user id", "uid"];
    let low = key.to_ascii_lowercase();
    if HOST_KEYS.contains(&low.as_str()) {
        if let Some((h, p_str)) = val.rsplit_once(':')
            && !h.is_empty()
            && let Ok(p) = p_str.parse::<u16>()
        {
            *host = h.to_owned();
            *port = Some(p);
        } else {
            *host = val.to_owned();
        }
    } else if low == "port" {
        if let Ok(p) = val.parse::<u16>() {
            *port = Some(p);
        }
    } else if DB_KEYS.contains(&low.as_str()) {
        *database = val.to_owned();
    } else if USER_KEYS.contains(&low.as_str()) {
        *username = Some(val.to_owned());
    }
}

fn parse_ado_net_dsn(raw_dsn: &str, span: &str, default_engine: &str) -> CanonicalDsn {
    let mut host = "localhost".to_owned();
    let mut port = None;
    let mut database = String::new();
    let mut username = None;
    let engine = normalize_dsn_engine(default_engine);

    for pair in span.split(';') {
        let pair = pair.trim();
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        apply_ado_kv_field(
            k.trim(),
            v.trim(),
            &mut host,
            &mut port,
            &mut database,
            &mut username,
        );
    }

    build_canonical_dsn(raw_dsn, &engine, host, port, database, username)
}

fn build_canonical_dsn(
    raw_dsn: &str,
    engine: &str,
    host: String,
    port: Option<u16>,
    database: String,
    username: Option<String>,
) -> CanonicalDsn {
    let port_part = port.map(|p| format!(":{p}")).unwrap_or_default();
    let user_part = username
        .as_deref()
        .filter(|u| !u.is_empty())
        .map(|u| format!("{u}@"))
        .unwrap_or_default();
    let canonical_template = format!("dsn://{engine}/{user_part}{host}{port_part}/{database}");
    let canonical_shape = format!(
        "db:{engine}://{}{port_part}/{}",
        host.to_ascii_lowercase(),
        database.to_ascii_lowercase()
    );
    CanonicalDsn {
        raw_dsn: raw_dsn.to_owned(),
        canonical_template,
        canonical_shape,
        engine: engine.to_owned(),
        host,
        port,
        database,
        username,
    }
}

fn default_canonical_dsn(raw_dsn: &str, span: &str, fallback_engine: String) -> CanonicalDsn {
    CanonicalDsn {
        raw_dsn: raw_dsn.to_owned(),
        canonical_template: format!("dsn://{fallback_engine}/localhost/{span}"),
        canonical_shape: format!(
            "db:{fallback_engine}://localhost/{}",
            span.to_ascii_lowercase()
        ),
        engine: fallback_engine,
        host: "localhost".to_owned(),
        port: None,
        database: span.to_owned(),
        username: None,
    }
}

fn normalize_dsn_engine(raw_engine: &str) -> String {
    let low = raw_engine.trim().to_ascii_lowercase();
    crate::lexicon::canonical()
        .dsn_engine_aliases
        .get(low.as_str())
        .map(|v| (*v).to_owned())
        .unwrap_or(low)
}

// ===========================================================================
// RPC Canonical Parser
// ===========================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RpcDialect {
    #[default]
    Auto,
    Canonical,
    GrpcPath,
    DotQualified,
    ColonQualified,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanonicalRpc {
    pub raw_rpc: String,
    pub canonical_template: String,
    pub canonical_shape: String,
    pub service_name: String,
    pub method_name: String,
    pub package: Option<String>,
}

pub struct RpcCanonicalParser;

impl RpcCanonicalParser {
    pub fn parse(raw_rpc: &str, _dialect: RpcDialect) -> CanonicalRpc {
        let span = raw_rpc.trim();
        if span.is_empty() {
            return CanonicalRpc {
                raw_rpc: raw_rpc.to_owned(),
                canonical_template: "rpc:".to_owned(),
                canonical_shape: "rpc:".to_owned(),
                service_name: String::new(),
                method_name: String::new(),
                package: None,
            };
        }

        if let Some(body) = span.strip_prefix("rpc://")
            && let Some((before_method, method)) = body.rsplit_once('/')
            && !before_method.is_empty()
        {
            if let Some((pkg, svc)) = before_method.rsplit_once('/')
                && !pkg.is_empty()
            {
                return build_canonical_rpc(raw_rpc, Some(pkg), svc, method);
            }
            return build_canonical_rpc(raw_rpc, None, before_method, method);
        }

        let trimmed = span.trim_matches('/');
        if let Some((full_service, method)) = trimmed.rsplit_once('/')
            && !full_service.is_empty()
        {
            let (pkg, svc) = split_package_and_service(full_service);
            return build_canonical_rpc(raw_rpc, pkg, svc, method);
        }

        if let Some((full_service, method)) = trimmed.rsplit_once(':')
            && !full_service.is_empty()
        {
            let (pkg, svc) = split_package_and_service(full_service);
            return build_canonical_rpc(raw_rpc, pkg, svc, method);
        }

        if let Some((full_service, method)) = trimmed.rsplit_once('.')
            && !full_service.is_empty()
        {
            let (pkg, svc) = split_package_and_service(full_service);
            return build_canonical_rpc(raw_rpc, pkg, svc, method);
        }

        build_canonical_rpc(raw_rpc, None, trimmed, "")
    }

    pub fn to_canonical(raw_rpc: &str, dialect: RpcDialect) -> String {
        Self::parse(raw_rpc, dialect).canonical_template
    }

    pub fn from_canonical(canonical_rpc: &str, target_dialect: RpcDialect) -> String {
        let parsed = Self::parse(canonical_rpc, RpcDialect::Canonical);
        Self::format(&parsed, target_dialect)
    }

    pub fn format(rpc: &CanonicalRpc, target_dialect: RpcDialect) -> String {
        let qualified_service = match rpc.package.as_deref() {
            Some(pkg) if !pkg.is_empty() => format!("{pkg}.{}", rpc.service_name),
            _ => rpc.service_name.clone(),
        };
        match target_dialect {
            RpcDialect::GrpcPath => format!("/{qualified_service}/{}", rpc.method_name),
            RpcDialect::DotQualified => format!("{qualified_service}.{}", rpc.method_name),
            RpcDialect::ColonQualified => format!("{qualified_service}:{}", rpc.method_name),
            _ => rpc.canonical_template.clone(),
        }
    }
}

fn split_package_and_service(full_service: &str) -> (Option<&str>, &str) {
    match full_service.rsplit_once('.') {
        Some((pkg, svc)) if !pkg.is_empty() => (Some(pkg), svc),
        _ => (None, full_service),
    }
}

fn build_canonical_rpc(
    raw_rpc: &str,
    package: Option<&str>,
    service_name: &str,
    method_name: &str,
) -> CanonicalRpc {
    let canonical_template = match package {
        Some(pkg) if !pkg.is_empty() => format!("rpc://{pkg}/{service_name}/{method_name}"),
        _ => format!("rpc://{service_name}/{method_name}"),
    };
    let canonical_shape = if method_name.is_empty() {
        format!("rpc:{service_name}")
    } else {
        format!("rpc:{service_name}/{method_name}")
    };
    CanonicalRpc {
        raw_rpc: raw_rpc.to_owned(),
        canonical_template,
        canonical_shape,
        service_name: service_name.to_owned(),
        method_name: method_name.to_owned(),
        package: package.map(str::to_owned),
    }
}
