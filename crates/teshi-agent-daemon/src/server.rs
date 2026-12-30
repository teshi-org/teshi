//! Axum HTTP and WebSocket server for the persistent user-level agent daemon.
mod personal;

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use clap::Parser;
use futures_util::{SinkExt, StreamExt};
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;

use crate::manager::SessionManager;
use crate::manifest::{
    AgentDaemonManifest, current_process_identity, ensure_private_dir, generate_token, log_path,
    remove_manifest_if_matches, save_manifest,
};
use crate::protocol::{
    AGENT_DAEMON_PROTOCOL_VERSION, ClientMessage, DaemonHealthResponse, ServerMessage,
};
use crate::transport::{
    CHUNK_HEADER, CHUNK_PAYLOAD_BYTES, CLIENT_MESSAGE_BYTES, LEGACY_MESSAGE_BYTES, chunk,
};

/// Internal CLI options for `teshi --agent-daemon-internal`.
#[derive(Debug, Parser)]
pub struct AgentDaemonInternalOptions {
    /// Hidden flag selecting the user-level agent daemon server mode.
    #[arg(long, hide = true)]
    pub agent_daemon_internal: bool,
    /// User-level state directory for `daemon.json` and logs.
    #[arg(long)]
    pub state_dir: PathBuf,
    /// Loopback TCP port to bind (`0` lets the OS pick an available port).
    #[arg(long, default_value_t = 0)]
    pub port: u16,
}

#[derive(Clone)]
struct ServerState {
    personal: Arc<personal::Access>,
    manager: Arc<AsyncMutex<SessionManager>>,
    token: String,
    shutdown: CancellationToken,
    process_endpoint: Option<teshi_update::processes::DaemonEndpoint>,
    /// Process start time used by `/health` so the probe never waits on the manager lock.
    started_at: Instant,
}

const MAX_DAEMON_LOG_BYTES: u64 = 5 * 1024 * 1024;

fn rotate_log_if_needed(path: &std::path::Path) {
    if let Ok(meta) = std::fs::metadata(path)
        && meta.len() >= MAX_DAEMON_LOG_BYTES
    {
        let backup = path.with_extension("log.1");
        let _ = std::fs::remove_file(&backup);
        let _ = std::fs::rename(path, &backup);
    }
}

/// Entry point for the detached `--agent-daemon-internal` process.
///
/// Binds loopback TCP, writes `daemon.json`, registers with `teshi-update`,
/// and runs until explicitly shut down via `/api/v1/shutdown` or OS signal.
///
/// # Errors
/// Returns binding, manifest, or server errors.
pub async fn run_agent_daemon_internal(opts: AgentDaemonInternalOptions) -> Result<()> {
    ensure_private_dir(&opts.state_dir)?;
    let log_file_path = log_path(&opts.state_dir);
    rotate_log_if_needed(&log_file_path);
    let log_file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_file_path)
        .ok();
    if let Some(file) = log_file {
        let _ = tracing_subscriber::fmt()
            .with_writer(std::sync::Mutex::new(file))
            .with_env_filter("info")
            .try_init();
    } else {
        let _ = tracing_subscriber::fmt().with_env_filter("info").try_init();
    }

    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), opts.port);
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .context("bind user agent daemon listener")?;
    let bound_port = listener.local_addr()?.port();
    let token = generate_token()?;
    let process_start = current_process_identity()?.map(|p| p.started);
    let manifest = AgentDaemonManifest {
        pid: std::process::id(),
        port: bound_port,
        started: chrono::Utc::now(),
        process_start,
        token: token.clone(),
        protocol_version: AGENT_DAEMON_PROTOCOL_VERSION,
        build_identity: teshi_core::version::build_identity(),
    };

    let _update_registration = teshi_update::processes::register_daemon(bound_port, None)?;
    save_manifest(&opts.state_dir, &manifest)?;
    tracing::info!(
        port = bound_port,
        pid = manifest.pid,
        "user agent daemon listening"
    );

    let result = serve_with_listener_internal(listener, token, None, true).await;

    if let Err(err) = remove_manifest_if_matches(&opts.state_dir, &manifest) {
        if result.is_ok() {
            return Err(err);
        }
        tracing::warn!(error = %err, "failed to clean up agent daemon manifest after server error");
    }
    result
}

/// Run the HTTP/WebSocket daemon server on an already-bound loopback listener.
///
/// Pass `external_shutdown` in tests to coordinate deterministic shutdown.
/// OS desktop notifications remain disabled in this test-friendly entry point;
/// the detached user daemon ([`run_agent_daemon_internal`]) enables them.
///
/// # Errors
/// Returns Axum serve errors.
pub async fn serve_with_listener(
    listener: tokio::net::TcpListener,
    token: String,
    external_shutdown: Option<CancellationToken>,
) -> Result<()> {
    serve_with_listener_internal(listener, token, external_shutdown, false).await
}

async fn serve_with_listener_internal(
    listener: tokio::net::TcpListener,
    token: String,
    external_shutdown: Option<CancellationToken>,
    enable_desktop_notifications: bool,
) -> Result<()> {
    let port = listener.local_addr()?.port();
    let mut session_manager = SessionManager::new(port);
    if enable_desktop_notifications {
        session_manager.enable_desktop_notifications();
    }
    let manager = Arc::new(AsyncMutex::new(session_manager));
    let shutdown = external_shutdown.unwrap_or_default();
    let process_endpoint = teshi_update::processes::inspect(std::process::id())
        .ok()
        .flatten()
        .map(|process| teshi_update::processes::DaemonEndpoint {
            process,
            port,
            project_root: None,
        });

    let state = ServerState {
        personal: Arc::new(personal::Access::new(port)),
        manager: Arc::clone(&manager),
        token,
        shutdown: shutdown.clone(),
        process_endpoint,
        started_at: Instant::now(),
    };

    // Endpoints required by `teshi_update::processes::request_daemon_shutdown` use
    // process generation verification (`X-Teshi-Process-Pid` + `X-Teshi-Process-Start`)
    // instead of the bearer token, which the updater does not possess.
    let update_routes = Router::new()
        .route("/api/v1/daemon/process", get(api_daemon_process))
        .route("/api/v1/daemon/shutdown", post(api_daemon_shutdown));

    let protected_routes = Router::new()
        .route("/api/v1/health", get(api_health))
        .route("/api/v1/status", get(api_status))
        .route("/api/v1/shutdown", post(api_shutdown))
        .route("/ws/v1/client", get(ws_client))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_bearer,
        ));

    let app = Router::new()
        .merge(personal::routes())
        .merge(update_routes)
        .merge(protected_routes)
        .with_state(state);

    // Background 25ms tick loop driving all agent backends, host tools, and persistence.
    let tick_manager = Arc::clone(&manager);
    let tick_shutdown = shutdown.clone();
    let tick_task = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(25));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = tick_shutdown.cancelled() => break,
                _ = interval.tick() => {
                    let mut manager = tick_manager.lock().await;
                    // A panic here would end the only task advancing every session while
                    // `/health` keeps reporting success, so contain it and keep ticking.
                    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        manager.poll_tick();
                    }));
                    if outcome.is_err() {
                        tracing::error!("agent daemon tick panicked; continuing with next tick");
                    }
                }
            }
        }
    });

    // Listen for Ctrl+C / SIGTERM (no idle timeout — daemon persists until explicit stop).
    let sig_shutdown = shutdown.clone();
    tokio::spawn(async move {
        wait_for_termination_signal().await;
        sig_shutdown.cancel();
    });

    let serve_result = axum::serve(listener, app)
        .with_graceful_shutdown({
            let shutdown = shutdown.clone();
            async move { shutdown.cancelled().await }
        })
        .await;

    shutdown.cancel();
    let _ = tick_task.await;
    manager.lock().await.shutdown_all();
    serve_result.map_err(Into::into)
}

async fn wait_for_termination_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm = signal(SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async {
                if let Some(s) = sigterm.as_mut() {
                    s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

async fn require_bearer(
    State(state): State<ServerState>,
    request: Request,
    next: Next,
) -> Response {
    let authorized = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|provided| constant_time_eq(provided.as_bytes(), state.token.as_bytes()));
    if authorized {
        next.run(request).await
    } else {
        StatusCode::UNAUTHORIZED.into_response()
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0_u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

async fn api_health(State(state): State<ServerState>) -> Json<DaemonHealthResponse> {
    // Health must not take the session-manager lock: `ensure_agent_daemon` treats an
    // 800ms timeout as "daemon is dead" and would otherwise spawn a second writer.
    Json(DaemonHealthResponse {
        protocol_version: AGENT_DAEMON_PROTOCOL_VERSION,
        build_identity: teshi_core::version::build_identity(),
        pid: std::process::id(),
        uptime_secs: state.started_at.elapsed().as_secs(),
    })
}

async fn api_status(State(state): State<ServerState>) -> impl IntoResponse {
    let status = state.manager.lock().await.status_response();
    Json(status)
}

async fn api_shutdown(State(state): State<ServerState>) -> impl IntoResponse {
    state.shutdown.cancel();
    (
        StatusCode::OK,
        Json(serde_json::json!({ "shutting_down": true })),
    )
}

async fn api_daemon_process(State(state): State<ServerState>) -> impl IntoResponse {
    match &state.process_endpoint {
        Some(endpoint) => Json(endpoint.clone()).into_response(),
        None => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

async fn api_daemon_shutdown(State(state): State<ServerState>, headers: HeaderMap) -> StatusCode {
    let Some(endpoint) = &state.process_endpoint else {
        return StatusCode::CONFLICT;
    };
    let pid = headers
        .get("x-teshi-process-pid")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u32>().ok());
    let started = headers
        .get("x-teshi-process-start")
        .and_then(|value| value.to_str().ok());
    if pid != Some(endpoint.process.pid) || started != Some(endpoint.process.started.as_str()) {
        return StatusCode::CONFLICT;
    }
    state.shutdown.cancel();
    StatusCode::OK
}

async fn ws_client(
    State(state): State<ServerState>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let chunked = headers.get(CHUNK_HEADER).is_some_and(|value| value == "1");
    ws.max_message_size(LEGACY_MESSAGE_BYTES)
        .max_frame_size(CLIENT_MESSAGE_BYTES)
        .on_upgrade(move |socket| handle_client_socket(state, socket, chunked))
}

struct ServerSender {
    sink: futures_util::stream::SplitSink<WebSocket, Message>,
    chunked: bool,
}

impl ServerSender {
    async fn send(&mut self, msg: &ServerMessage) -> bool {
        let Ok(text) = serde_json::to_string(msg) else {
            return false;
        };
        self.send_serialized(text).await
    }

    /// Offload large snapshot serialization so `/api/v1/health` and other
    /// clients are not starved on the Tokio worker thread.
    async fn send_owned(&mut self, msg: ServerMessage) -> bool {
        let Ok(Ok(text)) = tokio::task::spawn_blocking(move || serde_json::to_string(&msg)).await
        else {
            return false;
        };
        self.send_serialized(text).await
    }

    async fn send_serialized(&mut self, text: String) -> bool {
        if !self.chunked || text.len() <= CHUNK_PAYLOAD_BYTES {
            return self.sink.send(Message::Text(text.into())).await.is_ok();
        }
        let mut chunks = text.as_bytes().chunks(CHUNK_PAYLOAD_BYTES).peekable();
        while let Some(payload) = chunks.next() {
            let frame = chunk(payload, chunks.peek().is_none());
            if self.sink.send(Message::Binary(frame.into())).await.is_err() {
                return false;
            }
        }
        true
    }
}

async fn handle_client_socket(state: ServerState, socket: WebSocket, chunked: bool) {
    let (sink, mut stream) = socket.split();
    let mut sender = ServerSender { sink, chunked };

    // First frame must be ClientMessage::Hello within 5s.
    let hello_frame = match tokio::time::timeout(Duration::from_secs(5), stream.next()).await {
        Ok(Some(Ok(Message::Text(text)))) => serde_json::from_str::<ClientMessage>(text.as_ref()),
        _ => return,
    };
    let Ok(ClientMessage::Hello {
        client_id,
        protocol_version,
        active_project_root,
        since_seq,
        handles_terminal_notifications,
        ..
    }) = hello_frame
    else {
        let _ = sender
            .send(&ServerMessage::Error {
                req_id: None,
                code: "handshake_required".into(),
                message: "first WebSocket frame must be ClientMessage::Hello".into(),
            })
            .await;
        return;
    };

    if protocol_version != AGENT_DAEMON_PROTOCOL_VERSION {
        let _ = sender.send(
            &ServerMessage::Error {
                req_id: None,
                code: "incompatible_protocol".into(),
                message: format!(
                    "daemon speaks protocol v{AGENT_DAEMON_PROTOCOL_VERSION}, client requested v{protocol_version}"
                ),
            },
        )
        .await;
        return;
    }

    let conn_id = uuid::Uuid::new_v4().simple().to_string();
    // Subscribe BEFORE taking the snapshot so no event between snapshot and stream is missed.
    let (mut events_rx, initial_msg) = {
        let mut mgr = state.manager.lock().await;
        let rx = mgr.subscribe();
        let initial = mgr.register_client(
            conn_id.clone(),
            client_id.clone(),
            active_project_root,
            since_seq,
            handles_terminal_notifications,
        );
        (rx, initial)
    };
    let initial_seq = match &initial_msg {
        ServerMessage::FullSnapshot { seq, .. } => *seq,
        ServerMessage::Replay { current_seq, .. } => *current_seq,
        _ => 0,
    };
    if !sender.send_owned(initial_msg).await {
        state.manager.lock().await.unregister_client(&conn_id);
        return;
    }

    let mut last_sent_seq = initial_seq;

    loop {
        tokio::select! {
            _ = state.shutdown.cancelled() => {
                let _ = sender.send(&ServerMessage::ShuttingDown).await;
                break;
            }
            broadcast = events_rx.recv() => {
                match broadcast {
                    Ok(evt) => {
                        if evt.seq <= last_sent_seq {
                            continue;
                        }
                        last_sent_seq = evt.seq;
                        if !sender.send(&ServerMessage::Event(evt)).await {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let snap = state.manager.lock().await.full_snapshot();
                        if let ServerMessage::FullSnapshot { seq, .. } = &snap {
                            last_sent_seq = *seq;
                        }
                        if !sender.send_owned(snap).await {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            incoming = stream.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        match serde_json::from_str::<ClientMessage>(text.as_ref()) {
                            Ok(ClientMessage::UpdateContext { active_project_root }) => {
                                state
                                    .manager
                                    .lock()
                                    .await
                                    .update_client_context(&conn_id, active_project_root);
                            }
                            Ok(ClientMessage::Request { req_id, operation, command }) => {
                                let mut manager = state.manager.lock().await;
                                let outcome = match operation {
                                    Some(op) => op.enter(|| manager.handle_command(&client_id, command)),
                                    None => manager.handle_command(&client_id, command),
                                };
                                drop(manager);
                                let reply = match outcome {
                                    Ok(result) => ServerMessage::Ack { req_id, result },
                                    Err(err) => {
                                        tracing::warn!(req_id, error = %err, "agent daemon command failed");
                                        ServerMessage::Error {
                                            req_id: Some(req_id),
                                            code: "command_failed".into(),
                                            message: match operation {
                                                Some(op) => format!("{err} [diagnostics {}]", op.operation_id),
                                                None => err.to_string(),
                                            },
                                        }
                                    }
                                };
                                if !sender.send(&reply).await {
                                    break;
                                }
                            }
                            Ok(ClientMessage::Hello { .. }) => {
                                let _ = sender.send(
                                    &ServerMessage::Error {
                                        req_id: None,
                                        code: "duplicate_hello".into(),
                                        message: "Hello already completed".into(),
                                    },
                                ).await;
                            }
                            Err(err) => {
                                let _ = sender.send(
                                    &ServerMessage::Error {
                                        req_id: None,
                                        code: "invalid_message".into(),
                                        message: err.to_string(),
                                    },
                                ).await;
                            }
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        let _ = sender.sink.send(Message::Pong(payload)).await;
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(_)) => break,
                    _ => {}
                }
            }
        }
    }

    state.manager.lock().await.unregister_client(&conn_id);
}
