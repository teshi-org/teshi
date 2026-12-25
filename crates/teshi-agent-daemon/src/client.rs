//! Non-blocking WebSocket client for synchronous frontends (such as `teshi-tui`).

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
use teshi_core::version::BuildIdentity;
use tokio::sync::{mpsc as async_mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;

use crate::manifest::{AgentDaemonManifest, load_manifest, probe_manifest_health};
use crate::protocol::{
    AGENT_DAEMON_PROTOCOL_VERSION, ClientMessage, DaemonCommand, SequencedEvent, ServerMessage,
    SessionSnapshot, SidebarSnapshot,
};
use crate::transport::{self, CHUNK_HEADER, CLIENT_MESSAGE_BYTES, ServerMessageDecoder};

/// Inbound notifications delivered from the background WS worker to the frontend.
#[derive(Debug, Clone)]
pub enum ClientNotification {
    /// Connected and received an authoritative full snapshot.
    Snapshot {
        /// Sequence number of the snapshot.
        seq: u64,
        /// Running daemon build identity.
        daemon_build: BuildIdentity,
        /// Global sidebar ordering and flags.
        sidebar: SidebarSnapshot,
        /// All open sessions.
        sessions: Vec<SessionSnapshot>,
    },
    /// Reconnected and received missed events since `since_seq`.
    Replayed {
        /// Missed events in order.
        events: Vec<SequencedEvent>,
        /// Current daemon sequence number.
        current_seq: u64,
    },
    /// Live incremental broadcast event.
    Event(SequencedEvent),
    /// Command acknowledgement.
    Ack {
        /// Request ID returned by [`DaemonClient::send_command`].
        req_id: u64,
        /// Structured response payload.
        result: serde_json::Value,
    },
    /// Command or protocol error.
    Error {
        /// Correlated request ID, if any.
        req_id: Option<u64>,
        /// Machine-readable error code.
        code: String,
        /// Human-readable message.
        message: String,
    },
    /// Connection temporarily dropped; client is automatically reconnecting.
    Disconnected {
        /// Failure reason.
        reason: String,
    },
    /// Daemon notified clients it is shutting down cleanly.
    DaemonShuttingDown,
}

enum Outbound {
    Command {
        req_id: u64,
        operation: Option<teshi_core::diagnostics::Operation>,
        command: DaemonCommand,
    },
    UpdateContext {
        active_project_root: Option<PathBuf>,
    },
}

/// Optional client capabilities advertised during the daemon `Hello` handshake.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClientConnectOptions {
    /// Whether this client emits local terminal notifications (OSC 777) for live events.
    pub handles_terminal_notifications: bool,
}

/// Non-blocking handle to the persistent user-level agent daemon.
///
/// Dropping the handle closes the WebSocket cleanly without stopping the daemon.
pub struct DaemonClient {
    client_id: String,
    manifest: AgentDaemonManifest,
    next_req_id: AtomicU64,
    outbound_tx: async_mpsc::UnboundedSender<Outbound>,
    inbound_rx: mpsc::Receiver<ClientNotification>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl std::fmt::Debug for DaemonClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DaemonClient")
            .field("client_id", &self.client_id)
            .field("port", &self.manifest.port)
            .finish_non_exhaustive()
    }
}

impl DaemonClient {
    /// Connect to the daemon described by `manifest` on a dedicated background thread.
    ///
    /// # Errors
    /// Returns errors if the background runtime or OS thread cannot be spawned.
    pub fn connect(
        manifest: AgentDaemonManifest,
        active_project_root: Option<PathBuf>,
    ) -> Result<Self> {
        Self::connect_with_state_dir(manifest, None, active_project_root)
    }

    /// Connect to the daemon described by `manifest`, reloading `daemon.json` from `state_dir`
    /// across reconnects (e.g. after `teshi daemon restart`).
    ///
    /// # Errors
    /// Returns errors if the background runtime or OS thread cannot be spawned.
    pub fn connect_with_state_dir(
        manifest: AgentDaemonManifest,
        state_dir: Option<PathBuf>,
        active_project_root: Option<PathBuf>,
    ) -> Result<Self> {
        Self::connect_with_options(
            manifest,
            state_dir,
            active_project_root,
            ClientConnectOptions::default(),
        )
    }

    /// Connect to the daemon described by `manifest` with explicit client capability options.
    ///
    /// # Errors
    /// Returns errors if the background runtime or OS thread cannot be spawned.
    pub fn connect_with_options(
        manifest: AgentDaemonManifest,
        state_dir: Option<PathBuf>,
        active_project_root: Option<PathBuf>,
        options: ClientConnectOptions,
    ) -> Result<Self> {
        let client_id = format!("tui-{}", uuid::Uuid::new_v4().simple());
        let (outbound_tx, outbound_rx) = async_mpsc::unbounded_channel();
        let (inbound_tx, inbound_rx) = mpsc::channel();
        let (shutdown_tx, shutdown_rx) = oneshot::channel();

        let worker_client_id = client_id.clone();
        let worker_manifest = manifest.clone();
        let worker = thread::Builder::new()
            .name("teshi-daemon-client".into())
            .spawn(move || {
                let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                runtime.block_on(run_client_loop(
                    worker_client_id,
                    worker_manifest,
                    state_dir,
                    active_project_root,
                    options,
                    outbound_rx,
                    inbound_tx,
                    shutdown_rx,
                ));
            })
            .context("spawn daemon client thread")?;

        Ok(Self {
            client_id,
            manifest,
            next_req_id: AtomicU64::new(1),
            outbound_tx,
            inbound_rx,
            shutdown_tx: Some(shutdown_tx),
            worker: Some(worker),
        })
    }

    /// Unique client identifier used in daemon handshakes and tool claims.
    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    /// Manifest of the daemon this client is connected to.
    pub fn manifest(&self) -> &AgentDaemonManifest {
        &self.manifest
    }

    /// Enqueue a command to be sent to the daemon. Returns the assigned `req_id`.
    pub fn send_command(&self, command: DaemonCommand) -> u64 {
        let req_id = self.next_req_id.fetch_add(1, Ordering::Relaxed);
        let operation = teshi_core::diagnostics::Operation::current();
        if self
            .outbound_tx
            .send(Outbound::Command {
                req_id,
                operation,
                command,
            })
            .is_err()
            && let Some(op) = operation
        {
            op.record(
                "tui",
                "daemon_transport",
                "failed",
                serde_json::json!({"error_code":"connection_closed"}),
            );
        }
        req_id
    }

    /// Notify the daemon when the frontend switches its active project root.
    pub fn update_project_context(&self, active_project_root: Option<PathBuf>) {
        let _ = self.outbound_tx.send(Outbound::UpdateContext {
            active_project_root,
        });
    }

    /// Non-blocking poll for the next inbound notification.
    pub fn try_recv(&self) -> Option<ClientNotification> {
        self.inbound_rx.try_recv().ok()
    }

    /// Blocking wait for the next inbound notification up to `timeout` (useful at startup/tests).
    pub fn recv_timeout(&self, timeout: Duration) -> Option<ClientNotification> {
        self.inbound_rx.recv_timeout(timeout).ok()
    }
}

impl Drop for DaemonClient {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_client_loop(
    client_id: String,
    mut manifest: AgentDaemonManifest,
    state_dir: Option<PathBuf>,
    mut active_project_root: Option<PathBuf>,
    options: ClientConnectOptions,
    mut outbound_rx: async_mpsc::UnboundedReceiver<Outbound>,
    inbound_tx: mpsc::Sender<ClientNotification>,
    mut shutdown_rx: oneshot::Receiver<()>,
) {
    let mut last_seq: Option<u64> = None;
    let mut backoff = Duration::from_millis(200);
    let mut first_attempt = true;

    loop {
        if shutdown_rx.try_recv().is_ok() {
            return;
        }

        // The health probe uses `reqwest::blocking`, which panics when driven from
        // inside a Tokio runtime, so it must run on the blocking pool.
        let fresh_manifest = match state_dir.clone() {
            Some(dir) if !first_attempt => {
                let probe = tokio::task::spawn_blocking(move || {
                    let fresh = load_manifest(&dir)?;
                    let health = probe_manifest_health(&fresh)?;
                    (health.protocol_version == AGENT_DAEMON_PROTOCOL_VERSION).then_some(fresh)
                });
                tokio::select! {
                    _ = &mut shutdown_rx => return,
                    probed = probe => probed.ok().flatten(),
                }
            }
            _ => None,
        };
        if let Some(fresh) = fresh_manifest {
            if fresh.pid != manifest.pid
                || fresh.started != manifest.started
                || fresh.port != manifest.port
            {
                last_seq = None;
            }
            manifest = fresh;
        }
        first_attempt = false;

        let url = format!("ws://127.0.0.1:{}/ws/v1/client", manifest.port);
        let mut request = match url.as_str().into_client_request() {
            Ok(req) => req,
            Err(err) => {
                let _ = inbound_tx.send(ClientNotification::Disconnected {
                    reason: err.to_string(),
                });
                return;
            }
        };
        let auth_val = format!("Bearer {}", manifest.token);
        if let Ok(header_val) = auth_val.parse() {
            request.headers_mut().insert("Authorization", header_val);
        }

        request
            .headers_mut()
            .insert(CHUNK_HEADER, HeaderValue::from_static("1"));
        let connect_result = tokio::select! {
            _ = &mut shutdown_rx => return,
            res = transport::connect(request) => res,
        };

        let (ws_stream, _) = match connect_result {
            Ok(pair) => pair,
            Err(err) => {
                let _ = inbound_tx.send(ClientNotification::Disconnected {
                    reason: err.to_string(),
                });
                tokio::select! {
                    _ = &mut shutdown_rx => return,
                    _ = tokio::time::sleep(backoff) => {}
                }
                backoff = (backoff * 2).min(Duration::from_secs(2));
                continue;
            }
        };

        let (mut sink, mut stream) = ws_stream.split();
        let hello = ClientMessage::Hello {
            client_id: client_id.clone(),
            protocol_version: AGENT_DAEMON_PROTOCOL_VERSION,
            build_identity: teshi_core::version::build_identity(),
            active_project_root: active_project_root.clone(),
            since_seq: last_seq,
            handles_terminal_notifications: options.handles_terminal_notifications,
        };
        let Ok(hello_json) = serde_json::to_string(&hello) else {
            return;
        };
        if sink.send(Message::Text(hello_json)).await.is_err() {
            continue;
        }

        let mut daemon_shutting_down = false;
        let mut disconnect_reason = None;
        let mut decoder = ServerMessageDecoder::default();

        loop {
            tokio::select! {
                _ = &mut shutdown_rx => {
                    let _ = sink.send(Message::Close(None)).await;
                    return;
                }
                outbound = outbound_rx.recv() => {
                    let Some(outbound) = outbound else {
                        let _ = sink.send(Message::Close(None)).await;
                        return;
                    };
                    let msg = match outbound {
                        Outbound::Command { req_id, operation, command } => ClientMessage::Request { req_id, operation, command },
                        Outbound::UpdateContext { active_project_root: next } => {
                            active_project_root = next.clone();
                            ClientMessage::UpdateContext { active_project_root: next }
                        }
                    };
                    if let Ok(text) = serde_json::to_string(&msg) {
                        if text.len() > CLIENT_MESSAGE_BYTES {
                            let req_id = match msg {
                                ClientMessage::Request { req_id, .. } => Some(req_id),
                                _ => None,
                            };
                            let _ = inbound_tx.send(ClientNotification::Error {
                                req_id,
                                code: "message_too_large".into(),
                                message: format!("Agent daemon request exceeds {CLIENT_MESSAGE_BYTES} bytes"),
                            });
                        } else if sink.send(Message::Text(text)).await.is_err() {
                            break;
                        }
                    }
                }
                frame = stream.next() => {
                    let decoded = match frame {
                        Some(Ok(Message::Text(text))) => decoder.text(text.as_ref()).map(Some),
                        Some(Ok(Message::Binary(bytes))) => decoder.binary(&bytes),
                        Some(Ok(Message::Ping(payload))) => {
                            let _ = sink.send(Message::Pong(payload)).await;
                            continue;
                        }
                        Some(Ok(Message::Close(_))) | None => break,
                        Some(Err(err)) => {
                            disconnect_reason = Some(err.to_string());
                            break;
                        }
                        _ => continue,
                    };
                    match decoded {
                        Ok(Some(server_msg)) => {
                            backoff = Duration::from_millis(200);
                            let notif = match server_msg {
                                ServerMessage::FullSnapshot {
                                    seq,
                                    daemon_build,
                                    sidebar,
                                    sessions,
                                    ..
                                } => {
                                    last_seq = Some(seq);
                                    ClientNotification::Snapshot {
                                        seq,
                                        daemon_build,
                                        sidebar,
                                        sessions,
                                    }
                                }
                                ServerMessage::Replay { events, current_seq } => {
                                    last_seq = Some(current_seq);
                                    ClientNotification::Replayed { events, current_seq }
                                }
                                ServerMessage::Event(evt) => {
                                    last_seq = Some(evt.seq);
                                    ClientNotification::Event(evt)
                                }
                                ServerMessage::Ack { req_id, result } => {
                                    ClientNotification::Ack { req_id, result }
                                }
                                ServerMessage::Error { req_id, code, message } => {
                                    ClientNotification::Error { req_id, code, message }
                                }
                                ServerMessage::ShuttingDown => {
                                    daemon_shutting_down = true;
                                    ClientNotification::DaemonShuttingDown
                                }
                            };
                            if inbound_tx.send(notif).is_err() {
                                return;
                            }
                            if daemon_shutting_down {
                                break;
                            }
                        }
                        Ok(None) => {}
                        Err(err) => {
                            disconnect_reason = Some(format!("{err:#}"));
                            break;
                        }
                    }
                }
            }
        }

        if daemon_shutting_down {
            // Wait slightly longer before attempting reconnect in case the user ran `teshi daemon restart`.
            tokio::select! {
                _ = &mut shutdown_rx => return,
                _ = tokio::time::sleep(Duration::from_secs(1)) => {}
            }
        } else {
            let _ = inbound_tx.send(ClientNotification::Disconnected {
                reason: disconnect_reason.unwrap_or_else(|| "connection closed".into()),
            });
            tokio::select! {
                _ = &mut shutdown_rx => return,
                _ = tokio::time::sleep(backoff) => {}
            }
            backoff = (backoff * 2).min(Duration::from_secs(2));
        }
    }
}
