//! Tree-sitter Bash (`.sh`, `.bash`) & PowerShell (`.ps1`) + Windows Batch (`.bat`, `.cmd`)
//! script parser.
//!
//! Uses pre-resolved `u16` `kind_id()` tables (`define_node_kinds!`, `SIG-RS-C-001`) over
//! `tree-sitter-bash` and `tree-sitter-powershell` CSTs.

use std::sync::LazyLock;

use ce_parsers_shared::{
    define_node_kinds, emit_external_service_call, extract_file_node, extract_sql_table_ops,
    first_child_of_kind_id, ids, line_range, node_text_trimmed, parse_tree, ExtractedEdge,
    ExtractedNode, LanguageParser, NodeKind, ParseContext, ParseResult, ParsedFile,
    RelationshipKind, UnresolvedRef,
};
use rustc_hash::FxHashSet;
use serde_json::json;
use tree_sitter::{Language, Node};

static BASH_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_bash::LANGUAGE.into());
static POWERSHELL_LANGUAGE: LazyLock<Language> =
    LazyLock::new(|| tree_sitter_powershell::LANGUAGE.into());

define_node_kinds! {
    struct BashKinds {
        command => "command",
        function_definition => "function_definition",
        variable_assignment => "variable_assignment",
    }
}

define_node_kinds! {
    struct PsKinds {
        command => "command",
        command_elements => "command_elements",
        command_invokation_operator => "command_invokation_operator",
        command_name => "command_name",
        command_name_expr => "command_name_expr",
        function_name => "function_name",
        function_statement => "function_statement",
    }
}

static BASH_KINDS: LazyLock<BashKinds> = LazyLock::new(|| BashKinds::from_language(&BASH_LANGUAGE));
static PS_KINDS: LazyLock<PsKinds> =
    LazyLock::new(|| PsKinds::from_language(&POWERSHELL_LANGUAGE));

const INFRA_TOOLS: &[&str] = &[
    "docker",
    "kubectl",
    "helm",
    "terraform",
    "dotnet",
    "cargo",
    "npm",
    "npx",
    "node",
    "python",
    "python3",
    "pwsh",
    "powershell",
    "git",
    "curl",
    "wget",
    "aws",
    "az",
    "gcloud",
    "make",
    "psql",
    "mysql",
    "sqlite3",
    "sqlcmd",
    "bq",
];

const DB_CLI_TOOLS: &[&str] = &["psql", "mysql", "sqlite3", "sqlcmd", "bq"];
const HTTP_CLI_TOOLS: &[&str] = &["curl", "wget", "invoke-restmethod", "invoke-webrequest"];

/// Tree-sitter Bash & PowerShell (+ Batch) script parser.
pub struct ScriptParser;

impl LanguageParser for ScriptParser {
    fn name(&self) -> &'static str {
        "script"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["sh", "bash", "zsh", "ps1", "psm1", "psd1", "bat", "cmd"]
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let file_id = ctx.file_id();
        let ext = ctx
            .file_path
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();

        let mut state = ScriptWalk {
            file_path: ctx.file_path,
            file_id: &file_id,
            src: ctx.source,
            seen_nodes: FxHashSet::default(),
            seen_edges: FxHashSet::default(),
            seen_imports: FxHashSet::default(),
            seen_cmds: FxHashSet::default(),
            query_idx: 0,
            pf: &mut pf,
        };

        match ext.as_str() {
            "ps1" | "psm1" | "psd1" => {
                let tree = parse_tree(&POWERSHELL_LANGUAGE, ctx.source, "powershell")?;
                state.walk_powershell(&PS_KINDS, tree.root_node(), None);
            }
            "bat" | "cmd" => {
                state.parse_batch();
            }
            _ => {
                let tree = parse_tree(&BASH_LANGUAGE, ctx.source, "bash")?;
                state.walk_bash(&BASH_KINDS, tree.root_node(), None);
            }
        }

        Ok(pf)
    }
}

struct ScriptWalk<'a, 'b> {
    file_path: &'a str,
    file_id: &'a str,
    src: &'a str,
    seen_nodes: FxHashSet<String>,
    seen_edges: FxHashSet<(String, String, RelationshipKind)>,
    seen_imports: FxHashSet<String>,
    seen_cmds: FxHashSet<(String, String)>,
    query_idx: usize,
    pf: &'b mut ParsedFile,
}

impl<'a, 'b> ScriptWalk<'a, 'b> {
    fn add_node_once(&mut self, node: ExtractedNode) -> bool {
        if self.seen_nodes.insert(node.id.clone()) {
            self.pf.add_node(node);
            true
        } else {
            false
        }
    }

    fn add_edge_once(&mut self, from: &str, to: &str, kind: RelationshipKind) {
        let key = (from.to_owned(), to.to_owned(), kind);
        if self.seen_edges.insert(key) {
            self.pf.add_edge(ExtractedEdge::new(from, to, kind));
        }
    }

    // -----------------------------------------------------------------------
    // Bash (`tree-sitter-bash`)
    // -----------------------------------------------------------------------

    fn walk_bash(&mut self, k: &BashKinds, node: Node<'_>, current_fn: Option<&str>) {
        let kid = node.kind_id();
        if kid == k.function_definition {
            if let Some(name_node) = node.child_by_field_name("name") {
                let name = node_text_trimmed(name_node, self.src);
                if !name.is_empty() {
                    let (start, end) = line_range(node);
                    let fn_id = ids::function_id_with_line(self.file_path, name, start);
                    let fn_node = ExtractedNode::new(&fn_id, NodeKind::Function, name)
                        .with_path(self.file_path)
                        .with_file_path(self.file_path)
                        .with_language("bash")
                        .with_line_range(start, end);
                    if self.add_node_once(fn_node) {
                        self.add_edge_once(self.file_id, &fn_id, RelationshipKind::Contains);
                    }
                    if let Some(body) = node.child_by_field_name("body") {
                        self.walk_bash(k, body, Some(&fn_id));
                    }
                    return;
                }
            }
        } else if kid == k.command {
            self.handle_bash_command(k, node, current_fn);
        }

        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.walk_bash(k, child, current_fn);
        }
    }

    fn handle_bash_command(&mut self, k: &BashKinds, node: Node<'_>, current_fn: Option<&str>) {
        let Some(cmd_name_node) = node.child_by_field_name("name") else {
            return;
        };
        let mut raw_cmd = node_text_trimmed(cmd_name_node, self.src);
        let (line, _) = line_range(node);
        let owner = current_fn.unwrap_or(self.file_id);

        let mut args: Vec<String> = Vec::new();
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            if child.id() == cmd_name_node.id() || child.kind_id() == k.variable_assignment {
                continue;
            }
            let text = unquote(node_text_trimmed(child, self.src));
            if !text.is_empty() {
                args.push(text.to_owned());
            }
        }

        if raw_cmd == "sudo" && !args.is_empty() {
            let next = args.remove(0);
            self.handle_generic_command(&next, &args, owner, line, "bash");
            return;
        }

        if (raw_cmd == "source" || raw_cmd == ".") && !args.is_empty() {
            let target = &args[0];
            if !target.is_empty() && self.seen_imports.insert(target.clone()) {
                self.pf.add_unresolved(
                    UnresolvedRef::new(self.file_id, target.as_str(), RelationshipKind::DependsOn)
                        .with_line(line),
                );
            }
            return;
        }

        if let Some((_, tail)) = raw_cmd.rsplit_once('/') {
            raw_cmd = tail;
        }
        self.handle_generic_command(raw_cmd, &args, owner, line, "bash");
    }

    // -----------------------------------------------------------------------
    // PowerShell (`tree-sitter-powershell`)
    // -----------------------------------------------------------------------

    fn walk_powershell(&mut self, k: &PsKinds, node: Node<'_>, current_fn: Option<&str>) {
        let kid = node.kind_id();
        if kid == k.function_statement {
            if let Some(name_node) = first_child_of_kind_id(node, k.function_name) {
                let raw_name = node_text_trimmed(name_node, self.src);
                let name = raw_name
                    .rsplit_once(':')
                    .map(|(_, n)| n)
                    .unwrap_or(raw_name);
                if !name.is_empty() {
                    let (start, end) = line_range(node);
                    let fn_id = ids::function_id_with_line(self.file_path, name, start);
                    let fn_node = ExtractedNode::new(&fn_id, NodeKind::Function, name)
                        .with_path(self.file_path)
                        .with_file_path(self.file_path)
                        .with_language("powershell")
                        .with_line_range(start, end);
                    if self.add_node_once(fn_node) {
                        self.add_edge_once(self.file_id, &fn_id, RelationshipKind::Contains);
                    }
                    let mut cursor = node.walk();
                    for child in node.named_children(&mut cursor) {
                        if child.id() != name_node.id() {
                            self.walk_powershell(k, child, Some(&fn_id));
                        }
                    }
                    return;
                }
            }
        } else if kid == k.command {
            self.handle_powershell_command(k, node, current_fn);
        }

        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.walk_powershell(k, child, current_fn);
        }
    }

    fn handle_powershell_command(&mut self, k: &PsKinds, node: Node<'_>, current_fn: Option<&str>) {
        let Some(cmd_name_node) = first_child_of_kind_id(node, k.command_name)
            .or_else(|| first_child_of_kind_id(node, k.command_name_expr))
        else {
            return;
        };
        let cmd_name = unquote(node_text_trimmed(cmd_name_node, self.src));
        let (line, _) = line_range(node);
        let owner = current_fn.unwrap_or(self.file_id);

        if let Some(op) = first_child_of_kind_id(node, k.command_invokation_operator)
            && node_text_trimmed(op, self.src) == "."
        {
            if !cmd_name.is_empty() && self.seen_imports.insert(cmd_name.to_owned()) {
                self.pf.add_unresolved(
                    UnresolvedRef::new(self.file_id, cmd_name, RelationshipKind::DependsOn)
                        .with_line(line),
                );
            }
            return;
        }

        let mut args: Vec<String> = Vec::new();
        if let Some(elems) = first_child_of_kind_id(node, k.command_elements) {
            let mut cursor = elems.walk();
            for child in elems.named_children(&mut cursor) {
                let text = unquote(node_text_trimmed(child, self.src));
                if !text.is_empty() {
                    args.push(text.to_owned());
                }
            }
        }

        if (cmd_name.eq_ignore_ascii_case("Import-Module") || cmd_name == ".") && !args.is_empty() {
            let target = args
                .iter()
                .find(|a| !a.starts_with('-'))
                .cloned()
                .unwrap_or_default();
            if !target.is_empty() && self.seen_imports.insert(target.clone()) {
                self.pf.add_unresolved(
                    UnresolvedRef::new(self.file_id, target, RelationshipKind::DependsOn)
                        .with_line(line),
                );
            }
            return;
        }

        self.handle_generic_command(cmd_name, &args, owner, line, "powershell");
    }

    // -----------------------------------------------------------------------
    // Shared Semantic Command Classifier (HTTP, DB, Infra tools)
    // -----------------------------------------------------------------------

    fn handle_generic_command(
        &mut self,
        cmd_name: &str,
        args: &[String],
        owner: &str,
        line: u32,
        lang: &str,
    ) {
        let lower = cmd_name.to_ascii_lowercase();

        if HTTP_CLI_TOOLS.contains(&lower.as_str()) {
            let method = extract_http_method(args);
            for arg in args {
                if arg.starts_with("http://") || arg.starts_with("https://") {
                    emit_external_service_call(
                        self.pf,
                        self.file_path,
                        owner,
                        arg,
                        method.as_deref().unwrap_or("GET"),
                        arg,
                        line,
                    );
                }
            }
        }

        if DB_CLI_TOOLS.contains(&lower.as_str()) {
            let db_id = ids::database_id(&lower, &lower);
            self.add_node_once(
                ExtractedNode::new(&db_id, NodeKind::Database, lower.as_str())
                    .with_path(self.file_path)
                    .with_file_path(self.file_path)
                    .with_language(lang)
                    .with_prop("engine", json!(&lower)),
            );
            self.add_edge_once(owner, &db_id, RelationshipKind::UsesDb);

            for arg in args {
                let ops = extract_sql_table_ops(arg);
                if !ops.is_empty() {
                    self.query_idx += 1;
                    let q_id = ids::symbol_id(
                        self.file_path,
                        NodeKind::Query,
                        &format!("{lower}_query_{}", self.query_idx),
                    );
                    let q_node = ExtractedNode::new(
                        &q_id,
                        NodeKind::Query,
                        format!("{} Query #{}", lower.to_ascii_uppercase(), self.query_idx),
                    )
                    .with_path(self.file_path)
                    .with_file_path(self.file_path)
                    .with_language(lang)
                    .with_line_range(line, line)
                    .with_prop("sql", json!(arg));
                    if self.add_node_once(q_node) {
                        self.add_edge_once(owner, &q_id, RelationshipKind::QueriesDb);
                    }
                    for op in ops {
                        let table_id = ids::table_id(&op.table_name);
                        self.add_node_once(
                            ExtractedNode::new(&table_id, NodeKind::Table, op.table_name.as_str())
                                .with_path(self.file_path)
                                .with_file_path(self.file_path)
                                .with_language("sql"),
                        );
                        self.add_edge_once(&q_id, &table_id, op.rel_kind);
                        self.add_edge_once(owner, &table_id, op.rel_kind);
                    }
                }
            }
        }

        if INFRA_TOOLS.contains(&lower.as_str())
            && self.seen_cmds.insert((owner.to_owned(), lower.clone()))
        {
            self.pf.add_unresolved(
                UnresolvedRef::new(owner, lower, RelationshipKind::Calls).with_line(line),
            );
        }
    }

    // -----------------------------------------------------------------------
    // Windows Batch (`.bat`, `.cmd`) lightweight line parser
    // -----------------------------------------------------------------------

    fn parse_batch(&mut self) {
        let mut current_fn: Option<String> = None;
        for (idx, raw_line) in self.src.lines().enumerate() {
            let line_num = (idx + 1) as u32;
            let trimmed = raw_line.trim();
            if trimmed.is_empty()
                || trimmed.starts_with("REM ")
                || trimmed.starts_with("rem ")
                || trimmed.starts_with("::")
            {
                continue;
            }
            if let Some(label) = trimmed.strip_prefix(':') {
                let name = label.split_whitespace().next().unwrap_or("");
                if !name.is_empty() && !name.eq_ignore_ascii_case("eof") {
                    let fn_id = ids::function_id_with_line(self.file_path, name, line_num);
                    let fn_node = ExtractedNode::new(&fn_id, NodeKind::Function, name)
                        .with_path(self.file_path)
                        .with_file_path(self.file_path)
                        .with_language("batch")
                        .with_line_range(line_num, line_num);
                    if self.add_node_once(fn_node) {
                        self.add_edge_once(self.file_id, &fn_id, RelationshipKind::Contains);
                    }
                    current_fn = Some(fn_id);
                }
                continue;
            }

            let mut parts = trimmed.split_whitespace();
            let Some(cmd) = parts.next() else {
                continue;
            };
            let rest: Vec<String> = parts.map(|s| unquote(s).to_owned()).collect();
            if cmd.eq_ignore_ascii_case("call") && !rest.is_empty() {
                let target = &rest[0];
                if self.seen_imports.insert(target.clone()) {
                    self.pf.add_unresolved(
                        UnresolvedRef::new(
                            self.file_id,
                            target.as_str(),
                            RelationshipKind::DependsOn,
                        )
                        .with_line(line_num),
                    );
                }
                continue;
            }
            let owner = current_fn.as_deref().unwrap_or(self.file_id).to_owned();
            self.handle_generic_command(cmd, &rest, &owner, line_num, "batch");
        }
    }
}

fn unquote(s: &str) -> &str {
    s.trim().trim_matches(|c| c == '"' || c == '\'')
}

fn extract_http_method(args: &[String]) -> Option<String> {
    for i in 0..args.len() {
        let a = args[i].as_str();
        if (a == "-X" || a == "--request" || a.eq_ignore_ascii_case("-Method"))
            && let Some(next) = args.get(i + 1)
        {
            let up = next.to_ascii_uppercase();
            if matches!(
                up.as_str(),
                "GET" | "POST" | "PUT" | "DELETE" | "PATCH" | "HEAD" | "OPTIONS"
            ) {
                return Some(up);
            }
        }
    }
    None
}

#[cfg(test)]
#[path = "script_tests.rs"]
mod tests;
