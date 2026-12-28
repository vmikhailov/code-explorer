//! Background OS-level file watcher for `ce mcp` sessions.
//!
//! Uses `notify::RecommendedWatcher` (`ReadDirectoryChangesW` on Windows, `inotify` on Linux,
//! `FSEvents` on macOS) so idle MCP sessions use zero polling CPU while source edits are
//! incrementally re-indexed into `.ce/graph.db` after a short debounce window.

use crate::dispatcher::CodeExplorerDispatcher;
use crate::workspace::WorkspacePaths;
use ce_indexing::is_default_ignored_dir;
use ce_parser_sdk::ParserRegistry;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const POLL_TICK: Duration = Duration::from_millis(120);
const DEBOUNCE_QUIET: Duration = Duration::from_millis(300);
const DEBOUNCE_MAX_WAIT: Duration = Duration::from_millis(1500);

/// RAII guard that keeps the MCP background workspace watcher alive and shuts it down cleanly on drop.
pub struct McpWatcherGuard {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl McpWatcherGuard {
    pub(crate) fn inactive() -> Self {
        Self {
            stop: Arc::new(AtomicBool::new(true)),
            handle: None,
        }
    }

    /// Explicitly stops the background watcher thread and waits for it to exit.
    pub fn stop(mut self) {
        self.shutdown_inner();
    }

    fn shutdown_inner(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for McpWatcherGuard {
    fn drop(&mut self) {
        self.shutdown_inner();
    }
}

/// Spawns the background file watcher thread tied to `dispatcher`.
///
/// The watcher attaches automatically whenever `dispatcher` has an active indexed workspace
/// (at startup via `--workspace`, on MCP `initialize` via client roots, or after a tool call
/// binds `workspacePath` / `scan_workspace`).
pub(crate) fn spawn_mcp_watcher(dispatcher: CodeExplorerDispatcher) -> McpWatcherGuard {
    if !dispatcher.has_file_parsers() {
        return McpWatcherGuard::inactive();
    }

    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::clone(&stop);

    let builder = thread::Builder::new().name("ce-mcp-watcher".to_owned());
    let handle = builder
        .spawn(move || run_watcher_loop(dispatcher, stop_flag))
        .ok();

    McpWatcherGuard { stop, handle }
}

fn run_watcher_loop(dispatcher: CodeExplorerDispatcher, stop: Arc<AtomicBool>) {
    let mut active_target: Option<WorkspacePaths> = None;
    let mut active_watcher: Option<RecommendedWatcher> = None;
    let mut rx: Option<mpsc::Receiver<notify::Result<Event>>> = None;
    let mut first_dirty: Option<Instant> = None;
    let mut last_dirty: Option<Instant> = None;

    while !stop.load(Ordering::Relaxed) {
        // Rebind watcher whenever the active MCP workspace changes.
        let desired = dispatcher.current_watch_target();
        let needs_rebind = match (&active_target, &desired) {
            (None, Some(_)) => true,
            (Some(cur), Some(next)) => cur.root != next.root || cur.db_path != next.db_path,
            (Some(_), None) => true,
            (None, None) => false,
        };

        if needs_rebind {
            active_watcher = None;
            rx = None;
            first_dirty = None;
            last_dirty = None;
            active_target = desired.clone();

            if let Some(ref target) = active_target
                && target.root.is_dir()
            {
                let (tx, new_rx) = mpsc::channel::<notify::Result<Event>>();
                if let Ok(mut watcher) = notify::recommended_watcher(move |res| {
                    let _ = tx.send(res);
                }) && watcher
                    .watch(&target.root, RecursiveMode::Recursive)
                    .is_ok()
                {
                    active_watcher = Some(watcher);
                    rx = Some(new_rx);
                }
            }
        }

        // Wait for the next OS event (or short poll tick so stop/rebind stays responsive).
        let mut saw_relevant_event = false;
        if let Some(ref receiver) = rx {
            match receiver.recv_timeout(POLL_TICK) {
                Ok(Ok(ev)) => {
                    if let Some(ref target) = active_target
                        && should_trigger_rescan(&ev, &target.root, dispatcher.parser_registry())
                    {
                        saw_relevant_event = true;
                    }
                }
                Ok(Err(_)) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    active_watcher = None;
                    rx = None;
                }
            }

            // Drain any additional queued events in the same burst.
            if let Some(ref receiver) = rx {
                while let Ok(item) = receiver.try_recv() {
                    if let Ok(ev) = item
                        && let Some(ref target) = active_target
                        && should_trigger_rescan(&ev, &target.root, dispatcher.parser_registry())
                    {
                        saw_relevant_event = true;
                    }
                }
            }
        } else {
            thread::sleep(POLL_TICK);
        }

        if stop.load(Ordering::Relaxed) {
            break;
        }

        if saw_relevant_event {
            let now = Instant::now();
            first_dirty.get_or_insert(now);
            last_dirty = Some(now);
        }

        if let (Some(first), Some(last)) = (first_dirty, last_dirty)
            && (last.elapsed() >= DEBOUNCE_QUIET || first.elapsed() >= DEBOUNCE_MAX_WAIT)
        {
            first_dirty = None;
            last_dirty = None;
            if let Some(ref target) = active_target {
                let _ = dispatcher.refresh_workspace_if_needed(target);
            }
        }
    }

    drop(active_watcher);
}

/// Returns `true` if `event` touches at least one non-ignored source, manifest, or config file
/// inside `root`. Pure access events and `.ce/` / `.git/` / build-artifact writes are ignored.
pub(crate) fn should_trigger_rescan(
    event: &Event,
    root: &Path,
    registry: &ParserRegistry,
) -> bool {
    if matches!(event.kind, EventKind::Access(_) | EventKind::Other) {
        return false;
    }

    for path in &event.paths {
        if is_relevant_workspace_path(path, root, registry) {
            return true;
        }
    }
    false
}

fn is_relevant_workspace_path(path: &Path, root: &Path, registry: &ParserRegistry) -> bool {
    let Some(rel_path) = relative_to_root(path, root) else {
        return false;
    };

    let mut components = rel_path.components().peekable();
    let mut rel_parts: Vec<String> = Vec::new();
    while let Some(comp) = components.next() {
        let is_last = components.peek().is_none();
        match comp {
            Component::Normal(os_str) => {
                let seg = os_str.to_string_lossy();
                if !is_last {
                    // Skip hidden directories (.ce, .git, .next, ...) and default ignored dirs (node_modules, target, ...).
                    if seg.starts_with('.') || is_default_ignored_dir(&seg) {
                        return false;
                    }
                } else if seg.eq_ignore_ascii_case("graph.db")
                    || seg.eq_ignore_ascii_case("graph.db-wal")
                    || seg.eq_ignore_ascii_case("graph.db-shm")
                {
                    return false;
                }
                rel_parts.push(seg.into_owned());
            }
            Component::CurDir => {}
            _ => return false,
        }
    }

    if rel_parts.is_empty() {
        return false;
    }

    let rel = rel_parts.join("/");
    let fname = rel_parts.last().map(String::as_str).unwrap_or("");
    registry.get_for_path(&rel).is_some()
        || registry.match_manifest_parser(&rel).is_some()
        || registry.is_known_config_file(fname)
}

fn relative_to_root(path: &Path, root: &Path) -> Option<PathBuf> {
    if let Ok(rel) = path.strip_prefix(root) {
        return Some(rel.to_path_buf());
    }
    // Handle Windows verbatim `\\?\` or case differences between watcher event paths and root.
    let norm_path = strip_windows_verbatim(&path.to_string_lossy()).replace('\\', "/");
    let norm_root = strip_windows_verbatim(&root.to_string_lossy())
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_owned();
    if cfg!(windows) {
        let lp = norm_path.to_ascii_lowercase();
        let lr = norm_root.to_ascii_lowercase();
        if let Some(rest) = lp.strip_prefix(&lr)
            && let Some(stripped) = rest.strip_prefix('/')
        {
            let offset = norm_path.len() - stripped.len();
            return Some(PathBuf::from(&norm_path[offset..]));
        }
    } else if let Some(rest) = norm_path.strip_prefix(&norm_root)
        && let Some(stripped) = rest.strip_prefix('/')
    {
        return Some(PathBuf::from(stripped));
    }
    None
}

fn strip_windows_verbatim(s: &str) -> &str {
    s.strip_prefix(r"\\?\").unwrap_or(s)
}
