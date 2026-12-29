//! Wire protocol DTOs shared by the user-level agent daemon and its clients.

use std::path::PathBuf;

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use teshi_acp::PermissionPolicy;
use teshi_agent::approval::ApprovalMode;
use teshi_agent::backend::{AcpPlanEntry, AcpSlashCommand, AgentBackendKind, PermissionChoice};
use teshi_agent_runtime::{AcpControls, AiChatMessage};
use teshi_core::llm::{
    ChatMessage, ContentBlock, ImageSource, MessageContent, ToolCall, ToolDefinition,
};
use teshi_core::version::BuildIdentity;

/// Current wire protocol version spoken between the user-level agent daemon and clients.
pub const AGENT_DAEMON_PROTOCOL_VERSION: u32 = 1;

/// Health response returned by `GET /api/v1/health`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DaemonHealthResponse {
    /// Wire protocol version supported by the daemon.
    pub protocol_version: u32,
    /// Build identity of the running daemon binary.
    pub build_identity: BuildIdentity,
    /// OS PID of the daemon process.
    pub pid: u32,
    /// Seconds elapsed since daemon start.
    pub uptime_secs: u64,
}

/// Summary of one managed session returned by `GET /api/v1/status`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DaemonSessionSummary {
    /// Stable session identifier.
    pub id: String,
    /// Human-readable display title.
    pub title: String,
    /// Active backend kind (`acp` or `native`).
    pub backend_kind: AgentBackendKind,
    /// Selected ACP agent ID, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp_agent_id: Option<String>,
    /// Current runtime execution status.
    pub status: SessionStatus,
    /// Whether this conversation is waiting on a manual ACP permission decision.
    pub has_pending_permission: bool,
    /// Whether this conversation is waiting on a manual file-change approval.
    #[serde(default)]
    pub has_pending_file_change: bool,
    /// Whether this conversation is waiting on a host tool callback.
    pub has_pending_host_tool: bool,
    /// Number of queued follow-up prompts waiting behind the current turn.
    pub queued_count: usize,
    /// Bound workspace/project directory, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<PathBuf>,
    /// Whether the session is archived as settled in the sidebar.
    pub settled: bool,
}

/// Detailed daemon status returned by `GET /api/v1/status`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DaemonStatusResponse {
    /// Wire protocol version.
    pub protocol_version: u32,
    /// Build identity of the running daemon binary.
    pub build_identity: BuildIdentity,
    /// OS PID of the daemon process.
    pub pid: u32,
    /// Loopback TCP port bound by the daemon.
    pub port: u16,
    /// Seconds elapsed since daemon start.
    pub uptime_secs: u64,
    /// Number of currently connected WebSocket clients.
    pub connected_clients: usize,
    /// Number of active ACP connections in the shared pool.
    pub active_acp_connections: usize,
    /// Number of idle standby ACP connections in the shared pool.
    pub idle_acp_connections: usize,
    /// Summaries of open managed sessions.
    pub sessions: Vec<DaemonSessionSummary>,
}

/// High-level runtime status of a managed conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    /// Ready for user input.
    Idle,
    /// Connecting/initializing an external ACP agent.
    Connecting,
    /// Actively executing a turn.
    Running,
    /// Parked awaiting a manual ACP permission response.
    WaitingForPermission,
    /// Parked awaiting a manual file-change diff approval.
    WaitingForFileApproval,
    /// Parked awaiting a client host-tool execution result.
    WaitingForHostTool,
    /// Most recent turn or connection failed.
    Error,
}

impl SessionStatus {
    /// Returns `true` when closing this session would interrupt live work.
    pub const fn is_active(self) -> bool {
        matches!(
            self,
            Self::Connecting
                | Self::Running
                | Self::WaitingForPermission
                | Self::WaitingForFileApproval
                | Self::WaitingForHostTool
        )
    }
}

/// A parked ACP `session/request_permission` prompt awaiting any client's answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingPermissionView {
    /// Tool identity and execution targets from the permission request.
    #[serde(default)]
    pub summary: String,
    /// Request ID scoped to the active backend.
    pub request_id: u64,
    /// Options offered by the external ACP agent.
    pub options: Vec<PermissionChoice>,
}

/// A headless file mutation proposed by an agent tool awaiting manual user approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingFileChangeView {
    /// Correlated tool call identifier (`teshi-mcp-...` or LLM tool call ID).
    pub call_id: String,
    /// Human-readable summary of the proposed edit.
    pub description: String,
    /// Project-relative path to the affected file.
    pub file_path: String,
    /// Absolute path on disk where the file will be written if approved.
    pub absolute_path: PathBuf,
    /// Owning project root directory.
    pub project_root: PathBuf,
    /// Whether approving this change creates a brand-new file.
    pub is_new_file: bool,
    /// File contents before the change (empty for new files).
    pub old_content: String,
    /// Proposed file contents after the change.
    pub new_content: String,
}

/// Pure UI view hints broadcast by headless tools to attached clients.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UiHint {
    /// Highlight MindMap nodes whose step text contains `step_contains` in `color`.
    HighlightMindmapNodes {
        /// Substring matched against step text.
        step_contains: String,
        /// Named color (e.g. `red`, `green`, `yellow`, `blue`, `cyan`, `magenta`).
        color: String,
    },
    /// Filter MindMap nodes by scenario/feature name substring.
    FilterMindmapByName {
        /// Substring matched against scenario/feature names.
        value: String,
    },
    /// Clear active MindMap filters and highlights.
    ClearMindmapFilter,
}

/// A host tool call waiting to be claimed and executed by an attached client.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingHostToolView {
    /// Unique call identifier (`teshi-mcp-...` or LLM tool call ID).
    pub call_id: String,
    /// Project root the conversation is bound to, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_root: Option<PathBuf>,
    /// Tool call payload to execute.
    pub call: ToolCall,
    /// Client ID currently executing this tool call, if claimed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claimed_by: Option<String>,
}

/// JSON-serializable content block for multimodal prompts sent over the daemon WebSocket.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WireContentBlock {
    /// Plain text segment.
    Text {
        /// UTF-8 text content.
        text: String,
    },
    /// Remote image URL.
    ImageUrl {
        /// Image URL.
        url: String,
    },
    /// Base64-encoded inline image bytes.
    ImageData {
        /// MIME type (e.g. `image/png`).
        media_type: String,
        /// Base64-encoded image bytes.
        data_base64: String,
    },
}

/// JSON-serializable projected chat message sent to the daemon on `SendPrompt`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireChatMessage {
    /// Role (`"user"`, `"assistant"`, `"system"`, or `"tool"`).
    pub role: String,
    /// Plain text content (when multimodal blocks are absent).
    #[serde(default)]
    pub text: String,
    /// Optional multimodal content blocks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocks: Vec<WireContentBlock>,
    /// Optional tool calls attached to an assistant message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCall>>,
    /// Optional tool call ID for `role: "tool"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// Optional reasoning chain preserved across tool-call turns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_content: Option<String>,
}

impl WireChatMessage {
    /// Convert a core [`ChatMessage`] into its wire-safe representation.
    pub fn from_chat_message(msg: &ChatMessage) -> Self {
        let (text, blocks) = match &msg.content {
            MessageContent::Text(s) => (s.clone(), Vec::new()),
            MessageContent::Blocks(items) => {
                let encoded = items
                    .iter()
                    .map(|block| match block {
                        ContentBlock::Text { text } => {
                            WireContentBlock::Text { text: text.clone() }
                        }
                        ContentBlock::Image {
                            source: ImageSource::Url(url),
                        } => WireContentBlock::ImageUrl { url: url.clone() },
                        ContentBlock::Image {
                            source: ImageSource::Data { media_type, data },
                        } => WireContentBlock::ImageData {
                            media_type: media_type.clone(),
                            data_base64: base64::engine::general_purpose::STANDARD.encode(data),
                        },
                    })
                    .collect();
                (String::new(), encoded)
            }
        };
        Self {
            role: msg.role.clone(),
            text,
            blocks,
            tool_calls: msg.tool_calls.clone(),
            tool_call_id: msg.tool_call_id.clone(),
            reasoning_content: msg.reasoning_content.clone(),
        }
    }

    /// Convert back into a core [`ChatMessage`].
    pub fn into_chat_message(self) -> ChatMessage {
        let content = if self.blocks.is_empty() {
            MessageContent::Text(self.text)
        } else {
            let blocks = self
                .blocks
                .into_iter()
                .filter_map(|block| match block {
                    WireContentBlock::Text { text } => Some(ContentBlock::Text { text }),
                    WireContentBlock::ImageUrl { url } => Some(ContentBlock::Image {
                        source: ImageSource::Url(url),
                    }),
                    WireContentBlock::ImageData {
                        media_type,
                        data_base64,
                    } => base64::engine::general_purpose::STANDARD
                        .decode(data_base64)
                        .ok()
                        .map(|bytes| ContentBlock::Image {
                            source: ImageSource::Data {
                                media_type,
                                data: Arc::from(bytes),
                            },
                        }),
                })
                .collect();
            MessageContent::Blocks(blocks)
        };
        ChatMessage {
            role: self.role,
            content,
            tool_calls: self.tool_calls,
            tool_call_id: self.tool_call_id,
            reasoning_content: self.reasoning_content,
        }
    }
}

/// Complete mirrorable state of one managed session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionSnapshot {
    /// Stable conversation identifier matching `sessions/<id>.json`.
    pub id: String,
    /// Computed display title.
    pub title: String,
    /// Current runtime status.
    pub status: SessionStatus,
    /// Active backend kind (`acp` or `native`).
    pub backend_kind: AgentBackendKind,
    /// Whether the user explicitly chose this backend.
    pub backend_selected: bool,
    /// Whether an underlying worker/process is currently connected.
    pub is_connected: bool,
    /// Installed ACP agent ID, if selected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_acp_id: Option<String>,
    /// Remote ACP session ID for resume/load, if established.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp_session_id: Option<String>,
    /// Last confirmed ACP model value, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp_model: Option<serde_json::Value>,
    /// Selected agent profile ID (`None` = default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    /// Per-agent remembered approval mode override, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp_approval: Option<ApprovalMode>,
    /// Owning project root, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_root: Option<PathBuf>,
    /// Workspace member directory, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member_dir: Option<PathBuf>,
    /// Registered workspace identifier, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    /// Whether the conversation is unassigned (not bound to a directory).
    pub unassigned_dir: bool,
    /// Durable conversation messages.
    pub messages: Vec<AiChatMessage>,
    /// Live streamed assistant text for the active turn.
    pub partial_response: String,
    /// Live streamed reasoning text for the active turn.
    pub partial_reasoning: String,
    /// Transient tool status line displayed while running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_status: Option<String>,
    /// Unix epoch milliseconds when the active turn started, if running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_started_ms: Option<u64>,
    /// Elapsed milliseconds of the latest or active turn.
    pub task_elapsed_ms: u64,
    /// Cumulative input token count.
    pub total_input_tokens: u64,
    /// Cumulative output token count.
    pub total_output_tokens: u64,
    /// Input token count from the most recent turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_input_tokens: Option<u32>,
    /// Provider finish reason for the most recent turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_finish_reason: Option<String>,
    /// Explanatory detail for abnormal ACP stops.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_stop_detail: Option<String>,
    /// Raw failure detail behind `SessionStatus::Error`, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    /// Indices of assistant messages that completed normally.
    pub completed_answers: Vec<usize>,
    /// Automatically generated title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated_title: Option<String>,
    /// Title published by the external ACP agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_title: Option<String>,
    /// User-supplied custom title (`/rename`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_title: Option<String>,
    /// Whether the conversation is marked settled/archived.
    pub settled: bool,
    /// Unix epoch milliseconds of the most recent activity.
    pub last_activity_ms: u64,
    /// Queued follow-up prompts waiting behind an active turn.
    pub queue: Vec<String>,
    /// Latest discovered ACP session controls, if backend is ACP.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp_controls: Option<AcpControls>,
    /// Dynamic slash commands advertised by the active ACP session.
    #[serde(default)]
    pub acp_commands: Vec<AcpSlashCommand>,
    /// Latest dynamic execution plan published by the ACP agent.
    #[serde(default)]
    pub plan_entries: Vec<AcpPlanEntry>,
    /// Parked manual ACP permission prompt, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_permission: Option<PendingPermissionView>,
    /// Parked manual file-change diff proposal, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_file_change: Option<PendingFileChangeView>,
    /// Parked client-relayed host tool request, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_host_tool: Option<PendingHostToolView>,
    /// Daemon sequence number of the last normal turn completion.
    pub last_completed_seq: u64,
    /// Latest normal turn completion and its read state, persisted with the
    /// session so the unread ✓ badge survives client restarts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_completion: Option<teshi_agent_runtime::session::PersistedCompletion>,
    /// Unsent composer draft body. Kept out of the transcript and queue.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub draft: String,
    /// Startup/backend fallback warning, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection_warning: Option<String>,
}

/// Shared global sidebar ordering and group expansion preferences.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SidebarSnapshot {
    /// Ordered list of open session IDs in the AI sidebar.
    pub open_session_ids: Vec<String>,
    /// Whether the settled/archived section is expanded.
    pub settled_expanded: bool,
    /// Collapsed workspace-group keys.
    pub collapsed_groups: Vec<String>,
}

/// Messages sent from a client to the user-level agent daemon over WebSocket.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    /// Initial handshake sent immediately after WebSocket upgrade.
    Hello {
        /// Unique identifier for this client connection.
        client_id: String,
        /// Wire protocol version supported by the client.
        protocol_version: u32,
        /// Build identity of the client binary.
        build_identity: BuildIdentity,
        /// Active project directory opened in the client, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_project_root: Option<PathBuf>,
        /// Last sequence number previously processed by this client for delta replay.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since_seq: Option<u64>,
        /// Whether this client emits local terminal notifications (OSC 777) for live events.
        ///
        /// When at least one connected client sets this to `true`, the daemon skips
        /// redundant OS desktop notifications to avoid alerting the user twice.
        #[serde(default)]
        handles_terminal_notifications: bool,
    },
    /// Updates the client's active project directory after a project switch.
    UpdateContext {
        /// New active project directory, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_project_root: Option<PathBuf>,
    },
    /// Executes a command against the daemon with correlation ID `req_id`.
    Request {
        /// Client-assigned correlation identifier echoed in `Ack` / `Error`.
        req_id: u64,
        /// Optional correlation context from current clients.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        operation: Option<teshi_core::diagnostics::Operation>,
        /// Command payload.
        command: DaemonCommand,
    },
}

/// Commands accepted by the daemon from authenticated clients.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum DaemonCommand {
    /// Create a new open conversation tab in the global sidebar.
    CreateSession {
        /// Optional explicit session ID; generated if omitted.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
        /// Owning project root, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project_root: Option<PathBuf>,
        /// Workspace member directory, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        member_dir: Option<PathBuf>,
        /// Registered workspace identifier, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        workspace_id: Option<String>,
        /// Whether this conversation is unassigned to any directory.
        #[serde(default)]
        unassigned_dir: bool,
        /// Initial backend kind (`acp` or `native`).
        backend_kind: AgentBackendKind,
        /// Whether the backend was explicitly selected.
        #[serde(default)]
        backend_selected: bool,
        /// Selected ACP agent ID, when applicable.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        acp_agent_id: Option<String>,
        /// Selected agent profile ID, when applicable.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile_id: Option<String>,
    },
    /// Open an existing persisted session from `sessions/<id>.json` into the sidebar.
    OpenSavedSession {
        /// Persisted session ID.
        session_id: String,
    },
    /// Close an open conversation tab from the sidebar.
    ///
    /// Rejects closing an active session unless `force_interrupt` is `true`.
    CloseSession {
        /// Session ID to close.
        session_id: String,
        /// Must be `true` to interrupt and close an actively running session.
        #[serde(default)]
        force_interrupt: bool,
    },
    /// Permanently delete a session from memory and disk.
    DeleteSession {
        /// Session ID to delete.
        session_id: String,
    },
    /// Set or clear a session's manual title (`/rename`).
    RenameSession {
        /// Target session ID.
        session_id: String,
        /// New custom title (`None` clears manual override).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        custom_title: Option<String>,
    },
    /// Mark or unmark a session as settled (archived in the sidebar).
    SetSettled {
        /// Target session ID.
        session_id: String,
        /// New settled flag.
        settled: bool,
    },
    /// Replace the session's unsent composer draft body.
    ///
    /// The daemon persists drafts on its regular save cadence; clients never
    /// write `sessions/*.json` directly. An empty text clears the draft.
    SetDraft {
        /// Target session ID.
        session_id: String,
        /// New draft body (empty clears the persisted draft).
        text: String,
    },
    /// Acknowledge that a client has shown the unread ✓ for a completion.
    MarkCompletionSeen {
        /// Target session ID.
        session_id: String,
        /// `completed_at_ms` of the completion being acknowledged.
        completed_at_ms: u64,
    },
    /// Update shared sidebar preferences.
    SetSidebarPrefs {
        /// Updated settled drawer state, if changed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settled_expanded: Option<bool>,
        /// Updated collapsed workspace-group keys, if changed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        collapsed_groups: Option<Vec<String>>,
    },
    /// Switch a session's backend kind or ACP agent selection.
    SwitchBackend {
        /// Target session ID.
        session_id: String,
        /// Desired backend kind.
        backend_kind: AgentBackendKind,
        /// Installed ACP agent ID when switching to ACP.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        acp_agent_id: Option<String>,
        /// Working directory fallback if the session has no bound directory yet.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project_root: Option<PathBuf>,
        /// Effective approval mode for ACP configuration.
        approval_mode: ApprovalMode,
        /// Whether to inject Teshi prompt sections and authoring MCP bridge.
        inject_prompt_sections: bool,
        /// Allowed host tools for the MCP bridge.
        #[serde(default)]
        host_tools: Vec<ToolDefinition>,
    },
    /// Connect an ACP session proactively to discover its advertised controls.
    ConnectAcp {
        /// Target session ID.
        session_id: String,
        /// Working directory fallback if the session has no bound directory yet.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project_root: Option<PathBuf>,
        /// Effective approval mode.
        approval_mode: ApprovalMode,
        /// Whether to inject Teshi prompt sections and authoring MCP bridge.
        inject_prompt_sections: bool,
        /// Allowed host tools for the MCP bridge.
        #[serde(default)]
        host_tools: Vec<ToolDefinition>,
    },
    /// Update the agent profile for a session and reconnect ACP host tools if needed.
    SelectProfile {
        /// Target session ID.
        session_id: String,
        /// New profile ID (`None` = default).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile_id: Option<String>,
        /// Updated permitted host tools.
        #[serde(default)]
        host_tools: Vec<ToolDefinition>,
    },
    /// Change one advertised ACP session configuration option.
    SetAcpOption {
        /// Target session ID.
        session_id: String,
        /// Advertised option identifier.
        option_id: String,
        /// New option value.
        value: serde_json::Value,
        /// Expected controls snapshot revision for stale-selection rejection.
        revision: u64,
    },
    /// Update the effective ACP permission policy on a live session.
    SetAcpPolicy {
        /// Target session ID.
        session_id: String,
        /// New permission policy.
        policy: PermissionPolicy,
    },
    /// Update the remembered approval mode for a session.
    SetApprovalMode {
        /// Target session ID.
        session_id: String,
        /// New approval mode.
        approval_mode: ApprovalMode,
    },
    /// Complete interactive ACP authentication with an agent-advertised method.
    AuthenticateAcp {
        /// Target session ID.
        session_id: String,
        /// Advertised authentication method identifier.
        method_id: String,
    },
    /// Toggle Teshi prompt section / authoring MCP bridge injection.
    SetInjectPromptSections {
        /// Target session ID.
        session_id: String,
        /// Whether injection is enabled.
        enabled: bool,
    },
    /// Submit a user prompt to a session (or queue it if a turn is already active).
    SendPrompt {
        /// Target session ID.
        session_id: String,
        /// Visible user text recorded in durable conversation history.
        display_text: String,
        /// Optional system prompt supplied by the frontend for this turn.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        system_prompt: Option<String>,
        /// Projected chat messages sent to the backend.
        #[serde(default)]
        messages: Vec<WireChatMessage>,
        /// Permitted host tools for this turn.
        #[serde(default)]
        tools: Vec<ToolDefinition>,
        /// Fallback project directory if the session has no bound directory.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project_root: Option<PathBuf>,
        /// Effective approval mode for ACP setup.
        approval_mode: ApprovalMode,
        /// Whether to inject Teshi prompt sections and authoring MCP bridge.
        inject_prompt_sections: bool,
        /// When `true` and a turn is already running, cancel the active turn
        /// (keeping the ACP session alive and preserving partial output) and
        /// dispatch this prompt immediately instead of queueing it.
        #[serde(default)]
        interrupt: bool,
    },
    /// Append a follow-up prompt to the session's queue without interrupting an active turn.
    QueuePrompt {
        /// Target session ID.
        session_id: String,
        /// Prompt text to enqueue.
        text: String,
        /// When `true` and the session is idle/errored, immediately start the front queued prompt.
        #[serde(default)]
        resume_if_idle: bool,
    },
    /// Pop the newest (or matching) queued follow-up prompt back into the client's composer.
    PopQueuedPrompt {
        /// Target session ID.
        session_id: String,
        /// Optional expected prompt text to match from the back of the queue.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_text: Option<String>,
    },
    /// Cancel any active turn and immediately dispatch the front (or matching) queued prompt.
    SendQueuedPromptNow {
        /// Target session ID.
        session_id: String,
        /// Optional expected prompt text to match from the front of the queue.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_text: Option<String>,
    },
    /// Clear all queued follow-up prompts on a session.
    ClearQueue {
        /// Target session ID.
        session_id: String,
    },
    /// Preserve partial output and cancel before submitting a correction.
    SteerPrompt {
        /// Target conversation.
        session_id: String,
        /// Replacement instruction.
        text: String,
    },
    /// Cancel the active turn on a session (keeping the ACP process/session alive).
    CancelTurn {
        /// Target session ID.
        session_id: String,
    },
    /// Answer a parked manual ACP `session/request_permission` prompt.
    RespondPermission {
        /// Target session ID.
        session_id: String,
        /// Matching permission request ID.
        request_id: u64,
        /// Selected option ID, or `None` to reject.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        option_id: Option<String>,
    },
    /// Approve or reject a parked daemon-managed file-change diff proposal.
    RespondFileChange {
        /// Target session ID.
        session_id: String,
        /// Matching tool call ID.
        call_id: String,
        /// `true` to write the change to disk; `false` to reject it.
        approved: bool,
    },
    /// Claim a parked client-relayed host tool call for execution.
    ClaimHostTool {
        /// Target session ID.
        session_id: String,
        /// Host tool call identifier.
        call_id: String,
    },
    /// Deliver the execution outcome of a claimed host tool call back to the daemon.
    SubmitHostToolResult {
        /// Target session ID.
        session_id: String,
        /// Host tool call identifier.
        call_id: String,
        /// Tool result (`Ok(output)` or `Err(error_message)`).
        result: Result<String, String>,
        /// Optional observation message produced by browser/visual tools.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        observation_message: Option<String>,
    },
}

/// One monotonically sequenced event broadcast by the daemon.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SequencedEvent {
    /// Monotonic daemon sequence number.
    pub seq: u64,
    /// Event payload.
    pub event: DaemonEvent,
}

/// Incremental state updates broadcast to all connected clients.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum DaemonEvent {
    /// A new open session was added to the sidebar.
    SessionCreated {
        /// Full snapshot of the created session.
        session: Box<SessionSnapshot>,
    },
    /// A session's metadata or full state was updated.
    SessionUpdated {
        /// Updated full snapshot of the session.
        session: Box<SessionSnapshot>,
    },
    /// A session was removed from the open sidebar (history retained on disk).
    SessionClosed {
        /// Closed session identifier.
        session_id: String,
    },
    /// A session was permanently deleted.
    SessionDeleted {
        /// Deleted session identifier.
        session_id: String,
    },
    /// Shared sidebar ordering or flags changed.
    SidebarUpdated {
        /// Updated sidebar snapshot.
        sidebar: SidebarSnapshot,
    },
    /// A durable message was appended to a session.
    MessageAppended {
        /// Target session identifier.
        session_id: String,
        /// Zero-based message index.
        index: usize,
        /// Appended message.
        message: AiChatMessage,
    },
    /// An existing durable message was updated in place (e.g., ACP tool activity status).
    MessageUpdated {
        /// Target session identifier.
        session_id: String,
        /// Zero-based message index.
        index: usize,
        /// Updated message.
        message: AiChatMessage,
    },
    /// Incremental streamed text or reasoning delta for an active turn.
    StreamDelta {
        /// Target session identifier.
        session_id: String,
        /// `true` for reasoning delta, `false` for assistant message delta.
        is_reasoning: bool,
        /// Appended UTF-8 text chunk.
        delta: String,
    },
    /// Runtime status or timing metadata changed for a session.
    SessionStatusChanged {
        /// Target session identifier.
        session_id: String,
        /// New status.
        status: SessionStatus,
        /// Raw failure detail when `status` is `Error`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        last_error: Option<String>,
        /// Updated tool status text.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool_status: Option<String>,
        /// Unix epoch ms when the active turn started, if running.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task_started_ms: Option<u64>,
        /// Elapsed milliseconds of the latest or active turn.
        task_elapsed_ms: u64,
    },
    /// Discovered or mutated ACP controls snapshot changed.
    AcpControlsUpdated {
        /// Target session identifier.
        session_id: String,
        /// Updated controls snapshot.
        controls: AcpControls,
    },
    /// Dynamic ACP slash command list changed.
    AcpCommandsUpdated {
        /// Target session identifier.
        session_id: String,
        /// Current slash commands.
        commands: Vec<AcpSlashCommand>,
    },
    /// Structured ACP execution plan changed.
    PlanUpdated {
        /// Target session identifier.
        session_id: String,
        /// Current plan entries.
        entries: Vec<AcpPlanEntry>,
    },
    /// Queued follow-up drafts changed.
    QueueUpdated {
        /// Target session identifier.
        session_id: String,
        /// Current queued prompts in submission order.
        queue: Vec<String>,
    },
    /// Active turn completed.
    TurnCompleted {
        /// Target session identifier.
        session_id: String,
        /// Model label reported by the backend.
        model: String,
        /// Input tokens reported for this turn.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_tokens: Option<u32>,
        /// Output tokens reported for this turn.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_tokens: Option<u32>,
        /// Provider finish reason.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        finish_reason: Option<String>,
        /// Abnormal ACP stop explanation, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
        /// Message index marked as completed answer, when normal completion occurred.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        completed_answer_index: Option<usize>,
        /// Updated activity timestamp (Unix epoch ms).
        last_activity_ms: u64,
    },
    /// Active turn failed terminally.
    TurnFailed {
        /// Target session identifier.
        session_id: String,
        /// Error message.
        error: String,
    },
    /// Active turn encountered a transient failure and scheduled a retry.
    TurnRetrying {
        /// Target session identifier.
        session_id: String,
        /// One-based retry attempt number.
        attempt: u32,
        /// Retry budget.
        max_attempts: u32,
        /// Delay before retry in milliseconds.
        delay_ms: u64,
        /// Failure reason triggering retry.
        reason: String,
    },
    /// An ACP agent requested manual permission; parked until any client responds.
    PermissionRequested {
        /// Target session identifier.
        session_id: String,
        /// Permission request details.
        permission: PendingPermissionView,
    },
    /// A previously parked permission request was resolved or cancelled.
    PermissionResolved {
        /// Target session identifier.
        session_id: String,
        /// Resolved request ID.
        request_id: u64,
        /// Client ID that resolved the request (`"daemon"` on cancellation/teardown).
        resolved_by_client: String,
    },
    /// A headless file mutation was proposed and is awaiting manual approval.
    FileChangeRequested {
        /// Target session identifier.
        session_id: String,
        /// Proposed file change diff payload.
        change: PendingFileChangeView,
    },
    /// A previously parked file-change proposal was approved, rejected, or cancelled.
    FileChangeResolved {
        /// Target session identifier.
        session_id: String,
        /// Resolved call identifier.
        call_id: String,
        /// Whether the change was accepted and written to disk.
        approved: bool,
        /// Client ID that resolved the proposal (`"daemon"` on cancellation/teardown).
        resolved_by_client: String,
    },
    /// Daemon wrote one or more project files on disk so attached clients can reload buffers.
    ExternalFilesModified {
        /// Project root containing the modified files.
        project_root: PathBuf,
        /// Absolute paths written on disk.
        paths: Vec<PathBuf>,
    },
    /// Pure UI view hint emitted by a headless tool (no-op when no clients are attached).
    UiHint {
        /// Originating session identifier.
        session_id: String,
        /// Owning project root, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project_root: Option<PathBuf>,
        /// View hint payload.
        hint: UiHint,
    },
    /// A host tool call is waiting for an attached client to claim and execute.
    HostToolRequested {
        /// Target session identifier.
        session_id: String,
        /// Host tool request payload.
        request: PendingHostToolView,
    },
    /// A client claimed execution of a parked host tool call.
    HostToolClaimed {
        /// Target session identifier.
        session_id: String,
        /// Host tool call identifier.
        call_id: String,
        /// Client ID that claimed the call.
        client_id: String,
    },
    /// A parked host tool call completed or was cancelled.
    HostToolResolved {
        /// Target session identifier.
        session_id: String,
        /// Host tool call identifier.
        call_id: String,
    },
}

/// Messages sent from the user-level agent daemon to a client over WebSocket.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMessage {
    /// Complete state snapshot sent on fresh connect or when `since_seq` is outside journal.
    FullSnapshot {
        /// Sequence number represented by this snapshot.
        seq: u64,
        /// Wire protocol version.
        protocol_version: u32,
        /// Build identity of the daemon binary.
        daemon_build: BuildIdentity,
        /// Shared sidebar state.
        sidebar: SidebarSnapshot,
        /// Snapshots of all open sessions in sidebar order.
        sessions: Vec<SessionSnapshot>,
    },
    /// Incremental event replay when `since_seq` is within the daemon's journal.
    Replay {
        /// Missed events in ascending sequence order.
        events: Vec<SequencedEvent>,
        /// Current daemon sequence number.
        current_seq: u64,
    },
    /// Live broadcast event.
    Event(SequencedEvent),
    /// Positive acknowledgement for a `ClientMessage::Request`.
    Ack {
        /// Correlated request ID.
        req_id: u64,
        /// Optional structured response payload.
        result: serde_json::Value,
    },
    /// Error response for a request or handshake failure.
    Error {
        /// Correlated request ID, if tied to a specific request.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        req_id: Option<u64>,
        /// Stable machine-readable error code.
        code: String,
        /// Human-readable error explanation.
        message: String,
    },
    /// Notification that the daemon is shutting down cleanly.
    ShuttingDown,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_status_active_classification() {
        assert!(!SessionStatus::Idle.is_active());
        assert!(!SessionStatus::Error.is_active());
        assert!(SessionStatus::Connecting.is_active());
        assert!(SessionStatus::Running.is_active());
        assert!(SessionStatus::WaitingForPermission.is_active());
        assert!(SessionStatus::WaitingForHostTool.is_active());
    }

    #[test]
    fn client_and_server_messages_round_trip_json() {
        let hello = ClientMessage::Hello {
            client_id: "tui-1".into(),
            protocol_version: AGENT_DAEMON_PROTOCOL_VERSION,
            build_identity: teshi_core::version::build_identity(),
            active_project_root: Some(PathBuf::from("/tmp/project")),
            since_seq: Some(42),
            handles_terminal_notifications: true,
        };
        let encoded = serde_json::to_string(&hello).unwrap();
        let decoded: ClientMessage = serde_json::from_str(&encoded).unwrap();
        assert!(matches!(
            decoded,
            ClientMessage::Hello {
                since_seq: Some(42),
                handles_terminal_notifications: true,
                ..
            }
        ));

        let evt = ServerMessage::Event(SequencedEvent {
            seq: 7,
            event: DaemonEvent::StreamDelta {
                session_id: "s1".into(),
                is_reasoning: false,
                delta: "hello".into(),
            },
        });
        let encoded = serde_json::to_string(&evt).unwrap();
        let decoded: ServerMessage = serde_json::from_str(&encoded).unwrap();
        assert!(matches!(
            decoded,
            ServerMessage::Event(SequencedEvent { seq: 7, .. })
        ));
    }
}
