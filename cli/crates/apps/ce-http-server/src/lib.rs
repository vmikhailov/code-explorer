//! Zero-dependency HTTP REST + RFC 6455 WebSocket server for VS Code Extension (`ce serve`).
//!
//! Implements the exact startup handshake and REST/WebSocket protocol expected by
//! `vscode-extension/src/processManager.ts` and `serverTransport.ts`:
//! 1. Binds `127.0.0.1:<port>` (`0` for ephemeral OS port).
//! 2. Prints the single-line JSON readiness handshake to `stdout`:
//!    `{"status":"ready","port":...,"wsUrl":"ws://127.0.0.1:<port>/ws","httpUrl":"http://127.0.0.1:<port>","workspace":"...","version":"..."}`
//! 3. Serves 33 `/api/*` REST routes and `/ws` WebSocket connections with optional idle shutdown.

pub(crate) mod cluster_l5_query;
pub mod cluster_projector;
pub mod evidence;
pub mod http;
pub mod mutations;
pub mod ontology_api;
pub mod project_map;
pub mod routes;
pub mod topology;
pub mod views;
pub mod views_infra;
pub mod views_project;
pub mod websocket;

use crate::http::{HttpResponse, read_http_request};
use crate::routes::{ServerContext, dispatch_http};
use crate::websocket::handle_websocket_connection;
use ce_parser_sdk::ParserRegistry;
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Configuration for `ce serve`.
#[derive(Clone)]
pub struct HttpServerConfig {
    pub host: String,
    pub port: u16,
    pub workspace_root: PathBuf,
    pub db_path: Option<PathBuf>,
    pub idle_timeout_secs: u64,
    pub quiet: bool,
    pub version: String,
    pub parsers: Arc<ParserRegistry>,
}

impl HttpServerConfig {
    pub fn new(workspace_root: PathBuf) -> Self {
        Self {
            host: "127.0.0.1".to_owned(),
            port: 0,
            workspace_root,
            db_path: None,
            idle_timeout_secs: 0,
            quiet: false,
            version: env!("CARGO_PKG_VERSION").to_owned(),
            parsers: Arc::new(ParserRegistry::new()),
        }
    }
}

/// Handle to a background in-process HTTP + WebSocket server instance.
pub struct RunningHttpServer {
    pub port: u16,
    pub host: String,
    pub http_url: String,
    pub ws_url: String,
    pub handshake_json: serde_json::Value,
    shutdown: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<Result<(), String>>>,
}

impl RunningHttpServer {
    /// Signals graceful shutdown, pokes the accept loop, and joins the listener thread.
    pub fn stop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(format!("{}:{}", self.host, self.port));
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for RunningHttpServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Spawns the HTTP + WebSocket server on a background thread and returns immediately once bound.
pub fn spawn_http_server(config: HttpServerConfig) -> Result<RunningHttpServer, String> {
    let bind_addr = format!("{}:{}", config.host, config.port);
    let listener = TcpListener::bind(&bind_addr)
        .map_err(|e| format!("Failed to bind {bind_addr}: {e}"))?;
    let actual_port = listener
        .local_addr()
        .map_err(|e| format!("Failed to read bound port: {e}"))?
        .port();

    let http_url = format!("http://{}:{actual_port}", config.host);
    let ws_url = format!("ws://{}:{actual_port}/ws", config.host);

    let ctx = Arc::new(ServerContext {
        workspace_root: config.workspace_root.clone(),
        db_path: config.db_path.clone(),
        version: config.version.clone(),
        parsers: Arc::clone(&config.parsers),
    });

    // If an older graph.db exists (v1..v8 < v9), start in-place migration immediately
    // on a background thread while publishing live progress to /api/status and /ws.
    crate::mutations::spawn_startup_migration_if_needed(&ctx);

    let handshake_json = serde_json::json!({
        "status": "ready",
        "port": actual_port,
        "wsUrl": ws_url,
        "httpUrl": http_url,
        "workspace": ctx.workspace_root_str(),
        "version": ctx.version
    });

    let shutdown = Arc::new(AtomicBool::new(false));
    let shutdown_loop = Arc::clone(&shutdown);
    let idle_timeout_secs = config.idle_timeout_secs;

    let handle = std::thread::spawn(move || {
        run_accept_loop(listener, ctx, idle_timeout_secs, shutdown_loop)
    });

    Ok(RunningHttpServer {
        port: actual_port,
        host: config.host,
        http_url,
        ws_url,
        handshake_json,
        shutdown,
        handle: Some(handle),
    })
}

/// Runs the blocking HTTP + WebSocket server until shutdown or idle timeout.
pub fn run_http_server(config: HttpServerConfig) -> Result<(), String> {
    let quiet = config.quiet;
    let mut srv = spawn_http_server(config)?;

    // Exact JSON startup handshake expected by `vscode-extension/src/processManager.ts`.
    println!("{}", srv.handshake_json);
    let _ = std::io::stdout().flush();

    if !quiet {
        eprintln!("✓ CodeExplorer WebSocket Server running at {}", srv.ws_url);
        eprintln!("✓ REST API available at {}", srv.http_url);
    }

    if let Some(h) = srv.handle.take() {
        return h.join().map_err(|_| "Server accept thread panicked".to_owned())?;
    }
    Ok(())
}

fn run_accept_loop(
    listener: TcpListener,
    ctx: Arc<ServerContext>,
    idle_timeout_secs: u64,
    shutdown: Arc<AtomicBool>,
) -> Result<(), String> {
    let active_ws = Arc::new(AtomicUsize::new(0));
    let last_activity = Arc::new(AtomicU64::new(unix_secs()));

    if idle_timeout_secs > 0 {
        let _ = listener.set_nonblocking(true);
    }

    loop {
        if shutdown.load(Ordering::SeqCst) {
            break;
        }
        match listener.accept() {
            Ok((stream, _)) => {
                if shutdown.load(Ordering::SeqCst) {
                    break;
                }
                let _ = stream.set_nonblocking(false);
                last_activity.store(unix_secs(), Ordering::Relaxed);
                let ctx_clone = Arc::clone(&ctx);
                let ws_counter = Arc::clone(&active_ws);
                let activity = Arc::clone(&last_activity);
                std::thread::spawn(move || {
                    handle_connection(stream, ctx_clone, ws_counter, activity);
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if idle_timeout_secs > 0
                    && active_ws.load(Ordering::Relaxed) == 0
                    && unix_secs().saturating_sub(last_activity.load(Ordering::Relaxed))
                        >= idle_timeout_secs
                {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(format!("TCP accept error: {e}")),
        }
    }

    Ok(())
}

fn handle_connection(
    mut stream: TcpStream,
    ctx: Arc<ServerContext>,
    active_ws: Arc<AtomicUsize>,
    last_activity: Arc<AtomicU64>,
) {
    let Ok(Some(req)) = read_http_request(&stream) else {
        return;
    };

    if req.path == "/ws" {
        if req.is_websocket_upgrade() {
            active_ws.fetch_add(1, Ordering::Relaxed);
            let _ = handle_websocket_connection(stream, &req, &ctx);
            active_ws.fetch_sub(1, Ordering::Relaxed);
            last_activity.store(unix_secs(), Ordering::Relaxed);
        } else {
            let _ = HttpResponse::bad_request("WebSocket connection expected at /ws")
                .write_to(&mut stream);
        }
        return;
    }

    let resp = dispatch_http(&req, &ctx);
    let _ = resp.write_to(&mut stream);
    last_activity.store(unix_secs(), Ordering::Relaxed);
}

fn unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests;
