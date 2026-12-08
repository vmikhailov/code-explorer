//! Workspace path discovery, initialization (`ce init`), and local timestamp helpers.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use ce_indexing::SqliteGraphWriter;
use ce_parsers_shared::{ExtractedNode, NodeKind, ids};
use serde_json::json;

pub struct InitializedWorkspace {
    pub root: PathBuf,
    pub db_path: PathBuf,
    pub settings_path: PathBuf,
    pub queries_dir: PathBuf,
}

pub fn clean_abs_path(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(p)
    } else {
        p.to_path_buf()
    };
    let canon = std::fs::canonicalize(&abs).unwrap_or(abs);
    #[cfg(windows)]
    {
        let s = canon.to_string_lossy();
        if let Some(stripped) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(stripped);
        }
    }
    canon
}

fn is_user_home_dir(path: &Path) -> bool {
    let norm = clean_abs_path(path);
    for var in ["USERPROFILE", "HOME"] {
        if let Ok(val) = std::env::var(var)
            && !val.trim().is_empty()
        {
            let candidate = clean_abs_path(Path::new(&val));
            #[cfg(windows)]
            if norm
                .to_string_lossy()
                .eq_ignore_ascii_case(&candidate.to_string_lossy())
            {
                return true;
            }
            #[cfg(not(windows))]
            if norm == candidate {
                return true;
            }
        }
    }
    false
}

fn is_global_state_only_dir(ce_dir: &Path) -> bool {
    if ce_dir.join("graph.db").is_file()
        || ce_dir.join("queries").is_dir()
        || ce_dir.join("settings.json").is_file()
        || ce_dir.join("gates").is_dir()
    {
        return false;
    }
    ce_dir.join("last_workspace.txt").is_file() || ce_dir.join("bin").is_dir()
}

pub fn find_nearest_workspace(start: &Path) -> Option<PathBuf> {
    let start_clean = clean_abs_path(if start.is_file() {
        start.parent()?
    } else {
        start
    });
    if let Some(ov) = ce_indexing::custom_ce_data_dir_override() {
        if ov.is_absolute() {
            return ov.is_dir().then(|| start_clean.clone());
        }
        let mut current: Option<&Path> = Some(start_clean.as_path());
        while let Some(dir) = current {
            if dir.join(&ov).is_dir() {
                return Some(dir.to_path_buf());
            }
            current = dir.parent();
        }
        return None;
    }

    let mut current: Option<&Path> = Some(start_clean.as_path());
    while let Some(dir) = current {
        let ce_dir = dir.join(ce_indexing::CE_DIR);
        if ce_dir.is_dir() {
            let same_as_start = {
                #[cfg(windows)]
                {
                    dir.to_string_lossy()
                        .eq_ignore_ascii_case(&start_clean.to_string_lossy())
                }
                #[cfg(not(windows))]
                {
                    dir == start_clean.as_path()
                }
            };
            if is_user_home_dir(dir) && !same_as_start {
                break;
            }
            if is_global_state_only_dir(&ce_dir) {
                if is_user_home_dir(dir) {
                    break;
                }
                current = dir.parent();
                continue;
            }
            return Some(dir.to_path_buf());
        }
        current = dir.parent();
    }
    None
}

pub fn initialize_workspace(target_dir: &Path, name: &str) -> Result<InitializedWorkspace, String> {
    let ce_dir = ce_indexing::resolve_ce_data_dir(target_dir);
    let queries_dir = ce_dir.join("queries");
    let settings_path = ce_dir.join("settings.json");
    let gitignore_path = ce_dir.join(".gitignore");
    let db_path = ce_dir.join("graph.db");

    std::fs::create_dir_all(&queries_dir)
        .map_err(|e| format!("Failed to create '{}': {e}", queries_dir.display()))?;

    if !settings_path.exists() {
        let settings = json!({
            "name": name,
            "version": 1,
        });
        let text = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
        std::fs::write(&settings_path, format!("{text}\n"))
            .map_err(|e| format!("Failed to write '{}': {e}", settings_path.display()))?;
    }

    if !gitignore_path.exists() {
        std::fs::write(
            &gitignore_path,
            "graph.db\ngraph.db-wal\ngraph.db-shm\n*.tmp\n",
        )
        .map_err(|e| format!("Failed to write '{}': {e}", gitignore_path.display()))?;
    }

    let ws_node = ExtractedNode::new(ids::workspace_id(), NodeKind::Workspace, name)
        .with_path(target_dir.to_string_lossy().as_ref());
    SqliteGraphWriter::write_atomic(&db_path, target_dir, &[ws_node], &[], &[])
        .map_err(|e| format!("Failed to initialize database '{}': {e}", db_path.display()))?;

    Ok(InitializedWorkspace {
        root: target_dir.to_path_buf(),
        db_path,
        settings_path,
        queries_dir,
    })
}

pub fn cmd_init(name: Option<&str>, dir: Option<&Path>, force: bool) -> Result<ExitCode, String> {
    let mut raw_dir: Option<PathBuf> = dir.map(Path::to_path_buf);
    let mut raw_name: Option<&str> = name;

    if raw_dir.is_none()
        && let Some(n) = raw_name
    {
        let p = Path::new(n);
        if p.is_dir() || n == "." || n == ".." || n.contains('/') || n.contains('\\') {
            raw_dir = Some(p.to_path_buf());
            raw_name = None;
        }
    }

    let base_dir = match raw_dir {
        Some(p) => p,
        None => std::env::current_dir().map_err(|e| format!("Failed to read cwd: {e}"))?,
    };
    let target_dir = clean_abs_path(&base_dir);
    if !target_dir.exists() {
        std::fs::create_dir_all(&target_dir)
            .map_err(|e| format!("Failed to create '{}': {e}", target_dir.display()))?;
    }
    let target_dir = clean_abs_path(&target_dir);

    let ws_name = raw_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| {
            target_dir
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("workspace")
                .to_owned()
        });

    if let Some(existing) = find_nearest_workspace(&target_dir)
        && existing == target_dir
        && !force
    {
        eprintln!(
            "Workspace already exists at '{}'. Use -f or --force to reinitialize.",
            existing.display()
        );
        return Ok(ExitCode::FAILURE);
    }

    let ws = initialize_workspace(&target_dir, &ws_name)?;
    println!("✓ Initialized CodeExplorer workspace '{ws_name}'");
    println!("  Root:     {}", ws.root.display());
    println!("  Database: {}", ws.db_path.display());
    println!("  Settings: {}", ws.settings_path.display());
    println!("  Queries:  {}", ws.queries_dir.display());
    println!("\nNext: run 'ce scan' to index your codebase.");
    Ok(ExitCode::SUCCESS)
}

#[cfg(windows)]
fn local_hms() -> (u16, u16, u16) {
    #[repr(C)]
    struct SystemTimeWin {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }
    unsafe extern "system" {
        fn GetLocalTime(lp_system_time: *mut SystemTimeWin);
    }
    let mut st = SystemTimeWin {
        year: 0,
        month: 0,
        day_of_week: 0,
        day: 0,
        hour: 0,
        minute: 0,
        second: 0,
        milliseconds: 0,
    };
    // SAFETY: `st` is a valid, stack-allocated, properly aligned `SYSTEMTIME` struct.
    unsafe { GetLocalTime(&mut st) };
    (st.hour, st.minute, st.second)
}

#[cfg(not(windows))]
fn local_hms() -> (u16, u16, u16) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let tod = secs % 86_400;
    ((tod / 3600) as u16, ((tod % 3600) / 60) as u16, (tod % 60) as u16)
}

pub fn format_local_hms() -> String {
    let (h, m, s) = local_hms();
    format!("{h:02}:{m:02}:{s:02}")
}
