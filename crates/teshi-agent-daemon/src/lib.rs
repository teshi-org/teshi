//! Persistent user-level daemon hosting Teshi agent runtimes and multi-client session sync.

pub mod client;
pub mod manager;
pub mod manifest;
mod notify;
pub mod protocol;
pub mod server;
pub mod tool_host;
mod transport;

pub use client::{ClientConnectOptions, ClientNotification, DaemonClient};
pub use manifest::{
    AGENT_DAEMON_DIR_ENV, AgentDaemonManifest, ConnectedEndpoint, STANDALONE_ENV, agent_daemon_dir,
    daemon_process_alive, ensure_agent_daemon, ensure_agent_daemon_with_exe, generate_token,
    is_standalone_env, load_manifest, log_path, manifest_path, probe_manifest_health,
    query_daemon_status, remove_manifest_if_matches, save_manifest, spawn_agent_daemon_background,
    spawn_agent_daemon_with_exe, stop_agent_daemon,
};
pub use protocol::{
    AGENT_DAEMON_PROTOCOL_VERSION, ClientMessage, DaemonCommand, DaemonEvent, DaemonHealthResponse,
    DaemonSessionSummary, DaemonStatusResponse, PendingFileChangeView, PendingHostToolView,
    PendingPermissionView, SequencedEvent, ServerMessage, SessionSnapshot, SessionStatus,
    SidebarSnapshot, UiHint, WireChatMessage, WireContentBlock,
};
pub use server::{AgentDaemonInternalOptions, run_agent_daemon_internal, serve_with_listener};
