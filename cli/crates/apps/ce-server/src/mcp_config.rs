//! MCP client configuration adapters (`cursor`, `vscode`, `antigravity`, `claude-desktop`, `windsurf`).

use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

/// Scope for MCP client configuration generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigScope {
    Workspace,
    Global,
}

impl ConfigScope {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "workspace" | "local" => Ok(Self::Workspace),
            "global" | "user" => Ok(Self::Global),
            other => Err(format!("Unsupported config scope '{other}'")),
        }
    }
}

/// Supported AI coding IDE / CLI MCP targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpTarget {
    Antigravity,
    Cursor,
    ClaudeDesktop,
    VsCode,
    Windsurf,
}

impl McpTarget {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "antigravity" | "agy" => Ok(Self::Antigravity),
            "cursor" => Ok(Self::Cursor),
            "claude" | "claude-desktop" | "claudedesktop" => Ok(Self::ClaudeDesktop),
            "vscode" | "code" | "copilot" => Ok(Self::VsCode),
            "windsurf" => Ok(Self::Windsurf),
            other => Err(format!("Unknown MCP target '{other}'")),
        }
    }

    pub fn supports_global_scope(self) -> bool {
        true
    }

    pub fn servers_section_key(self) -> &'static str {
        match self {
            Self::VsCode => "servers",
            _ => "mcpServers",
        }
    }
}

/// Resolves the `ce` command string for MCP client configs, respecting explicit command overrides
/// and portable `ce` resolution for workspace-scoped configs.
pub fn resolve_mcp_command(scope: ConfigScope, explicit_command_path: Option<&str>) -> String {
    if let Some(explicit) = explicit_command_path
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return explicit.to_owned();
    }
    match scope {
        ConfigScope::Workspace => "ce".to_owned(),
        ConfigScope::Global => "ce".to_owned(),
    }
}

/// Returns the user profile home directory across Windows, macOS, and Linux.
pub fn user_home_dir() -> PathBuf {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
    }
}

/// Computes the target MCP config file path for `target` and `scope`.
pub fn get_config_path(target: McpTarget, workspace_root: &Path, scope: ConfigScope) -> PathBuf {
    let home = user_home_dir();
    match (target, scope) {
        (McpTarget::Cursor, ConfigScope::Global) => home.join(".cursor").join("mcp.json"),
        (McpTarget::Cursor, ConfigScope::Workspace) => {
            workspace_root.join(".cursor").join("mcp.json")
        }
        (McpTarget::VsCode, ConfigScope::Global) => {
            #[cfg(windows)]
            {
                let app_data = std::env::var_os("APPDATA")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| home.join("AppData").join("Roaming"));
                app_data.join("Code").join("User").join("mcp.json")
            }
            #[cfg(target_os = "macos")]
            {
                home.join("Library")
                    .join("Application Support")
                    .join("Code")
                    .join("User")
                    .join("mcp.json")
            }
            #[cfg(not(any(windows, target_os = "macos")))]
            {
                home.join(".config")
                    .join("Code")
                    .join("User")
                    .join("mcp.json")
            }
        }
        (McpTarget::VsCode, ConfigScope::Workspace) => {
            workspace_root.join(".vscode").join("mcp.json")
        }
        (McpTarget::Antigravity, _) => home
            .join(".gemini")
            .join("antigravity")
            .join("mcp_config.json"),
        (McpTarget::ClaudeDesktop, ConfigScope::Global) => {
            #[cfg(windows)]
            {
                let app_data = std::env::var_os("APPDATA")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| home.join("AppData").join("Roaming"));
                app_data.join("Claude").join("claude_desktop_config.json")
            }
            #[cfg(target_os = "macos")]
            {
                home.join("Library")
                    .join("Application Support")
                    .join("Claude")
                    .join("claude_desktop_config.json")
            }
            #[cfg(not(any(windows, target_os = "macos")))]
            {
                home.join(".config")
                    .join("Claude")
                    .join("claude_desktop_config.json")
            }
        }
        (McpTarget::ClaudeDesktop, ConfigScope::Workspace) => workspace_root.join(".mcp.json"),
        (McpTarget::Windsurf, _) => home
            .join(".codeium")
            .join("windsurf")
            .join("mcp_config.json"),
    }
}

/// Generates the `codeexplorer` MCP server JSON entry for `target` and `scope`.
///
/// Global-scoped entries intentionally omit `cwd`, `env`, and `--root` so a single global MCP
/// entry works across any workspace via MCP client roots or `workspacePath` standby resolution.
pub fn generate_mcp_config(
    target: McpTarget,
    _workspace_root: &Path,
    scope: ConfigScope,
    explicit_command_path: Option<&str>,
) -> Value {
    let command = resolve_mcp_command(scope, explicit_command_path);
    let mut entry = Map::new();
    if target == McpTarget::VsCode {
        entry.insert("type".to_owned(), json!("stdio"));
    }
    entry.insert("command".to_owned(), json!(command));
    entry.insert("args".to_owned(), json!(["mcp", "-q"]));

    let effective_scope = match target {
        McpTarget::Antigravity | McpTarget::Windsurf => ConfigScope::Global,
        McpTarget::VsCode | McpTarget::Cursor | McpTarget::ClaudeDesktop => scope,
    };
    if effective_scope == ConfigScope::Workspace {
        match target {
            McpTarget::VsCode | McpTarget::Cursor => {
                entry.insert("cwd".to_owned(), json!("${workspaceFolder}"));
                entry.insert(
                    "env".to_owned(),
                    json!({ "WORKSPACE_ROOT": "${workspaceFolder}" }),
                );
            }
            McpTarget::Antigravity | McpTarget::ClaudeDesktop | McpTarget::Windsurf => {}
        }
    }

    Value::Object(entry)
}

/// Writes or updates the `codeexplorer` entry in the target MCP configuration file.
///
/// Preserves all existing entries, tolerates JSONC comments and trailing commas, refuses to
/// overwrite unparseable configs, and writes atomically via a sibling temporary file.
pub fn configure_mcp(
    target: McpTarget,
    workspace_root: &Path,
    scope: ConfigScope,
    explicit_command_path: Option<&str>,
) -> Result<PathBuf, String> {
    let cfg_path = get_config_path(target, workspace_root, scope);
    let section_key = target.servers_section_key();

    let mut root_obj: Value = if cfg_path.is_file() {
        let raw = std::fs::read_to_string(&cfg_path)
            .map_err(|e| format!("Failed to read {}: {e}", cfg_path.display()))?;
        let cleaned = strip_jsonc(&raw);
        if cleaned.trim().is_empty() {
            json!({})
        } else {
            let parsed: Value = serde_json::from_str(&cleaned).map_err(|e| {
                format!(
                    "Refusing to overwrite {} because existing config is invalid JSON/JSONC: {e}",
                    cfg_path.display()
                )
            })?;
            if !parsed.is_object() {
                return Err(format!(
                    "Refusing to overwrite {} because root JSON value is not an object.",
                    cfg_path.display()
                ));
            }
            parsed
        }
    } else {
        json!({})
    };

    match root_obj.get(section_key) {
        None | Some(Value::Null) => {
            root_obj[section_key] = json!({});
        }
        Some(Value::Object(_)) => {}
        Some(_) => {
            return Err(format!(
                "Refusing to overwrite {} because '{}' is not a JSON object.",
                cfg_path.display(),
                section_key
            ));
        }
    }

    root_obj[section_key]["codeexplorer"] =
        generate_mcp_config(target, workspace_root, scope, explicit_command_path);

    if let Some(parent) = cfg_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create {}: {e}", parent.display()))?;
    }
    let rendered = serde_json::to_string_pretty(&root_obj)
        .map_err(|e| format!("Failed to serialize MCP config: {e}"))?;
    write_file_atomic(&cfg_path, format!("{rendered}\n").as_bytes())?;

    Ok(cfg_path)
}

fn write_file_atomic(target: &Path, content: &[u8]) -> Result<(), String> {
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("mcp.json");
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_path = target.with_file_name(format!(".{file_name}.ce-tmp.{pid}.{nanos}"));
    std::fs::write(&tmp_path, content)
        .map_err(|e| format!("Failed to write temporary file {}: {e}", tmp_path.display()))?;
    if let Err(e) = std::fs::rename(&tmp_path, target) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("Failed to replace {}: {e}", target.display()));
    }
    Ok(())
}

/// Strips `//` line comments, `/* ... */` block comments, and trailing commas from JSONC while
/// preserving UTF-8 characters and string literal contents verbatim.
fn strip_jsonc(input: &str) -> String {
    let mut no_comments = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    let mut in_string = false;

    while let Some(c) = chars.next() {
        if in_string {
            no_comments.push(c);
            if c == '\\' {
                if let Some(esc) = chars.next() {
                    no_comments.push(esc);
                }
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        if c == '"' {
            in_string = true;
            no_comments.push(c);
            continue;
        }
        if c == '/' {
            match chars.peek().copied() {
                Some('/') => {
                    chars.next();
                    for ch in chars.by_ref() {
                        if ch == '\n' {
                            no_comments.push('\n');
                            break;
                        }
                    }
                    continue;
                }
                Some('*') => {
                    chars.next();
                    while let Some(ch) = chars.next() {
                        if ch == '*' && chars.peek() == Some(&'/') {
                            chars.next();
                            break;
                        }
                        if ch == '\n' {
                            no_comments.push('\n');
                        }
                    }
                    continue;
                }
                _ => {}
            }
        }
        no_comments.push(c);
    }

    let mut out = String::with_capacity(no_comments.len());
    let mut iter = no_comments.char_indices().peekable();
    in_string = false;
    while let Some((idx, c)) = iter.next() {
        if in_string {
            out.push(c);
            if c == '\\' {
                if let Some((_, esc)) = iter.next() {
                    out.push(esc);
                }
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        if c == '"' {
            in_string = true;
            out.push(c);
            continue;
        }
        if c == ',' {
            let rest = &no_comments[idx + c.len_utf8()..];
            if let Some(next_non_ws) = rest.chars().find(|ch| !ch.is_whitespace())
                && matches!(next_non_ws, '}' | ']')
            {
                continue;
            }
        }
        out.push(c);
    }
    out
}
