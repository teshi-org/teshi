//! Authoritative session and agent runtime manager hosted by the user-level daemon.
pub(crate) mod assistant;

use teshi_core::diagnostics::{Entry, Operation};

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use teshi_acp::{AcpAgentCommand, AcpConnectionPool, AcpPoolMode, PermissionPolicy};
use teshi_agent::approval::ApprovalMode;
use teshi_agent::backend::{
    AcpPlanEntry, AcpSlashCommand, AgentBackendEvent, AgentBackendKind, AgentBackendStatus,
    AgentToolOutcome,
};
use teshi_agent_runtime::backend::{AcpBackendConfig, AgentBackendRuntime};
use teshi_agent_runtime::chat_title::{self, PollResult, TitleJob};
use teshi_agent_runtime::session::{GlobalSidebarState, PendingAcpWorkspaceTab, Session};
use teshi_agent_runtime::tool_bridge::ToolBridgeConfig;
use teshi_agent_runtime::{AcpControls, AiChatMessage, AiRole, ChannelPermissionHost};
use teshi_core::llm::{
    ChatMessage, ContentBlock, ImageSource, MessageContent, ToolCall, ToolDefinition,
};
use tokio::sync::broadcast;

use crate::notify::{DesktopNotification, DesktopNotifier, NotificationUrgency};
use crate::protocol::{
    AGENT_DAEMON_PROTOCOL_VERSION, DaemonCommand, DaemonEvent, DaemonSessionSummary,
    DaemonStatusResponse, PendingFileChangeView, PendingHostToolView, PendingPermissionView,
    SequencedEvent, ServerMessage, SessionSnapshot, SessionStatus, SidebarSnapshot,
    WireChatMessage,
};
use crate::tool_host::{
    HeadlessGenerationState, HeadlessToolOutcome, apply_file_change_to_disk, execute_tool,
    is_blocking_headless_tool, is_supported_headless_tool,
};

const MAX_JOURNAL_EVENTS: usize = 2048;
const STREAM_SAVE_DEBOUNCE: Duration = Duration::from_secs(1);
const DEFAULT_ACP_SESSION_IDLE_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const DEFAULT_SETTLED_ACP_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

/// Idle retirement policy for live ACP backend workers held by managed sessions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AcpIdlePolicy {
    /// How long an idle, non-settled ACP session keeps its backend worker alive.
    pub session_idle_timeout: Option<Duration>,
    /// How long a settled (archived) ACP session keeps its backend worker alive.
    pub settled_idle_timeout: Option<Duration>,
}

impl Default for AcpIdlePolicy {
    fn default() -> Self {
        Self {
            session_idle_timeout: Some(DEFAULT_ACP_SESSION_IDLE_TIMEOUT),
            settled_idle_timeout: Some(DEFAULT_SETTLED_ACP_IDLE_TIMEOUT),
        }
    }
}

impl AcpIdlePolicy {
    fn from_env() -> Self {
        let mut policy = Self::default();
        if let Ok(raw) = std::env::var("TESHI_ACP_SESSION_IDLE_SECS") {
            let trimmed = raw.trim();
            if trimmed.eq_ignore_ascii_case("none") || trimmed == "0" {
                policy.session_idle_timeout = None;
            } else if let Ok(secs) = trimmed.parse::<u64>() {
                policy.session_idle_timeout = Some(Duration::from_secs(secs));
            }
        }
        if let Ok(raw) = std::env::var("TESHI_ACP_SETTLED_IDLE_SECS") {
            let trimmed = raw.trim();
            if trimmed.eq_ignore_ascii_case("none") {
                policy.settled_idle_timeout = None;
            } else if let Ok(secs) = trimmed.parse::<u64>() {
                policy.settled_idle_timeout = Some(Duration::from_secs(secs));
            }
        }
        policy
    }
}

/// Connected WebSocket client metadata tracked by the daemon.
#[derive(Debug, Clone)]
pub struct ConnectedClientInfo {
    /// Unique client identifier supplied during `Hello`.
    pub client_id: String,
    /// Active project root currently open in this client, if any.
    pub active_project_root: Option<PathBuf>,
    /// Whether this client emits local terminal notifications (OSC 777) for live events.
    pub handles_terminal_notifications: bool,
}

/// Internal tracking for a parked host tool call (either ACP MCP or Native LLM batch).
enum PendingHostToolKind {
    /// Parked ACP `teshi-authoring` MCP call held inside `ToolBridge`.
    AcpMcp,
    /// Parked Native LLM tool call batch waiting for remaining results before continuation.
    NativeBatch {
        assistant_message_index: usize,
        remaining_calls: VecDeque<ToolCall>,
        system_prompt: Option<String>,
        tools: Vec<ToolDefinition>,
    },
}

struct PendingHostToolState {
    view: PendingHostToolView,
    kind: PendingHostToolKind,
}

struct PendingFileChangeState {
    view: PendingFileChangeView,
    call: ToolCall,
    success_message: String,
    observation_message: Option<String>,
    kind: PendingHostToolKind,
}

struct BackgroundToolState {
    call: ToolCall,
    project_root: PathBuf,
    kind: PendingHostToolKind,
}

struct BackgroundToolCompletion {
    session_id: String,
    call_id: String,
    outcome: HeadlessToolOutcome,
}

/// Authoritative in-memory state of one managed conversation.
struct ManagedSession {
    id: String,
    created_at: String,
    model_label: Option<String>,
    project_root: Option<PathBuf>,
    member_dir: Option<PathBuf>,
    workspace_id: Option<String>,
    unassigned_dir: bool,
    backend_kind: AgentBackendKind,
    backend_selected: bool,
    selected_acp_id: Option<String>,
    acp_session_id: Option<String>,
    acp_model: Option<serde_json::Value>,
    profile_id: Option<String>,
    acp_approval: Option<ApprovalMode>,
    approval_mode: ApprovalMode,
    inject_prompt_sections: bool,
    host_tools_catalog: Vec<ToolDefinition>,
    last_system_prompt: Option<String>,
    status: SessionStatus,
    tool_status: Option<String>,
    task_started: Option<Instant>,
    task_started_ms: Option<u64>,
    task_elapsed: Duration,
    total_input_tokens: u64,
    total_output_tokens: u64,
    last_input_tokens: Option<u32>,
    last_finish_reason: Option<String>,
    last_stop_detail: Option<String>,
    last_error: Option<String>,
    completed_answers: BTreeSet<usize>,
    generated_title: Option<String>,
    agent_title: Option<String>,
    custom_title: Option<String>,
    settled: bool,
    settled_at: Option<Instant>,
    last_activity_ms: u64,
    last_runtime_activity: Instant,
    queue: VecDeque<(String, Option<Operation>)>,
    turn_operation: Option<Operation>,
    failed_operation: Option<teshi_core::diagnostics::Id>,
    backend: AgentBackendRuntime,
    retiring_backends: Vec<AgentBackendRuntime>,
    last_acp_controls: Option<AcpControls>,
    /// Set when an ACP connection attempt ended in an error or auth gate, so the
    /// next `ready` transition still drains prompts queued while connecting.
    connect_failed: bool,
    acp_commands: Vec<AcpSlashCommand>,
    plan_entries: Vec<AcpPlanEntry>,
    pending_permission: Option<PendingPermissionView>,
    pending_host_tool: Option<PendingHostToolState>,
    pending_file_change: Option<PendingFileChangeState>,
    pending_bg_tool: Option<BackgroundToolState>,
    latest_visual_observation: Option<teshi_engine::BrowserScreenshot>,
    generation: HeadlessGenerationState,
    title_job: Option<TitleJob>,
    last_completed_seq: u64,
    /// Latest normal turn completion and its read state, persisted with the
    /// session so the unread ✓ badge survives client restarts.
    last_completion: Option<teshi_agent_runtime::session::PersistedCompletion>,
    /// Unsent composer draft body, persisted with the session. Never enters
    /// the transcript or the pending-prompt queue.
    draft: String,
    selection_warning: Option<String>,
    dirty: bool,
    last_saved: Option<Instant>,
    persisted_once: bool,
}

impl ManagedSession {
    fn now_ms() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64
    }

    fn new_id() -> String {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let rand = uuid::Uuid::new_v4().simple().to_string();
        format!("{nanos:x}-{}", &rand[..6])
    }

    fn from_persisted(session: Session) -> Self {
        let backend_kind = session.backend_kind.unwrap_or(AgentBackendKind::Native);
        let acp_approval = session
            .acp_approval
            .or_else(|| remembered_acp_approval(backend_kind, session.acp_agent_id.as_deref()));
        let mut backend =
            AgentBackendRuntime::new(backend_kind, teshi_agent_runtime::max_agent_iterations());
        *backend.messages_mut() = session.messages.clone();
        let last_activity_ms = session
            .updated_at
            .parse::<u64>()
            .unwrap_or_else(|_| Self::now_ms());
        let completed_answers = session.completed_answers.iter().copied().collect();
        let mut managed = Self {
            id: session.id,
            created_at: session.created_at,
            model_label: session.model_label,
            project_root: session.project_root,
            member_dir: if session.unassigned_dir {
                None
            } else {
                session.member_dir
            },
            workspace_id: session.workspace_id,
            unassigned_dir: session.unassigned_dir,
            backend_kind,
            backend_selected: session.backend_kind.is_some(),
            selected_acp_id: session.acp_agent_id,
            acp_session_id: session.acp_session_id,
            acp_model: session.acp_model,
            profile_id: None,
            acp_approval,
            approval_mode: ApprovalMode::Manual,
            inject_prompt_sections: true,
            host_tools_catalog: Vec::new(),
            last_system_prompt: None,
            status: SessionStatus::Idle,
            tool_status: None,
            task_started: None,
            task_started_ms: None,
            task_elapsed: Duration::ZERO,
            total_input_tokens: 0,
            total_output_tokens: 0,
            last_input_tokens: None,
            last_finish_reason: None,
            last_stop_detail: None,
            last_error: None,
            completed_answers,
            generated_title: session.generated_title,
            agent_title: session.agent_title,
            custom_title: session.custom_title,
            settled: session.settled,
            settled_at: session.settled.then(Instant::now),
            last_activity_ms,
            last_runtime_activity: Instant::now(),
            queue: session
                .pending_messages
                .into_iter()
                .map(|text| (text, None))
                .collect(),
            turn_operation: None,
            failed_operation: None,
            backend,
            retiring_backends: Vec::new(),
            last_acp_controls: None,
            connect_failed: false,
            acp_commands: Vec::new(),
            plan_entries: Vec::new(),
            pending_permission: None,
            pending_host_tool: None,
            pending_file_change: None,
            pending_bg_tool: None,
            latest_visual_observation: None,
            generation: HeadlessGenerationState::default(),
            title_job: None,
            last_completed_seq: 0,
            last_completion: session.last_completion,
            draft: session.draft,
            selection_warning: None,
            dirty: false,
            last_saved: Some(Instant::now()),
            persisted_once: true,
        };
        if managed.acp_session_id.is_some() {
            managed.last_acp_controls = managed.backend.acp_controls();
        }
        managed
    }

    fn from_pending_acp_tab(tab: PendingAcpWorkspaceTab) -> Self {
        let now = Self::now_ms();
        let ts = now.to_string();
        let acp_approval = tab.acp_approval.or_else(|| {
            remembered_acp_approval(AgentBackendKind::Acp, tab.acp_agent_id.as_deref())
        });
        Self {
            id: Self::new_id(),
            created_at: ts,
            model_label: None,
            project_root: tab.member_dir.clone(),
            member_dir: if tab.unassigned_dir {
                None
            } else {
                tab.member_dir
            },
            workspace_id: None,
            unassigned_dir: tab.unassigned_dir,
            backend_kind: AgentBackendKind::Acp,
            backend_selected: true,
            selected_acp_id: tab.acp_agent_id,
            acp_session_id: Some(tab.acp_session_id),
            acp_model: tab.acp_model,
            profile_id: None,
            acp_approval,
            approval_mode: ApprovalMode::Manual,
            inject_prompt_sections: true,
            host_tools_catalog: Vec::new(),
            last_system_prompt: None,
            status: SessionStatus::Idle,
            tool_status: None,
            task_started: None,
            task_started_ms: None,
            task_elapsed: Duration::ZERO,
            total_input_tokens: 0,
            total_output_tokens: 0,
            last_input_tokens: None,
            last_finish_reason: None,
            last_stop_detail: None,
            last_error: None,
            completed_answers: BTreeSet::new(),
            generated_title: None,
            agent_title: tab.agent_title,
            custom_title: tab.custom_title,
            settled: tab.settled,
            settled_at: tab.settled.then(Instant::now),
            last_activity_ms: now,
            last_runtime_activity: Instant::now(),
            queue: VecDeque::new(),
            turn_operation: None,
            failed_operation: None,
            backend: AgentBackendRuntime::new(
                AgentBackendKind::Acp,
                teshi_agent_runtime::max_agent_iterations(),
            ),
            retiring_backends: Vec::new(),
            last_acp_controls: None,
            connect_failed: false,
            acp_commands: Vec::new(),
            plan_entries: Vec::new(),
            pending_permission: None,
            pending_host_tool: None,
            pending_file_change: None,
            pending_bg_tool: None,
            latest_visual_observation: None,
            generation: HeadlessGenerationState::default(),
            title_job: None,
            last_completed_seq: 0,
            last_completion: None,
            draft: String::new(),
            selection_warning: None,
            dirty: false,
            last_saved: None,
            persisted_once: false,
        }
    }

    fn display_title(&self) -> String {
        if let Some(title) = self
            .custom_title
            .as_deref()
            .or(self.agent_title.as_deref())
            .or(self.generated_title.as_deref())
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            return title.to_string();
        }
        let first_user = self
            .backend
            .messages()
            .iter()
            .find(|m| m.role == AiRole::User)
            .map(|m| m.content.as_str())
            .unwrap_or("");
        let line = first_user.lines().next().unwrap_or("").trim();
        if line.is_empty() {
            let short: String = self.id.chars().take(8).collect();
            format!("Session {short}")
        } else {
            line.chars().take(48).collect()
        }
    }

    fn effective_dir(&self, fallback: Option<&Path>) -> PathBuf {
        if self.unassigned_dir {
            return fallback
                .map(Path::to_path_buf)
                .or_else(|| std::env::current_dir().ok())
                .unwrap_or_else(|| PathBuf::from("."));
        }
        self.member_dir
            .clone()
            .or_else(|| self.project_root.clone())
            .or_else(|| fallback.map(Path::to_path_buf))
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."))
    }

    fn effective_acp_session_id(&self) -> Option<String> {
        self.backend
            .acp_session_id()
            .or_else(|| self.acp_session_id.clone())
    }

    fn effective_acp_model(&self) -> Option<serde_json::Value> {
        self.last_acp_controls
            .as_ref()
            .and_then(|controls| {
                controls
                    .config
                    .options
                    .iter()
                    .find(|o| o.category.as_deref() == Some("model") || o.id == "model")
            })
            .map(|opt| opt.current.clone())
            .or_else(|| self.acp_model.clone())
    }

    fn allows_auto_title(&self) -> bool {
        self.custom_title.is_none() && self.agent_title.is_none()
    }

    fn effective_approval_mode(&self) -> ApprovalMode {
        self.acp_approval.unwrap_or(self.approval_mode)
    }

    fn tool_roots(&self) -> Result<(PathBuf, PathBuf)> {
        let Some(project_root) = session_bound_project_root(
            self.unassigned_dir,
            self.project_root.as_deref(),
            self.member_dir.as_deref(),
        ) else {
            bail!("session has no bound project root; refusing host tool execution");
        };
        let agent_dir = self.effective_dir(Some(&project_root));
        Ok((project_root, agent_dir))
    }

    fn snapshot(&self) -> SessionSnapshot {
        let elapsed_ms = self
            .task_started
            .map(|start| start.elapsed().as_millis() as u64)
            .unwrap_or_else(|| self.task_elapsed.as_millis() as u64);
        SessionSnapshot {
            id: self.id.clone(),
            title: self.display_title(),
            status: self.status,
            backend_kind: self.backend_kind,
            backend_selected: self.backend_selected,
            is_connected: self.backend.is_connected(),
            selected_acp_id: self.selected_acp_id.clone(),
            acp_session_id: self.effective_acp_session_id(),
            acp_model: self.effective_acp_model(),
            profile_id: self.profile_id.clone(),
            acp_approval: self.acp_approval,
            project_root: self.project_root.clone(),
            member_dir: self.member_dir.clone(),
            workspace_id: self.workspace_id.clone(),
            unassigned_dir: self.unassigned_dir,
            messages: self.backend.messages().to_vec(),
            partial_response: self.backend.partial_response().to_string(),
            partial_reasoning: self.backend.partial_reasoning().to_string(),
            tool_status: self.tool_status.clone(),
            task_started_ms: self.task_started_ms,
            task_elapsed_ms: elapsed_ms,
            total_input_tokens: self.total_input_tokens,
            total_output_tokens: self.total_output_tokens,
            last_input_tokens: self.last_input_tokens,
            last_finish_reason: self.last_finish_reason.clone(),
            last_stop_detail: self.last_stop_detail.clone(),
            last_error: self.last_error.clone(),
            completed_answers: self.completed_answers.iter().copied().collect(),
            generated_title: self.generated_title.clone(),
            agent_title: self.agent_title.clone(),
            custom_title: self.custom_title.clone(),
            settled: self.settled,
            last_activity_ms: self.last_activity_ms,
            queue: self.queue.iter().map(|(text, _)| text.clone()).collect(),
            acp_controls: self.last_acp_controls.clone(),
            acp_commands: self.acp_commands.clone(),
            plan_entries: self.plan_entries.clone(),
            pending_permission: self.pending_permission.clone(),
            pending_host_tool: self.pending_host_tool.as_ref().map(|p| p.view.clone()),
            pending_file_change: self.pending_file_change.as_ref().map(|p| p.view.clone()),
            last_completed_seq: self.last_completed_seq,
            last_completion: self.last_completion.clone(),
            draft: self.draft.clone(),
            selection_warning: self.selection_warning.clone(),
        }
    }

    fn summary(&self) -> DaemonSessionSummary {
        DaemonSessionSummary {
            id: self.id.clone(),
            title: self.display_title(),
            backend_kind: self.backend_kind,
            acp_agent_id: self.selected_acp_id.clone(),
            status: self.status,
            has_pending_permission: self.pending_permission.is_some(),
            has_pending_host_tool: self.pending_host_tool.is_some(),
            has_pending_file_change: self.pending_file_change.is_some(),
            queued_count: self.queue.len(),
            directory: if self.unassigned_dir {
                None
            } else {
                self.member_dir
                    .clone()
                    .or_else(|| self.project_root.clone())
            },
            settled: self.settled,
        }
    }

    fn to_persisted_session(&self) -> Option<Session> {
        let acp_session_id = self.effective_acp_session_id();
        let has_messages = !self.backend.messages().is_empty()
            || !self.backend.partial_response().is_empty()
            || !self.backend.partial_reasoning().is_empty();
        // Once a draft creates a checkpoint, keep writing it even when the
        // draft is cleared so the saved text cannot return on restart.
        if !has_messages && self.draft.is_empty() && !self.persisted_once {
            return None;
        }
        let mut messages = self.backend.messages().to_vec();
        if !self.backend.partial_response().is_empty()
            || !self.backend.partial_reasoning().is_empty()
        {
            messages.push(AiChatMessage {
                role: AiRole::Assistant,
                content: self.backend.partial_response().to_string(),
                tool_calls: None,
                tool_call_id: None,
                reasoning_content: (!self.backend.partial_reasoning().is_empty())
                    .then(|| self.backend.partial_reasoning().to_string()),
                source: Some("agent_progress".into()),
                activity: None,
                timestamp_ms: Some(teshi_agent_runtime::current_timestamp_ms()),
            });
        }
        let workspace_id = if self.unassigned_dir {
            None
        } else {
            self.workspace_id.clone().or_else(|| {
                let dir = self
                    .member_dir
                    .as_deref()
                    .or(self.project_root.as_deref())?;
                teshi_engine::workspace::context(dir).map(|ctx| ctx.workspace_id)
            })
        };
        Some(Session {
            id: self.id.clone(),
            created_at: self.created_at.clone(),
            updated_at: self.last_activity_ms.to_string(),
            model_label: self.model_label.clone(),
            message_count: messages.len(),
            messages,
            project_root: self.project_root.clone(),
            backend_kind: self.backend_selected.then_some(self.backend_kind),
            acp_agent_id: self.selected_acp_id.clone(),
            acp_session_id,
            acp_model: self.effective_acp_model(),
            acp_approval: (self.backend_kind == AgentBackendKind::Acp)
                .then(|| self.effective_approval_mode()),
            member_dir: if self.unassigned_dir {
                None
            } else {
                self.member_dir.clone()
            },
            workspace_id,
            pending_messages: self.queue.iter().map(|(text, _)| text.clone()).collect(),
            completed_answers: self.completed_answers.iter().copied().collect(),
            last_completion: self.last_completion.clone(),
            draft: self.draft.clone(),
            generated_title: self.generated_title.clone(),
            agent_title: self.agent_title.clone(),
            custom_title: self.custom_title.clone(),
            settled: self.settled,
            unassigned_dir: self.unassigned_dir,
        })
    }

    fn to_pending_acp_tab(&self) -> Option<PendingAcpWorkspaceTab> {
        if !self.backend.messages().is_empty() || self.persisted_once {
            return None;
        }
        let acp_session_id = self.effective_acp_session_id()?;
        Some(PendingAcpWorkspaceTab {
            acp_agent_id: self.selected_acp_id.clone(),
            acp_session_id,
            acp_model: self.effective_acp_model(),
            acp_approval: Some(self.effective_approval_mode()),
            member_dir: if self.unassigned_dir {
                None
            } else {
                self.member_dir
                    .clone()
                    .or_else(|| self.project_root.clone())
            },
            agent_title: self.agent_title.clone(),
            custom_title: self.custom_title.clone(),
            settled: self.settled,
            unassigned_dir: self.unassigned_dir,
        })
    }

    fn touch_runtime(&mut self) {
        self.last_runtime_activity = Instant::now();
    }

    fn retire_idle_acp_backend(&mut self) {
        if self.backend_kind != AgentBackendKind::Acp || !self.backend.is_connected() {
            return;
        }
        self.acp_session_id = self.effective_acp_session_id();
        self.acp_model = self.effective_acp_model();
        let existing_messages = self.backend.messages().to_vec();
        let mut replacement = AgentBackendRuntime::new(
            AgentBackendKind::Acp,
            teshi_agent_runtime::max_agent_iterations(),
        );
        *replacement.messages_mut() = existing_messages;
        let mut previous = std::mem::replace(&mut self.backend, replacement);
        previous.request_shutdown();
        previous.poll_shutdown();
        if previous.shutdown_pending() {
            self.retiring_backends.push(previous);
        }
        self.last_acp_controls = None;
        self.acp_commands.clear();
        self.dirty = true;
    }

    fn replace_backend(&mut self, kind: AgentBackendKind) {
        self.backend_kind = kind;
        self.acp_commands.clear();
        self.last_acp_controls = None;
        self.pending_permission = None;
        self.pending_host_tool = None;
        self.pending_file_change = None;
        self.pending_bg_tool = None;
        self.latest_visual_observation = None;
        self.generation = HeadlessGenerationState::default();
        let existing_messages = self.backend.messages().to_vec();
        let mut replacement =
            AgentBackendRuntime::new(kind, teshi_agent_runtime::max_agent_iterations());
        *replacement.messages_mut() = existing_messages;
        let mut previous = std::mem::replace(&mut self.backend, replacement);
        previous.request_shutdown();
        previous.poll_shutdown();
        if previous.shutdown_pending() {
            self.retiring_backends.push(previous);
        }
        self.dirty = true;
    }

    fn configure_acp(
        &mut self,
        acp_pool: &Arc<AcpConnectionPool>,
        fallback_project: Option<&Path>,
        approval_mode: ApprovalMode,
        inject_prompt_sections: bool,
        host_tools: Vec<ToolDefinition>,
    ) -> Result<()> {
        let cwd = self.effective_dir(fallback_project);
        let command = resolve_acp_command(self.selected_acp_id.as_deref(), cwd.clone())?;
        let workspace_env = teshi_engine::workspace::agent_env(&cwd);
        let (additional_directories, _missing) =
            teshi_engine::workspace::acp_additional_directories_for(&cwd);
        let mut command = command;
        command.env.extend(workspace_env);

        let mut config = AcpBackendConfig::new(command);
        config.provider_id = self.selected_acp_id.clone();
        if let Some(pool_mode) = acp_pool_mode_for_provider(config.provider_id.as_deref()) {
            config.connection_pool = Some(Arc::clone(acp_pool));
            config.pool_mode = pool_mode;
        }
        config.inject_prompt_sections = inject_prompt_sections;
        if let Ok(executable) = std::env::current_exe() {
            config.tool_bridge = Some(ToolBridgeConfig {
                executable,
                tools: host_tools.clone(),
            });
        }
        config.restore_session_id = self.effective_acp_session_id();
        config.model_preference_path =
            acp_preference_path(self.selected_acp_id.as_deref(), "model-preferences")?;
        config.preferred_model = self.effective_acp_model();
        config.option_preferences_path =
            acp_preference_path(self.selected_acp_id.as_deref(), "session-options")?;
        config.auth_method = std::env::var("TESHI_ACP_AUTH_METHOD").ok();
        let effective_approval = self.acp_approval.unwrap_or(approval_mode);
        config.permission_policy = approval_to_permission_policy(effective_approval);
        if std::env::var("TESHI_ACP_PERMISSION_POLICY").as_deref() == Ok("auto") {
            config.permission_policy = PermissionPolicy::Auto;
        }
        config.permission_host = Some(ChannelPermissionHost::new());
        config.additional_directories = additional_directories;

        self.approval_mode = approval_mode;
        self.inject_prompt_sections = inject_prompt_sections;
        self.host_tools_catalog = host_tools;
        self.touch_runtime();
        self.backend.configure_acp(config)?;
        Ok(())
    }

    fn poll_shutdown(&mut self) {
        self.backend.poll_shutdown();
        self.retiring_backends.retain_mut(|b| {
            b.poll_shutdown();
            b.shutdown_pending()
        });
    }

    fn into_live_backends(self) -> Vec<AgentBackendRuntime> {
        let mut backends = self.retiring_backends;
        backends.push(self.backend);
        backends.retain_mut(|b| {
            b.request_shutdown();
            b.poll_shutdown();
            b.shutdown_pending()
        });
        backends
    }
}

fn approval_to_permission_policy(mode: ApprovalMode) -> PermissionPolicy {
    match mode {
        ApprovalMode::Manual => PermissionPolicy::Manual,
        ApprovalMode::Auto => PermissionPolicy::Auto,
        ApprovalMode::Bypass => PermissionPolicy::Bypass,
    }
}

fn acp_pool_mode_for_provider(provider_id: Option<&str>) -> Option<AcpPoolMode> {
    match provider_id {
        Some("codebuddy-code") => Some(AcpPoolMode::exclusive_warm()),
        Some(_) => Some(AcpPoolMode::Shared),
        None => None,
    }
}

fn acp_preference_path(agent_id: Option<&str>, kind: &str) -> Result<Option<PathBuf>> {
    let Some(id) = agent_id else {
        return Ok(None);
    };
    let root = teshi_acp::profile::store_dir()?;
    let key: String = id.bytes().map(|b| format!("{b:02x}")).collect();
    Ok(Some(root.join(kind).join(format!("{key}.json"))))
}

fn remembered_acp_approval(
    backend_kind: AgentBackendKind,
    agent_id: Option<&str>,
) -> Option<ApprovalMode> {
    if backend_kind != AgentBackendKind::Acp {
        return None;
    }
    let read = || -> Result<Option<ApprovalMode>> {
        let Some(path) = acp_preference_path(agent_id, "approval-preferences")? else {
            return Ok(None);
        };
        match std::fs::read(path) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    };
    match read() {
        Ok(mode) => mode,
        Err(error) => {
            tracing::warn!(?agent_id, %error, "could not load remembered ACP approval mode");
            None
        }
    }
}

fn resolve_acp_command(agent_id: Option<&str>, cwd: PathBuf) -> Result<AcpAgentCommand> {
    if let Some(id) = agent_id {
        let root = teshi_acp::profile::store_dir()?;
        let installed = teshi_acp::profile::load(&root)?;
        let item = installed
            .into_iter()
            .find(|item| item.id == id)
            .ok_or_else(|| anyhow!("ACP Agent {id} is not installed"))?;
        return item.command(cwd);
    }
    match std::env::var_os("TESHI_ACP_PROGRAM") {
        Some(program) => {
            let args = std::env::var("TESHI_ACP_ARGS_JSON")
                .ok()
                .map(|value| serde_json::from_str::<Vec<String>>(&value))
                .transpose()
                .context("invalid TESHI_ACP_ARGS_JSON")?
                .unwrap_or_default();
            Ok(AcpAgentCommand {
                program: program.into(),
                args,
                cwd,
                env: HashMap::new(),
            })
        }
        None => bail!("No ACP Agent selected; use /agent or set TESHI_ACP_PROGRAM"),
    }
}

fn latest_answer_index(messages: &[AiChatMessage]) -> Option<usize> {
    messages.iter().rposition(|m| {
        m.role == AiRole::Assistant
            && m.source.is_none()
            && !m.content.is_empty()
            && m.tool_calls.as_ref().is_none_or(Vec::is_empty)
    })
}

fn build_projected_chat_messages(
    messages: &[AiChatMessage],
    latest_visual_observation: Option<&teshi_engine::BrowserScreenshot>,
) -> Vec<ChatMessage> {
    let latest_visual_message = messages
        .iter()
        .rposition(|m| m.source.as_deref() == Some("browser_visual_observation"));
    messages
        .iter()
        .enumerate()
        .filter(|(_, m)| {
            !matches!(
                m.source.as_deref(),
                Some("acp_activity" | "acp_reasoning" | "acp_plan")
            )
        })
        .map(|(message_idx, m)| match m.role {
            AiRole::User => {
                let content = if Some(message_idx) == latest_visual_message
                    && let Some(observation) = latest_visual_observation
                {
                    MessageContent::Blocks(vec![
                        ContentBlock::Text {
                            text: m.content.clone(),
                        },
                        ContentBlock::Image {
                            source: ImageSource::Data {
                                media_type: observation.media_type.clone(),
                                data: observation.image.clone(),
                            },
                        },
                    ])
                } else {
                    MessageContent::Text(m.content.clone())
                };
                ChatMessage {
                    role: "user".into(),
                    content,
                    tool_calls: None,
                    tool_call_id: None,
                    reasoning_content: None,
                }
            }
            AiRole::Assistant => ChatMessage {
                role: "assistant".into(),
                content: MessageContent::Text(m.content.clone()),
                tool_calls: m.tool_calls.clone(),
                tool_call_id: None,
                reasoning_content: m.reasoning_content.clone(),
            },
            AiRole::Tool => ChatMessage {
                role: "tool".into(),
                content: MessageContent::Text(m.content.clone()),
                tool_calls: None,
                tool_call_id: m.tool_call_id.clone(),
                reasoning_content: None,
            },
        })
        .collect()
}

/// Central daemon coordinator managing all sessions, live backends, and client broadcasts.
pub struct SessionManager {
    assistant: assistant::Coordinator,
    notifier: DesktopNotifier,
    started_at: Instant,
    port: u16,
    acp_pool: Arc<AcpConnectionPool>,
    acp_idle_policy: AcpIdlePolicy,
    sessions: Vec<ManagedSession>,
    settled_expanded: bool,
    sidebar_collapsed: bool,
    active_session_id: Option<String>,
    collapsed_groups: Vec<String>,
    sidebar_dirty: bool,
    restore_error: Option<String>,
    seq: u64,
    journal: VecDeque<SequencedEvent>,
    events_tx: broadcast::Sender<SequencedEvent>,
    clients: HashMap<String, ConnectedClientInfo>,
    retiring_backends: Vec<AgentBackendRuntime>,
    bg_tool_tx: std::sync::mpsc::Sender<BackgroundToolCompletion>,
    bg_tool_rx: std::sync::mpsc::Receiver<BackgroundToolCompletion>,
}

impl SessionManager {
    /// Create a new [`SessionManager`], restoring open conversations from `global-sidebar.json`.
    pub fn new(port: u16) -> Self {
        let (events_tx, _) = broadcast::channel(512);
        let (bg_tool_tx, bg_tool_rx) = std::sync::mpsc::channel();
        let mut manager = Self {
            assistant: assistant::Coordinator::new(),
            notifier: DesktopNotifier::disabled(),
            started_at: Instant::now(),
            port,
            acp_pool: Arc::new(AcpConnectionPool::new()),
            acp_idle_policy: AcpIdlePolicy::from_env(),
            sessions: Vec::new(),
            settled_expanded: false,
            sidebar_collapsed: false,
            active_session_id: None,
            collapsed_groups: Vec::new(),
            sidebar_dirty: false,
            restore_error: None,
            seq: 0,
            journal: VecDeque::with_capacity(MAX_JOURNAL_EVENTS),
            events_tx,
            clients: HashMap::new(),
            retiring_backends: Vec::new(),
            bg_tool_tx,
            bg_tool_rx,
        };
        if let Err(err) = manager.restore_from_disk() {
            tracing::error!(error = %format_args!("{err:#}"), "session restore failed");
            manager.restore_error = Some(format!("Session restore failed: {err:#}"));
        }
        manager
    }

    fn restore_from_disk(&mut self) -> Result<()> {
        let Some(sidebar) = GlobalSidebarState::load_checked()? else {
            return Ok(());
        };
        let mut sessions = Vec::new();
        let mut seen = BTreeSet::new();
        for id in sidebar.open_session_ids {
            if seen.insert(id.clone()) {
                let path = Session::storage_dir().join(format!("{id}.json"));
                let session = Session::load_from_file(&path)
                    .map_err(|err| anyhow!("load {}: {err}", path.display()))?;
                sessions.push(ManagedSession::from_persisted(session));
            }
        }
        sessions.extend(
            sidebar
                .pending_acp_tabs
                .into_iter()
                .map(ManagedSession::from_pending_acp_tab),
        );
        self.settled_expanded = sidebar.settled_expanded;
        self.sidebar_collapsed = sidebar.sidebar_collapsed;
        self.active_session_id = sidebar.active_session_id;
        self.collapsed_groups = sidebar.collapsed_groups;
        self.sessions = sessions;
        Ok(())
    }

    /// Enable OS desktop notifications for events when no terminal-notifying client is attached.
    pub(crate) fn enable_desktop_notifications(&mut self) {
        self.notifier = DesktopNotifier::system();
    }

    /// Install a custom notifier backend for unit tests.
    #[cfg(test)]
    fn set_notifier_for_test(&mut self, notifier: DesktopNotifier) {
        self.notifier = notifier;
    }

    /// Whether at least one connected client emits local terminal notifications (OSC 777).
    pub(crate) fn has_terminal_notifying_client(&self) -> bool {
        self.clients
            .values()
            .any(|info| info.handles_terminal_notifications)
    }

    /// Subscribe to live broadcast events.
    pub fn subscribe(&self) -> broadcast::Receiver<SequencedEvent> {
        self.events_tx.subscribe()
    }

    /// Register a connected client and return either a delta replay or a full snapshot.
    pub fn register_client(
        &mut self,
        conn_id: String,
        client_id: String,
        active_project_root: Option<PathBuf>,
        since_seq: Option<u64>,
        handles_terminal_notifications: bool,
    ) -> ServerMessage {
        self.clients.insert(
            conn_id,
            ConnectedClientInfo {
                client_id,
                active_project_root,
                handles_terminal_notifications,
            },
        );
        if self.restore_error.is_none()
            && let Some(since) = since_seq
            && since <= self.seq
            && self
                .journal
                .front()
                .is_none_or(|oldest| since + 1 >= oldest.seq)
        {
            let events = self
                .journal
                .iter()
                .filter(|evt| evt.seq > since)
                .cloned()
                .collect();
            return ServerMessage::Replay {
                events,
                current_seq: self.seq,
            };
        }
        self.full_snapshot()
    }

    /// Update a connected client's active project context.
    pub fn update_client_context(&mut self, conn_id: &str, active_project_root: Option<PathBuf>) {
        if let Some(info) = self.clients.get_mut(conn_id) {
            info.active_project_root = active_project_root;
        }
    }

    /// Unregister a disconnected client and release any host tool claims it held.
    pub fn unregister_client(&mut self, conn_id: &str) {
        let Some(removed) = self.clients.remove(conn_id) else {
            return;
        };
        let still_connected = self
            .clients
            .values()
            .any(|info| info.client_id == removed.client_id);
        if still_connected {
            return;
        }
        let mut released = Vec::new();
        for session in &mut self.sessions {
            if let Some(pending) = session.pending_host_tool.as_mut()
                && pending.view.claimed_by.as_deref() == Some(removed.client_id.as_str())
            {
                pending.view.claimed_by = None;
                released.push((session.id.clone(), pending.view.clone()));
            }
        }
        for (session_id, request) in released {
            self.emit(DaemonEvent::HostToolRequested {
                session_id,
                request,
            });
        }
    }

    /// Build a complete state snapshot, or report a failed disk restore to the client.
    pub fn full_snapshot(&self) -> ServerMessage {
        if let Some(message) = &self.restore_error {
            return ServerMessage::Error {
                req_id: None,
                code: "restore_failed".into(),
                message: message.clone(),
            };
        }
        ServerMessage::FullSnapshot {
            seq: self.seq,
            protocol_version: AGENT_DAEMON_PROTOCOL_VERSION,
            daemon_build: teshi_core::version::build_identity(),
            sidebar: self.sidebar_snapshot(),
            sessions: self.sessions.iter().map(ManagedSession::snapshot).collect(),
        }
    }

    fn sidebar_snapshot(&self) -> SidebarSnapshot {
        SidebarSnapshot {
            open_session_ids: self.sessions.iter().map(|s| s.id.clone()).collect(),
            settled_expanded: self.settled_expanded,
            collapsed_groups: self.collapsed_groups.clone(),
        }
    }

    /// Build the `/api/v1/status` response payload.
    pub fn status_response(&self) -> DaemonStatusResponse {
        DaemonStatusResponse {
            protocol_version: AGENT_DAEMON_PROTOCOL_VERSION,
            build_identity: teshi_core::version::build_identity(),
            pid: std::process::id(),
            port: self.port,
            uptime_secs: self.started_at.elapsed().as_secs(),
            connected_clients: self.clients.len(),
            active_acp_connections: self.acp_pool.active_connection_count(),
            idle_acp_connections: self.acp_pool.idle_connection_count(),
            sessions: self.sessions.iter().map(ManagedSession::summary).collect(),
        }
    }

    fn emit(&mut self, event: DaemonEvent) -> u64 {
        self.record_delivery(&event);
        self.maybe_notify_desktop(&event);
        self.seq = self.seq.wrapping_add(1);
        let sequenced = SequencedEvent {
            seq: self.seq,
            event,
        };
        if self.journal.len() >= MAX_JOURNAL_EVENTS {
            self.journal.pop_front();
        }
        self.journal.push_back(sequenced.clone());
        let _ = self.events_tx.send(sequenced);
        self.seq
    }

    /// Dispatch an OS desktop notification when no OSC-777-capable TUI client is attached.
    fn maybe_notify_desktop(&self, event: &DaemonEvent) {
        if !self.notifier.is_enabled() || self.has_terminal_notifying_client() {
            return;
        }
        let copy = teshi_engine::notification_copy(self.notifier.effective_locale());
        let notification = match event {
            DaemonEvent::PermissionRequested {
                session_id,
                permission,
            } => {
                let session_title =
                    self.session_notification_title(session_id, copy.fallback_agent);
                let labels: Vec<&str> = permission
                    .options
                    .iter()
                    .map(teshi_agent::backend::PermissionChoice::display_label)
                    .filter(|label| !label.is_empty())
                    .collect();
                let body = if labels.is_empty() {
                    format!("{session_title}: {}", copy.permission_requested)
                } else {
                    format!("{session_title}: {}", labels.join(" / "))
                };
                DesktopNotification {
                    title: copy.title_approval_required.into(),
                    body,
                    urgency: NotificationUrgency::Critical,
                }
            }
            DaemonEvent::FileChangeRequested { session_id, change } => {
                let session_title =
                    self.session_notification_title(session_id, copy.fallback_agent);
                let detail = match (change.file_path.trim(), change.description.trim()) {
                    ("", "") => copy.file_change_awaiting_approval.to_string(),
                    (path, "") => path.to_string(),
                    ("", desc) => desc.to_string(),
                    (path, desc) => format!("{path} - {desc}"),
                };
                DesktopNotification {
                    title: copy.title_approval_required.into(),
                    body: format!("{session_title}: {detail}"),
                    urgency: NotificationUrgency::Critical,
                }
            }
            DaemonEvent::TurnFailed { session_id, error } => {
                let session_title =
                    self.session_notification_title(session_id, copy.fallback_agent_turn);
                let body = if error.trim().is_empty() {
                    session_title
                } else {
                    format!("{session_title}: {}", error.trim())
                };
                DesktopNotification {
                    title: copy.title_failed.into(),
                    body,
                    urgency: NotificationUrgency::Critical,
                }
            }
            DaemonEvent::TurnCompleted {
                session_id,
                model,
                finish_reason,
                completed_answer_index,
                ..
            } => {
                if finish_reason.as_deref() == Some("cancelled") {
                    return;
                }
                let Ok(idx) = self.find_session_idx(session_id) else {
                    return;
                };
                let session = &self.sessions[idx];
                let session_title =
                    self.session_notification_title(session_id, copy.fallback_agent_turn);
                if completed_answer_index.is_some() {
                    // Only notify on normal completion once the turn exceeded the duration
                    // threshold so quick interactive turns do not spam the notification center.
                    if session.task_elapsed < self.notifier.completed_min_duration() {
                        return;
                    }
                    let body = if model.trim().is_empty() {
                        session_title
                    } else {
                        format!("{session_title} ({})", model.trim())
                    };
                    DesktopNotification {
                        title: copy.title_completed.into(),
                        body,
                        urgency: NotificationUrgency::Normal,
                    }
                } else if let Some(reason) = finish_reason.as_deref()
                    && matches!(
                        reason,
                        "refusal" | "max_tokens" | "length" | "max_turn_requests"
                    )
                {
                    DesktopNotification {
                        title: copy.title_interrupted.into(),
                        body: format!("{session_title} ({reason})"),
                        urgency: NotificationUrgency::Normal,
                    }
                } else {
                    return;
                }
            }
            _ => return,
        };
        self.notifier.send(notification);
    }

    fn session_notification_title(&self, session_id: &str, fallback: &str) -> String {
        self.find_session_idx(session_id)
            .ok()
            .map(|idx| self.sessions[idx].display_title())
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| fallback.to_string())
    }

    fn find_session_idx(&self, session_id: &str) -> Result<usize> {
        self.sessions
            .iter()
            .position(|s| s.id == session_id)
            .ok_or_else(|| anyhow!("unknown session: {session_id}"))
    }

    /// Handle one client RPC command, returning a JSON payload for `Ack`.
    ///
    /// # Errors
    /// Returns domain or runtime errors which are encoded as `ServerMessage::Error`.
    pub fn handle_command(
        &mut self,
        client_id: &str,
        command: DaemonCommand,
    ) -> Result<serde_json::Value> {
        if let Some(message) = &self.restore_error {
            bail!("{message}");
        }
        match command {
            DaemonCommand::CreateSession {
                session_id,
                project_root,
                member_dir,
                workspace_id,
                unassigned_dir,
                backend_kind,
                backend_selected,
                acp_agent_id,
                profile_id,
            } => {
                let id = session_id.unwrap_or_else(ManagedSession::new_id);
                if self.sessions.iter().any(|s| s.id == id) {
                    bail!("session already exists: {id}");
                }
                let now = ManagedSession::now_ms();
                let ts = now.to_string();
                let acp_approval = remembered_acp_approval(backend_kind, acp_agent_id.as_deref());
                let session = ManagedSession {
                    id: id.clone(),
                    created_at: ts,
                    model_label: None,
                    project_root,
                    member_dir: if unassigned_dir { None } else { member_dir },
                    workspace_id: if unassigned_dir { None } else { workspace_id },
                    unassigned_dir,
                    backend_kind,
                    backend_selected,
                    selected_acp_id: acp_agent_id,
                    acp_session_id: None,
                    acp_model: None,
                    profile_id,
                    acp_approval,
                    approval_mode: ApprovalMode::Manual,
                    inject_prompt_sections: true,
                    host_tools_catalog: Vec::new(),
                    last_system_prompt: None,
                    status: SessionStatus::Idle,
                    tool_status: None,
                    task_started: None,
                    task_started_ms: None,
                    task_elapsed: Duration::ZERO,
                    total_input_tokens: 0,
                    total_output_tokens: 0,
                    last_input_tokens: None,
                    last_finish_reason: None,
                    last_stop_detail: None,
                    last_error: None,
                    completed_answers: BTreeSet::new(),
                    generated_title: None,
                    agent_title: None,
                    custom_title: None,
                    settled: false,
                    settled_at: None,
                    last_activity_ms: now,
                    last_runtime_activity: Instant::now(),
                    queue: VecDeque::new(),
                    turn_operation: None,
                    failed_operation: None,
                    backend: AgentBackendRuntime::new(
                        backend_kind,
                        teshi_agent_runtime::max_agent_iterations(),
                    ),
                    retiring_backends: Vec::new(),
                    last_acp_controls: None,
                    connect_failed: false,
                    acp_commands: Vec::new(),
                    plan_entries: Vec::new(),
                    pending_permission: None,
                    pending_host_tool: None,
                    pending_file_change: None,
                    pending_bg_tool: None,
                    latest_visual_observation: None,
                    generation: HeadlessGenerationState::default(),
                    title_job: None,
                    last_completed_seq: 0,
                    last_completion: None,
                    draft: String::new(),
                    selection_warning: None,
                    dirty: false,
                    last_saved: None,
                    persisted_once: false,
                };
                let snap = session.snapshot();
                self.sessions.push(session);
                self.sidebar_dirty = true;
                self.emit(DaemonEvent::SessionCreated {
                    session: Box::new(snap),
                });
                let sidebar = self.sidebar_snapshot();
                self.emit(DaemonEvent::SidebarUpdated { sidebar });
                self.flush_sidebar();
                Ok(serde_json::json!({ "session_id": id }))
            }
            DaemonCommand::OpenSavedSession { session_id } => {
                if let Ok(idx) = self.find_session_idx(&session_id) {
                    return Ok(serde_json::json!({
                        "session_id": self.sessions[idx].id,
                        "already_open": true
                    }));
                }
                let persisted = Session::load_by_id(&session_id)
                    .ok_or_else(|| anyhow!("saved session not found: {session_id}"))?;
                let session = ManagedSession::from_persisted(persisted);
                let snap = session.snapshot();
                self.sessions.push(session);
                self.sidebar_dirty = true;
                self.emit(DaemonEvent::SessionCreated {
                    session: Box::new(snap),
                });
                let sidebar = self.sidebar_snapshot();
                self.emit(DaemonEvent::SidebarUpdated { sidebar });
                self.flush_sidebar();
                Ok(serde_json::json!({ "session_id": session_id, "already_open": false }))
            }
            DaemonCommand::CloseSession {
                session_id,
                force_interrupt,
            } => {
                let idx = self.find_session_idx(&session_id)?;
                if self.sessions[idx].status.is_active() && !force_interrupt {
                    bail!("session is active; confirm interruption to close");
                }
                self.flush_session(idx, true);
                let removed = self.sessions.remove(idx);
                self.retiring_backends.extend(removed.into_live_backends());
                self.sidebar_dirty = true;
                self.emit(DaemonEvent::SessionClosed {
                    session_id: session_id.clone(),
                });
                let sidebar = self.sidebar_snapshot();
                self.emit(DaemonEvent::SidebarUpdated { sidebar });
                self.flush_sidebar();
                Ok(serde_json::json!({ "closed": session_id }))
            }
            DaemonCommand::DeleteSession { session_id } => {
                if let Ok(idx) = self.find_session_idx(&session_id) {
                    let removed = self.sessions.remove(idx);
                    self.retiring_backends.extend(removed.into_live_backends());
                    self.sidebar_dirty = true;
                }
                let _ = Session::delete(&session_id);
                self.emit(DaemonEvent::SessionDeleted {
                    session_id: session_id.clone(),
                });
                let sidebar = self.sidebar_snapshot();
                self.emit(DaemonEvent::SidebarUpdated { sidebar });
                self.flush_sidebar();
                Ok(serde_json::json!({ "deleted": session_id }))
            }
            DaemonCommand::RenameSession {
                session_id,
                custom_title,
            } => {
                let idx = self.find_session_idx(&session_id)?;
                let cleaned = custom_title
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty());
                if let Some(job) = self.sessions[idx].title_job.take() {
                    job.cancel();
                }
                self.sessions[idx].custom_title = cleaned;
                self.sessions[idx].touch_runtime();
                self.sessions[idx].dirty = true;
                let snap = self.sessions[idx].snapshot();
                self.flush_session(idx, true);
                self.emit(DaemonEvent::SessionUpdated {
                    session: Box::new(snap),
                });
                Ok(serde_json::json!({ "renamed": session_id }))
            }
            DaemonCommand::SetSettled {
                session_id,
                settled,
            } => {
                let idx = self.find_session_idx(&session_id)?;
                if settled && !self.sessions[idx].settled {
                    self.record_settled(idx);
                    self.sessions[idx].settled_at = Some(Instant::now());
                } else if !settled {
                    self.sessions[idx].settled_at = None;
                }
                self.sessions[idx].settled = settled;
                self.sessions[idx].touch_runtime();
                self.sessions[idx].dirty = true;
                self.sidebar_dirty = true;
                let snap = self.sessions[idx].snapshot();
                self.flush_session(idx, true);
                self.flush_sidebar();
                self.emit(DaemonEvent::SessionUpdated {
                    session: Box::new(snap),
                });
                Ok(serde_json::json!({ "session_id": session_id, "settled": settled }))
            }
            DaemonCommand::SetDraft { session_id, text } => {
                let idx = self.find_session_idx(&session_id)?;
                let draft_len = text.len();
                // No-op when unchanged: clients throttle per keystroke burst,
                // but a redundant command must not touch the disk.
                if self.sessions[idx].draft != text {
                    self.sessions[idx].draft = text;
                    self.sessions[idx].touch_runtime();
                    self.sessions[idx].dirty = true;
                    self.flush_session(idx, true);
                }
                Ok(serde_json::json!({ "session_id": session_id, "draft_len": draft_len }))
            }
            DaemonCommand::MarkCompletionSeen {
                session_id,
                completed_at_ms,
            } => {
                let idx = self.find_session_idx(&session_id)?;
                let mut marked = false;
                if let Some(completion) = self.sessions[idx].last_completion.as_mut()
                    && completion.completed_at_ms == completed_at_ms
                    && !completion.seen
                {
                    completion.seen = true;
                    marked = true;
                }
                if marked {
                    self.sessions[idx].touch_runtime();
                    self.sessions[idx].dirty = true;
                    self.flush_session(idx, true);
                }
                Ok(serde_json::json!({ "session_id": session_id, "marked": marked }))
            }
            DaemonCommand::SetSidebarPrefs {
                settled_expanded,
                collapsed_groups,
            } => {
                if let Some(val) = settled_expanded {
                    self.settled_expanded = val;
                }
                if let Some(groups) = collapsed_groups {
                    self.collapsed_groups = groups;
                }
                self.sidebar_dirty = true;
                self.flush_sidebar();
                let sidebar = self.sidebar_snapshot();
                self.emit(DaemonEvent::SidebarUpdated { sidebar });
                Ok(serde_json::json!({ "ok": true }))
            }
            DaemonCommand::SwitchBackend {
                session_id,
                backend_kind,
                acp_agent_id,
                project_root,
                approval_mode,
                inject_prompt_sections,
                host_tools,
            } => {
                let idx = self.find_session_idx(&session_id)?;
                let acp_pool = Arc::clone(&self.acp_pool);
                let session = &mut self.sessions[idx];
                session.backend_selected = true;
                if session.backend_kind != backend_kind || session.selected_acp_id != acp_agent_id {
                    session.acp_approval =
                        remembered_acp_approval(backend_kind, acp_agent_id.as_deref());
                }
                session.selected_acp_id = acp_agent_id;
                session.acp_session_id = None;
                session.acp_model = None;
                session.selection_warning = None;
                session.replace_backend(backend_kind);
                if backend_kind == AgentBackendKind::Acp {
                    let setup_res = session
                        .configure_acp(
                            &acp_pool,
                            project_root.as_deref(),
                            approval_mode,
                            inject_prompt_sections,
                            host_tools,
                        )
                        .and_then(|()| session.backend.connect_acp());
                    if let Err(err) = setup_res {
                        let error = err.to_string();
                        tracing::warn!(session_id = %session_id, error = %error, "agent turn failed");
                        session.status = SessionStatus::Error;
                        session.last_error = Some(error.clone());
                        session.selection_warning = Some(error.clone());
                        session.dirty = true;
                        let snap = session.snapshot();
                        self.flush_session(idx, true);
                        self.emit(DaemonEvent::TurnFailed {
                            session_id: session_id.clone(),
                            error,
                        });
                        self.emit(DaemonEvent::SessionUpdated {
                            session: Box::new(snap),
                        });
                        return Err(err);
                    }
                    session.status = SessionStatus::Connecting;
                } else {
                    session.status = SessionStatus::Idle;
                }
                let snap = session.snapshot();
                self.flush_session(idx, true);
                self.emit(DaemonEvent::SessionUpdated {
                    session: Box::new(snap),
                });
                Ok(serde_json::json!({ "session_id": session_id }))
            }
            DaemonCommand::ConnectAcp {
                session_id,
                project_root,
                approval_mode,
                inject_prompt_sections,
                host_tools,
            } => {
                let idx = self.find_session_idx(&session_id)?;
                let acp_pool = Arc::clone(&self.acp_pool);
                let session = &mut self.sessions[idx];
                if session.backend_kind != AgentBackendKind::Acp {
                    bail!("session is not configured for ACP");
                }
                if !session.backend.is_connected() {
                    session.configure_acp(
                        &acp_pool,
                        project_root.as_deref(),
                        approval_mode,
                        inject_prompt_sections,
                        host_tools,
                    )?;
                    session.backend.connect_acp()?;
                    if !session.status.is_active() {
                        session.status = SessionStatus::Connecting;
                    }
                } else {
                    session.touch_runtime();
                }
                let snap = session.snapshot();
                self.emit(DaemonEvent::SessionUpdated {
                    session: Box::new(snap),
                });
                Ok(serde_json::json!({ "connected": true }))
            }
            DaemonCommand::SelectProfile {
                session_id,
                profile_id,
                host_tools,
            } => {
                let idx = self.find_session_idx(&session_id)?;
                if self.sessions[idx].backend_kind == AgentBackendKind::Acp
                    && self.sessions[idx].status.is_active()
                {
                    self.cancel_session_turn(idx);
                }
                let session = &mut self.sessions[idx];
                session.profile_id = profile_id;
                session.backend_selected = true;
                session.host_tools_catalog = host_tools.clone();
                if session.backend_kind == AgentBackendKind::Acp
                    && session.backend.is_connected()
                    && let Ok(executable) = std::env::current_exe()
                {
                    match session.backend.reconnect_acp_host_tools(ToolBridgeConfig {
                        executable,
                        tools: host_tools,
                    }) {
                        Ok(()) => {
                            session.acp_session_id = None;
                            session.last_acp_controls = None;
                            session.status = SessionStatus::Connecting;
                        }
                        Err(err) => {
                            let error = err.to_string();
                            tracing::warn!(session_id = %session_id, error = %error, "agent turn failed");
                            session.status = SessionStatus::Error;
                            session.last_error = Some(error.clone());
                            session.dirty = true;
                            let snap = session.snapshot();
                            self.emit(DaemonEvent::TurnFailed {
                                session_id: session_id.clone(),
                                error,
                            });
                            self.emit(DaemonEvent::SessionUpdated {
                                session: Box::new(snap),
                            });
                            return Err(err);
                        }
                    }
                }
                session.dirty = true;
                let snap = session.snapshot();
                self.flush_session(idx, true);
                self.emit(DaemonEvent::SessionUpdated {
                    session: Box::new(snap),
                });
                Ok(serde_json::json!({ "ok": true }))
            }
            DaemonCommand::SetAcpOption {
                session_id,
                option_id,
                value,
                revision,
            } => {
                let idx = self.find_session_idx(&session_id)?;
                self.sessions[idx].touch_runtime();
                self.sessions[idx]
                    .backend
                    .set_acp_option(&option_id, value, revision)?;
                if let Some(controls) = self.sessions[idx].backend.acp_controls() {
                    self.sessions[idx].last_acp_controls = Some(controls.clone());
                    self.emit(DaemonEvent::AcpControlsUpdated {
                        session_id,
                        controls,
                    });
                }
                Ok(serde_json::json!({ "ok": true }))
            }
            DaemonCommand::SetAcpPolicy { session_id, policy } => {
                let idx = self.find_session_idx(&session_id)?;
                self.sessions[idx].backend.set_acp_policy(policy)?;
                if let Some(controls) = self.sessions[idx].backend.acp_controls() {
                    self.sessions[idx].last_acp_controls = Some(controls.clone());
                    self.emit(DaemonEvent::AcpControlsUpdated {
                        session_id,
                        controls,
                    });
                }
                Ok(serde_json::json!({ "ok": true }))
            }
            DaemonCommand::SetApprovalMode {
                session_id,
                approval_mode,
            } => {
                let idx = self.find_session_idx(&session_id)?;
                self.sessions[idx].approval_mode = approval_mode;
                if self.sessions[idx].backend_kind == AgentBackendKind::Acp {
                    self.sessions[idx].acp_approval = Some(approval_mode);
                    let policy = approval_to_permission_policy(approval_mode);
                    let _ = self.sessions[idx].backend.set_acp_policy(policy);
                }
                self.sessions[idx].touch_runtime();
                self.sessions[idx].dirty = true;
                let snap = self.sessions[idx].snapshot();
                self.flush_session(idx, false);
                self.emit(DaemonEvent::SessionUpdated {
                    session: Box::new(snap),
                });
                Ok(serde_json::json!({ "ok": true }))
            }
            DaemonCommand::AuthenticateAcp {
                session_id,
                method_id,
            } => {
                let idx = self.find_session_idx(&session_id)?;
                self.sessions[idx].backend.authenticate_acp(method_id)?;
                Ok(serde_json::json!({ "ok": true }))
            }
            DaemonCommand::SetInjectPromptSections {
                session_id,
                enabled,
            } => {
                let idx = self.find_session_idx(&session_id)?;
                self.sessions[idx].inject_prompt_sections = enabled;
                let reconnected = self.sessions[idx]
                    .backend
                    .set_inject_prompt_sections(enabled);
                if reconnected {
                    self.sessions[idx].acp_session_id = None;
                    self.sessions[idx].last_acp_controls = None;
                    self.sessions[idx].status = SessionStatus::Connecting;
                    self.sessions[idx].touch_runtime();
                    self.sessions[idx].dirty = true;
                    let snap = self.sessions[idx].snapshot();
                    self.emit(DaemonEvent::SessionUpdated {
                        session: Box::new(snap),
                    });
                }
                Ok(serde_json::json!({ "reconnected": reconnected }))
            }
            DaemonCommand::SendPrompt {
                session_id,
                display_text,
                system_prompt,
                messages,
                tools,
                project_root,
                approval_mode,
                inject_prompt_sections,
                interrupt,
            } => {
                let idx = self.find_session_idx(&session_id)?;
                let mut interrupted = false;
                if self.sessions[idx].status.is_active() {
                    if interrupt && self.sessions[idx].status != SessionStatus::Connecting {
                        // Cancel the active turn cleanly (without draining the queue)
                        // and submit the immediate prompt in the same ACP session.
                        self.cancel_session_turn(idx);
                        interrupted = true;
                    } else {
                        // Dequeue replays only the text, using the session's stored turn
                        // context; record this request's context so a first prompt queued
                        // while connecting is not sent without its system prompt or tools.
                        let session = &mut self.sessions[idx];
                        if system_prompt.is_some() {
                            session.last_system_prompt = system_prompt;
                        }
                        if !tools.is_empty() {
                            session.host_tools_catalog = tools;
                        }
                        session.approval_mode = approval_mode;
                        session.inject_prompt_sections = inject_prompt_sections;
                        if session.project_root.is_none() && !session.unassigned_dir {
                            session.project_root = project_root;
                        }
                        let op = Operation::current()
                            .unwrap_or_else(|| Operation::new(Entry::Daemon, true));
                        op.record("agent_daemon", "queued", "ok", serde_json::Value::Null);
                        if interrupt {
                            // While connecting, prioritize an immediate prompt ahead of
                            // earlier queued items so it runs first once ready.
                            self.sessions[idx]
                                .queue
                                .push_front((display_text, Some(op)));
                        } else {
                            self.sessions[idx].queue.push_back((display_text, Some(op)));
                        }
                        self.sessions[idx].touch_runtime();
                        self.sessions[idx].dirty = true;
                        let queue: Vec<String> = self.sessions[idx]
                            .queue
                            .iter()
                            .map(|(text, _)| text.clone())
                            .collect();
                        self.flush_session(idx, true);
                        self.emit(DaemonEvent::QueueUpdated { session_id, queue });
                        return Ok(serde_json::json!({ "queued": true }));
                    }
                }
                let explicit = (!messages.is_empty()).then(|| {
                    let wire_msgs: Vec<ChatMessage> = messages
                        .into_iter()
                        .map(WireChatMessage::into_chat_message)
                        .collect();
                    if interrupted {
                        // Rebuild the transcript prefix from daemon state so any partial
                        // assistant output preserved by `cancel_session_turn` stays intact
                        // while keeping the caller's final user message (including images).
                        let mut projected = build_projected_chat_messages(
                            self.sessions[idx].backend.messages(),
                            self.sessions[idx].latest_visual_observation.as_ref(),
                        );
                        if let Some(last_user) = wire_msgs.into_iter().last() {
                            projected.push(last_user);
                        }
                        projected
                    } else {
                        wire_msgs
                    }
                });
                self.submit_turn_now(
                    idx,
                    display_text,
                    system_prompt,
                    explicit,
                    tools,
                    project_root.as_deref(),
                    approval_mode,
                    inject_prompt_sections,
                )?;
                Ok(serde_json::json!({ "queued": false, "interrupted": interrupted }))
            }
            DaemonCommand::QueuePrompt {
                session_id,
                text,
                resume_if_idle,
            } => {
                let idx = self.find_session_idx(&session_id)?;
                let op =
                    Operation::current().unwrap_or_else(|| Operation::new(Entry::Daemon, true));
                op.record("agent_daemon", "queued", "ok", serde_json::Value::Null);
                self.sessions[idx].queue.push_back((text, Some(op)));
                self.sessions[idx].touch_runtime();
                self.sessions[idx].dirty = true;
                let queue: Vec<String> = self.sessions[idx]
                    .queue
                    .iter()
                    .map(|(text, _)| text.clone())
                    .collect();
                self.flush_session(idx, true);
                self.emit(DaemonEvent::QueueUpdated {
                    session_id: session_id.clone(),
                    queue,
                });
                if resume_if_idle && !self.sessions[idx].status.is_active() {
                    self.dequeue_and_submit_next(idx);
                }
                Ok(serde_json::json!({ "ok": true }))
            }
            DaemonCommand::PopQueuedPrompt {
                session_id,
                expected_text,
            } => {
                let idx = self.find_session_idx(&session_id)?;
                let removed = if let Some(expected) = expected_text {
                    if let Some(pos) = self.sessions[idx]
                        .queue
                        .iter()
                        .rposition(|(item, _)| item == &expected)
                    {
                        self.sessions[idx].queue.remove(pos)
                    } else {
                        None
                    }
                } else {
                    self.sessions[idx].queue.pop_back()
                };
                if let Some((_, Some(op))) = &removed {
                    op.record(
                        "agent_daemon",
                        "queue_removed",
                        "cancelled",
                        serde_json::Value::Null,
                    );
                }
                let removed = removed.map(|(text, _)| text);
                if removed.is_some() {
                    self.sessions[idx].touch_runtime();
                    self.sessions[idx].dirty = true;
                    let queue: Vec<String> = self.sessions[idx]
                        .queue
                        .iter()
                        .map(|(text, _)| text.clone())
                        .collect();
                    self.flush_session(idx, true);
                    self.emit(DaemonEvent::QueueUpdated { session_id, queue });
                }
                Ok(serde_json::json!({ "removed": removed }))
            }
            DaemonCommand::SendQueuedPromptNow {
                session_id,
                expected_text,
            } => {
                let idx = self.find_session_idx(&session_id)?;
                anyhow::ensure!(
                    self.sessions[idx].status != SessionStatus::Connecting,
                    "agent still connecting"
                );
                let popped = if let Some(expected) = expected_text {
                    if let Some(pos) = self.sessions[idx]
                        .queue
                        .iter()
                        .position(|(item, _)| item == &expected)
                    {
                        self.sessions[idx].queue.remove(pos).map(|item| (pos, item))
                    } else {
                        None
                    }
                } else {
                    self.sessions[idx].queue.pop_front().map(|item| (0, item))
                };
                let Some((popped_pos, (next_prompt, queued_op))) = popped else {
                    return Ok(serde_json::json!({ "sent": false }));
                };
                let was_active = self.sessions[idx].status.is_active();
                if was_active {
                    self.cancel_session_turn(idx);
                }
                let system_prompt = self.sessions[idx].last_system_prompt.clone();
                let tools = self.sessions[idx].host_tools_catalog.clone();
                let project = self.sessions[idx].project_root.clone();
                let approval = self.sessions[idx].approval_mode;
                let inject = self.sessions[idx].inject_prompt_sections;
                let op = queued_op
                    .or_else(Operation::current)
                    .unwrap_or_else(|| Operation::new(Entry::Daemon, true));
                let submit_result = op.enter(|| {
                    self.submit_turn_now(
                        idx,
                        next_prompt.clone(),
                        system_prompt,
                        None,
                        tools,
                        project.as_deref(),
                        approval,
                        inject,
                    )
                });
                if let Err(err) = submit_result {
                    // Roll back the popped item to its original position so a failed dispatch preserves queue order.
                    let restore_at = popped_pos.min(self.sessions[idx].queue.len());
                    self.sessions[idx]
                        .queue
                        .insert(restore_at, (next_prompt, Some(op)));
                    self.sessions[idx].dirty = true;
                    let queue: Vec<String> = self.sessions[idx]
                        .queue
                        .iter()
                        .map(|(text, _)| text.clone())
                        .collect();
                    self.flush_session(idx, true);
                    self.emit(DaemonEvent::QueueUpdated { session_id, queue });
                    return Err(err);
                }
                let remaining: Vec<String> = self.sessions[idx]
                    .queue
                    .iter()
                    .map(|(text, _)| text.clone())
                    .collect();
                self.flush_session(idx, true);
                self.emit(DaemonEvent::QueueUpdated {
                    session_id,
                    queue: remaining,
                });
                Ok(serde_json::json!({ "sent": true, "interrupted": was_active }))
            }
            DaemonCommand::ClearQueue { session_id } => {
                let idx = self.find_session_idx(&session_id)?;
                for (_, op) in self.sessions[idx].queue.drain(..) {
                    if let Some(op) = op {
                        op.record(
                            "agent_daemon",
                            "queue_removed",
                            "cancelled",
                            serde_json::Value::Null,
                        );
                    }
                }
                self.sessions[idx].touch_runtime();
                self.sessions[idx].dirty = true;
                self.flush_session(idx, true);
                self.emit(DaemonEvent::QueueUpdated {
                    session_id,
                    queue: Vec::new(),
                });
                Ok(serde_json::json!({ "ok": true }))
            }
            DaemonCommand::SteerPrompt { session_id, text } => {
                let op =
                    Operation::current().unwrap_or_else(|| Operation::new(Entry::Daemon, true));
                op.record(
                    "agent_daemon",
                    "steer_received",
                    "ok",
                    serde_json::Value::Null,
                );
                op.enter(|| self.steer_session(&session_id, &text))
            }
            DaemonCommand::CancelTurn { session_id } => {
                let idx = self.find_session_idx(&session_id)?;
                self.cancel_session_turn(idx);
                Ok(serde_json::json!({ "cancelled": true }))
            }
            DaemonCommand::RespondPermission {
                session_id,
                request_id,
                option_id,
            } => {
                let idx = self.find_session_idx(&session_id)?;
                let matches_pending = self.sessions[idx]
                    .pending_permission
                    .as_ref()
                    .is_some_and(|p| p.request_id == request_id);
                if !matches_pending {
                    return Ok(serde_json::json!({ "already_resolved": true }));
                }
                let resolved = self.sessions[idx]
                    .backend
                    .respond_permission(request_id, option_id);
                self.sessions[idx].pending_permission = None;
                if self.sessions[idx].status == SessionStatus::WaitingForPermission {
                    self.sessions[idx].status = SessionStatus::Running;
                }
                self.emit(DaemonEvent::PermissionResolved {
                    session_id: session_id.clone(),
                    request_id,
                    resolved_by_client: client_id.to_string(),
                });
                self.emit_status(idx);
                Ok(serde_json::json!({ "resolved": resolved, "already_resolved": false }))
            }
            DaemonCommand::ClaimHostTool {
                session_id,
                call_id,
            } => {
                let idx = self.find_session_idx(&session_id)?;
                let Some(pending) = self.sessions[idx].pending_host_tool.as_mut() else {
                    return Ok(serde_json::json!({ "claimed": false, "reason": "not_pending" }));
                };
                if pending.view.call_id != call_id {
                    return Ok(serde_json::json!({ "claimed": false, "reason": "mismatch" }));
                }
                if let Some(owner) = &pending.view.claimed_by {
                    let already_mine = owner == client_id;
                    return Ok(serde_json::json!({ "claimed": already_mine, "owner": owner }));
                }
                pending.view.claimed_by = Some(client_id.to_string());
                self.emit(DaemonEvent::HostToolClaimed {
                    session_id,
                    call_id,
                    client_id: client_id.to_string(),
                });
                Ok(serde_json::json!({ "claimed": true }))
            }
            DaemonCommand::SubmitHostToolResult {
                session_id,
                call_id,
                result,
                observation_message,
            } => {
                let idx = self.find_session_idx(&session_id)?;
                self.complete_host_tool(idx, &call_id, result, observation_message)?;
                Ok(serde_json::json!({ "ok": true }))
            }
            DaemonCommand::RespondFileChange {
                session_id,
                call_id,
                approved,
            } => {
                let idx = self.find_session_idx(&session_id)?;
                self.complete_file_change(idx, client_id, &call_id, approved)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn submit_turn_now(
        &mut self,
        idx: usize,
        display_text: String,
        system_prompt: Option<String>,
        explicit_messages: Option<Vec<ChatMessage>>,
        tools: Vec<ToolDefinition>,
        fallback_project: Option<&Path>,
        approval_mode: ApprovalMode,
        inject_prompt_sections: bool,
    ) -> Result<()> {
        let acp_pool = Arc::clone(&self.acp_pool);
        let session_id = self.sessions[idx].id.clone();

        if let Some(job) = self.sessions[idx].title_job.take() {
            job.cancel();
        }
        if self.sessions[idx].project_root.is_none() && !self.sessions[idx].unassigned_dir {
            self.sessions[idx].project_root = fallback_project.map(Path::to_path_buf);
        }
        self.sessions[idx].last_system_prompt = system_prompt.clone();
        if !tools.is_empty() {
            self.sessions[idx].host_tools_catalog = tools.clone();
        }

        let user_msg = AiChatMessage {
            role: AiRole::User,
            content: display_text,
            tool_calls: None,
            tool_call_id: None,
            reasoning_content: None,
            source: None,
            activity: None,
            timestamp_ms: Some(teshi_agent_runtime::current_timestamp_ms()),
        };

        let projected = explicit_messages.unwrap_or_else(|| {
            let mut msgs = build_projected_chat_messages(
                self.sessions[idx].backend.messages(),
                self.sessions[idx].latest_visual_observation.as_ref(),
            );
            msgs.push(ChatMessage::text("user", user_msg.content.clone()));
            msgs
        });

        let operation = Operation::current().unwrap_or_else(|| Operation::new(Entry::Daemon, true));
        self.sessions[idx].turn_operation = Some(operation);
        self.sessions[idx].failed_operation = None;
        operation.record("agent_daemon", "submit", "started", serde_json::Value::Null);
        let submit_result: Result<()> = operation.enter(|| {
            match self.sessions[idx].backend_kind {
                AgentBackendKind::Acp => {
                    if !self.sessions[idx].backend.is_connected() {
                        self.sessions[idx].configure_acp(
                            &acp_pool,
                            fallback_project,
                            approval_mode,
                            inject_prompt_sections,
                            tools.clone(),
                        )?;
                    }
                    self.sessions[idx].backend.start()?;
                    let tools_opt = (!tools.is_empty()).then_some(tools);
                    self.sessions[idx]
                        .backend
                        .submit_turn(system_prompt, projected, tools_opt)?;
                }
                AgentBackendKind::Native => {
                    let config = teshi_engine::effective_llm_config()
                        .context("resolve active native LLM configuration")?;
                    let model_changed =
                        self.sessions[idx].model_label.as_deref() != Some(config.model.as_str());
                    self.sessions[idx].model_label = Some(config.model.clone());
                    if !self.sessions[idx].backend.is_connected() || model_changed {
                        self.sessions[idx].backend.attach_native_model(config)?;
                    }
                    self.sessions[idx].backend.start()?;
                    let tools_opt = (!tools.is_empty()).then_some(tools);
                    self.sessions[idx]
                        .backend
                        .submit_turn(system_prompt, projected, tools_opt)?;
                }
            }
            Ok(())
        });

        if let Err(err) = submit_result {
            self.fail_session(idx, err.to_string());
            return Err(err);
        }

        let msg_idx = self.sessions[idx].backend.messages().len();
        self.sessions[idx]
            .backend
            .messages_mut()
            .push(user_msg.clone());
        self.sessions[idx].settled = false;
        self.sessions[idx].settled_at = None;
        self.sessions[idx].last_activity_ms = ManagedSession::now_ms();
        self.sessions[idx].touch_runtime();
        self.sessions[idx].dirty = true;

        self.emit(DaemonEvent::MessageAppended {
            session_id,
            index: msg_idx,
            message: user_msg,
        });

        self.sessions[idx].status = SessionStatus::Running;
        self.sessions[idx].last_error = None;
        self.sessions[idx].task_started = Some(Instant::now());
        self.sessions[idx].task_started_ms = Some(ManagedSession::now_ms());
        self.sessions[idx].task_elapsed = Duration::ZERO;
        self.sessions[idx].tool_status = None;
        self.sessions[idx].plan_entries.clear();
        self.emit_status(idx);
        self.flush_session(idx, true);
        Ok(())
    }

    fn cancel_session_turn(&mut self, idx: usize) {
        let session_id = self.sessions[idx].id.clone();
        let previous = self.sessions[idx].turn_operation.take();
        if let Some(op) = Operation::current() {
            op.record(
                "agent_daemon",
                "cancel_requested",
                "started",
                serde_json::json!({
                    "related_operation_id": previous.map(|turn| turn.operation_id),
                }),
            );
        }
        // Capture any streamed partial output before `backend.cancel()` clears
        // the backend's live partial buffers.
        let partial = std::mem::take(self.sessions[idx].backend.partial_response_mut());
        let reasoning = self.sessions[idx].backend.take_partial_reasoning();
        self.sessions[idx].backend.cancel();
        if let Some(pending) = self.sessions[idx].pending_permission.take() {
            self.emit(DaemonEvent::PermissionResolved {
                session_id: session_id.clone(),
                request_id: pending.request_id,
                resolved_by_client: "daemon".into(),
            });
        }
        if let Some(pending) = self.sessions[idx].pending_host_tool.take() {
            if matches!(pending.kind, PendingHostToolKind::AcpMcp) {
                let _ = self.sessions[idx]
                    .backend
                    .resolve_host_tool(&pending.view.call_id, Err("ACP turn cancelled".into()));
            }
            self.emit(DaemonEvent::HostToolResolved {
                session_id: session_id.clone(),
                call_id: pending.view.call_id,
            });
        }
        if let Some(pending) = self.sessions[idx].pending_file_change.take() {
            if matches!(pending.kind, PendingHostToolKind::AcpMcp) {
                let _ = self.sessions[idx]
                    .backend
                    .resolve_host_tool(&pending.view.call_id, Err("ACP turn cancelled".into()));
            }
            self.emit(DaemonEvent::FileChangeResolved {
                session_id: session_id.clone(),
                call_id: pending.view.call_id,
                approved: false,
                resolved_by_client: "daemon".into(),
            });
        }
        if let Some(bg) = self.sessions[idx].pending_bg_tool.take()
            && matches!(bg.kind, PendingHostToolKind::AcpMcp)
        {
            let _ = self.sessions[idx]
                .backend
                .resolve_host_tool(&bg.call.id, Err("ACP turn cancelled".into()));
        }
        if !partial.is_empty() || !reasoning.is_empty() {
            let msg = AiChatMessage {
                role: AiRole::Assistant,
                content: partial,
                tool_calls: None,
                tool_call_id: None,
                reasoning_content: (!reasoning.is_empty()).then_some(reasoning),
                source: Some("agent_progress".into()),
                activity: None,
                timestamp_ms: Some(teshi_agent_runtime::current_timestamp_ms()),
            };
            let msg_idx = self.sessions[idx].backend.messages().len();
            self.sessions[idx].backend.messages_mut().push(msg.clone());
            self.emit(DaemonEvent::MessageAppended {
                session_id: session_id.clone(),
                index: msg_idx,
                message: msg,
            });
        }
        if let Some(start) = self.sessions[idx].task_started.take() {
            self.sessions[idx].task_elapsed = start.elapsed();
        }
        self.sessions[idx].task_started_ms = None;
        self.sessions[idx].status = SessionStatus::Idle;
        self.sessions[idx].last_error = None;
        self.sessions[idx].tool_status = None;
        self.sessions[idx].last_finish_reason = Some("cancelled".into());
        self.sessions[idx].dirty = true;
        self.emit_status(idx);
        self.flush_session(idx, true);
    }

    fn record_native_tool_outcome(
        &mut self,
        idx: usize,
        assistant_message_index: usize,
        call: &ToolCall,
        result: Result<String, String>,
        observation_message: Option<String>,
    ) {
        let session_id = self.sessions[idx].id.clone();
        let before_len = self.sessions[idx].backend.messages().len();
        let _ = self.sessions[idx].backend.execute_tool_batch(
            assistant_message_index,
            std::slice::from_ref(call),
            |_| AgentToolOutcome {
                result: result.clone(),
                pending_permission: false,
                observation_message: observation_message.clone(),
            },
        );
        let after_msgs = self.sessions[idx].backend.messages()[before_len..].to_vec();
        for (offset, msg) in after_msgs.into_iter().enumerate() {
            self.emit(DaemonEvent::MessageAppended {
                session_id: session_id.clone(),
                index: before_len + offset,
                message: msg,
            });
        }
    }

    fn spawn_background_headless_tool(
        &mut self,
        idx: usize,
        project_root: PathBuf,
        agent_dir: PathBuf,
        call: ToolCall,
        kind: PendingHostToolKind,
    ) {
        let session_id = self.sessions[idx].id.clone();
        let call_id = call.id.clone();
        let tool_name = call.name.clone();
        self.sessions[idx].pending_bg_tool = Some(BackgroundToolState {
            call: call.clone(),
            project_root: project_root.clone(),
            kind,
        });
        self.sessions[idx].status = SessionStatus::Running;
        self.sessions[idx].tool_status = Some(format!("Running {tool_name}..."));
        self.emit_status(idx);

        let tx = self.bg_tool_tx.clone();
        let worker_session_id = session_id.clone();
        let worker_call_id = call_id.clone();
        let spawn_result = std::thread::Builder::new()
            .name(format!("teshi-tool-{tool_name}"))
            .spawn(move || {
                let mut generation = HeadlessGenerationState::default();
                let outcome = execute_tool(&project_root, &agent_dir, &call, &mut generation);
                let _ = tx.send(BackgroundToolCompletion {
                    session_id: worker_session_id,
                    call_id: worker_call_id,
                    outcome,
                });
            });
        if let Err(err) = spawn_result {
            let _ = self.bg_tool_tx.send(BackgroundToolCompletion {
                session_id,
                call_id,
                outcome: HeadlessToolOutcome {
                    result: Err(format!("Failed to spawn background tool worker: {err}")),
                    proposed_file_change: None,
                    ui_hint: None,
                    modified_files: Vec::new(),
                    observation_message: None,
                    visual_observation: None,
                },
            });
        }
    }

    fn poll_background_tools(&mut self) {
        while let Ok(completion) = self.bg_tool_rx.try_recv() {
            let Ok(idx) = self.find_session_idx(&completion.session_id) else {
                continue;
            };
            let matches = self.sessions[idx]
                .pending_bg_tool
                .as_ref()
                .is_some_and(|bg| bg.call.id == completion.call_id);
            if !matches {
                continue;
            }
            let Some(bg) = self.sessions[idx].pending_bg_tool.take() else {
                continue;
            };
            self.sessions[idx].tool_status = None;
            let outcome = completion.outcome;
            if bg.call.name == "observe_page" {
                self.sessions[idx].latest_visual_observation = outcome.visual_observation;
            }
            self.emit_headless_side_effects(
                &completion.session_id,
                &bg.project_root,
                outcome.ui_hint,
                outcome.modified_files,
            );
            let final_result = if let Some(change) = outcome.proposed_file_change {
                let manual = self.sessions[idx]
                    .effective_approval_mode()
                    .requires_manual_approval();
                if manual {
                    let success_message = outcome
                        .result
                        .unwrap_or_else(|err| format!("Applied change: {err}"));
                    self.sessions[idx].pending_file_change = Some(PendingFileChangeState {
                        view: change.clone(),
                        call: bg.call,
                        success_message,
                        observation_message: outcome.observation_message,
                        kind: bg.kind,
                    });
                    self.sessions[idx].status = SessionStatus::WaitingForFileApproval;
                    self.sessions[idx].tool_status =
                        Some(format!("Awaiting approval: {}", change.description));
                    self.emit(DaemonEvent::FileChangeRequested {
                        session_id: completion.session_id,
                        change,
                    });
                    self.emit_status(idx);
                    continue;
                }
                match apply_file_change_to_disk(&change) {
                    Ok(()) => {
                        self.emit(DaemonEvent::ExternalFilesModified {
                            project_root: change.project_root.clone(),
                            paths: vec![change.absolute_path.clone()],
                        });
                        outcome.result
                    }
                    Err(err) => Err(format!("Failed to apply file change: {err}")),
                }
            } else {
                outcome.result
            };

            match bg.kind {
                PendingHostToolKind::AcpMcp => {
                    let _ = self.sessions[idx]
                        .backend
                        .resolve_host_tool(&bg.call.id, final_result);
                    self.emit_status(idx);
                }
                PendingHostToolKind::NativeBatch {
                    assistant_message_index,
                    remaining_calls,
                    system_prompt,
                    tools,
                } => {
                    self.record_native_tool_outcome(
                        idx,
                        assistant_message_index,
                        &bg.call,
                        final_result,
                        outcome.observation_message,
                    );
                    self.drive_native_tool_batch(
                        idx,
                        assistant_message_index,
                        remaining_calls,
                        system_prompt,
                        tools,
                    );
                }
            }
            self.sessions[idx].touch_runtime();
            self.sessions[idx].dirty = true;
        }
    }

    fn emit_headless_side_effects(
        &mut self,
        session_id: &str,
        project_root: &Path,
        ui_hint: Option<crate::protocol::UiHint>,
        modified_files: Vec<PathBuf>,
    ) {
        if let Some(hint) = ui_hint {
            self.emit(DaemonEvent::UiHint {
                session_id: session_id.to_string(),
                project_root: Some(project_root.to_path_buf()),
                hint,
            });
        }
        if !modified_files.is_empty() {
            self.emit(DaemonEvent::ExternalFilesModified {
                project_root: project_root.to_path_buf(),
                paths: modified_files,
            });
        }
    }

    fn drive_native_tool_batch(
        &mut self,
        idx: usize,
        assistant_message_index: usize,
        mut remaining_calls: VecDeque<ToolCall>,
        system_prompt: Option<String>,
        tools: Vec<ToolDefinition>,
    ) {
        let session_id = self.sessions[idx].id.clone();
        while let Some(call) = remaining_calls.pop_front() {
            if is_supported_headless_tool(&call.name) {
                let (project_root, agent_dir) = match self.sessions[idx].tool_roots() {
                    Ok(roots) => roots,
                    Err(err) => {
                        self.record_native_tool_outcome(
                            idx,
                            assistant_message_index,
                            &call,
                            Err(err.to_string()),
                            None,
                        );
                        continue;
                    }
                };
                if is_blocking_headless_tool(&call.name) {
                    self.spawn_background_headless_tool(
                        idx,
                        project_root,
                        agent_dir,
                        call,
                        PendingHostToolKind::NativeBatch {
                            assistant_message_index,
                            remaining_calls,
                            system_prompt,
                            tools,
                        },
                    );
                    return;
                }
                let outcome = execute_tool(
                    &project_root,
                    &agent_dir,
                    &call,
                    &mut self.sessions[idx].generation,
                );
                self.emit_headless_side_effects(
                    &session_id,
                    &project_root,
                    outcome.ui_hint,
                    outcome.modified_files,
                );
                if let Some(change) = outcome.proposed_file_change {
                    let manual = self.sessions[idx]
                        .effective_approval_mode()
                        .requires_manual_approval();
                    if !manual {
                        let final_result = match apply_file_change_to_disk(&change) {
                            Ok(()) => {
                                self.emit(DaemonEvent::ExternalFilesModified {
                                    project_root: change.project_root.clone(),
                                    paths: vec![change.absolute_path.clone()],
                                });
                                outcome.result
                            }
                            Err(err) => Err(format!("Failed to apply file change: {err}")),
                        };
                        self.record_native_tool_outcome(
                            idx,
                            assistant_message_index,
                            &call,
                            final_result,
                            outcome.observation_message,
                        );
                        continue;
                    }
                    let success_message = outcome
                        .result
                        .unwrap_or_else(|err| format!("Applied change: {err}"));
                    self.sessions[idx].pending_file_change = Some(PendingFileChangeState {
                        view: change.clone(),
                        call,
                        success_message,
                        observation_message: outcome.observation_message,
                        kind: PendingHostToolKind::NativeBatch {
                            assistant_message_index,
                            remaining_calls,
                            system_prompt,
                            tools,
                        },
                    });
                    self.sessions[idx].status = SessionStatus::WaitingForFileApproval;
                    self.sessions[idx].tool_status =
                        Some(format!("Awaiting approval: {}", change.description));
                    self.emit(DaemonEvent::FileChangeRequested { session_id, change });
                    self.emit_status(idx);
                    return;
                }
                self.record_native_tool_outcome(
                    idx,
                    assistant_message_index,
                    &call,
                    outcome.result,
                    outcome.observation_message,
                );
            } else {
                let next_view = PendingHostToolView {
                    call_id: call.id.clone(),
                    project_root: self.sessions[idx].project_root.clone(),
                    call,
                    claimed_by: None,
                };
                self.sessions[idx].pending_host_tool = Some(PendingHostToolState {
                    view: next_view.clone(),
                    kind: PendingHostToolKind::NativeBatch {
                        assistant_message_index,
                        remaining_calls,
                        system_prompt,
                        tools,
                    },
                });
                self.sessions[idx].status = SessionStatus::WaitingForHostTool;
                self.sessions[idx].tool_status = Some(format!(
                    "Waiting for client tool {}...",
                    next_view.call.name
                ));
                self.emit(DaemonEvent::HostToolRequested {
                    session_id,
                    request: next_view,
                });
                self.emit_status(idx);
                return;
            }
        }

        let manual = self.sessions[idx]
            .effective_approval_mode()
            .requires_manual_approval();
        let stage = self.sessions[idx].generation.stage;
        let decision = self.sessions[idx]
            .backend
            .after_tools(stage, false, manual, true);
        match decision {
            teshi_agent::backend::AgentBackendDecision::Continue { allow_tools } => {
                let projected = build_projected_chat_messages(
                    self.sessions[idx].backend.messages(),
                    self.sessions[idx].latest_visual_observation.as_ref(),
                );
                let tools_opt = (allow_tools && !tools.is_empty()).then_some(tools);
                self.sessions[idx].status = SessionStatus::Running;
                self.sessions[idx].last_error = None;
                self.sessions[idx].tool_status = None;
                if let Err(err) =
                    self.sessions[idx]
                        .backend
                        .submit_turn(system_prompt, projected, tools_opt)
                {
                    let error = err.to_string();
                    self.record_session_error(idx, &error);
                    self.emit(DaemonEvent::TurnFailed { session_id, error });
                }
                self.emit_status(idx);
            }
            _ => {
                self.sessions[idx].status = SessionStatus::Idle;
                self.sessions[idx].last_error = None;
                self.sessions[idx].tool_status = None;
                self.emit_status(idx);
            }
        }
    }

    fn complete_file_change(
        &mut self,
        idx: usize,
        client_id: &str,
        call_id: &str,
        approved: bool,
    ) -> Result<serde_json::Value> {
        let session_id = self.sessions[idx].id.clone();
        let matches_pending = self.sessions[idx]
            .pending_file_change
            .as_ref()
            .is_some_and(|p| p.view.call_id == call_id);
        if !matches_pending {
            return Ok(serde_json::json!({ "already_resolved": true }));
        }
        let Some(pending) = self.sessions[idx].pending_file_change.take() else {
            return Ok(serde_json::json!({ "already_resolved": true }));
        };

        let (final_result, actually_approved) = if approved {
            match apply_file_change_to_disk(&pending.view) {
                Ok(()) => {
                    self.emit(DaemonEvent::ExternalFilesModified {
                        project_root: pending.view.project_root.clone(),
                        paths: vec![pending.view.absolute_path.clone()],
                    });
                    (Ok(pending.success_message), true)
                }
                Err(err) => (Err(format!("Failed to apply file change: {err}")), false),
            }
        } else {
            (Err("User rejected the change".into()), false)
        };

        self.emit(DaemonEvent::FileChangeResolved {
            session_id: session_id.clone(),
            call_id: call_id.to_string(),
            approved: actually_approved,
            resolved_by_client: client_id.to_string(),
        });

        match pending.kind {
            PendingHostToolKind::AcpMcp => {
                let _ = self.sessions[idx]
                    .backend
                    .resolve_host_tool(call_id, final_result);
                if self.sessions[idx].status == SessionStatus::WaitingForFileApproval {
                    self.sessions[idx].status = SessionStatus::Running;
                    self.sessions[idx].tool_status = None;
                    self.emit_status(idx);
                }
            }
            PendingHostToolKind::NativeBatch {
                assistant_message_index,
                remaining_calls,
                system_prompt,
                tools,
            } => {
                self.record_native_tool_outcome(
                    idx,
                    assistant_message_index,
                    &pending.call,
                    final_result,
                    pending.observation_message,
                );
                self.drive_native_tool_batch(
                    idx,
                    assistant_message_index,
                    remaining_calls,
                    system_prompt,
                    tools,
                );
            }
        }
        self.sessions[idx].dirty = true;
        self.flush_session(idx, false);
        Ok(serde_json::json!({
            "already_resolved": false,
            "approved": actually_approved
        }))
    }

    fn complete_host_tool(
        &mut self,
        idx: usize,
        call_id: &str,
        result: Result<String, String>,
        observation_message: Option<String>,
    ) -> Result<()> {
        let session_id = self.sessions[idx].id.clone();
        let Some(pending) = self.sessions[idx].pending_host_tool.take() else {
            return Ok(());
        };
        if pending.view.call_id != call_id {
            self.sessions[idx].pending_host_tool = Some(pending);
            bail!("mismatched host tool call id: {call_id}");
        }
        self.emit(DaemonEvent::HostToolResolved {
            session_id: session_id.clone(),
            call_id: call_id.to_string(),
        });

        match pending.kind {
            PendingHostToolKind::AcpMcp => {
                let _ = self.sessions[idx]
                    .backend
                    .resolve_host_tool(call_id, result);
                if self.sessions[idx].status == SessionStatus::WaitingForHostTool {
                    self.sessions[idx].status = SessionStatus::Running;
                    self.emit_status(idx);
                }
            }
            PendingHostToolKind::NativeBatch {
                assistant_message_index,
                remaining_calls,
                system_prompt,
                tools,
            } => {
                self.record_native_tool_outcome(
                    idx,
                    assistant_message_index,
                    &pending.view.call,
                    result,
                    observation_message,
                );
                self.drive_native_tool_batch(
                    idx,
                    assistant_message_index,
                    remaining_calls,
                    system_prompt,
                    tools,
                );
            }
        }
        self.sessions[idx].dirty = true;
        self.flush_session(idx, false);
        Ok(())
    }

    fn record_session_error(&mut self, idx: usize, error: &str) {
        tracing::warn!(session_id = %self.sessions[idx].id, error = %error, "agent turn failed");
        self.sessions[idx].status = SessionStatus::Error;
        self.sessions[idx].last_error = Some(error.to_string());
        self.sessions[idx].dirty = true;
    }

    fn fail_session(&mut self, idx: usize, error: impl Into<String>) {
        let error = error.into();
        let error = self.finish_operation_error(idx, error);
        self.record_session_error(idx, &error);
        let session_id = self.sessions[idx].id.clone();
        self.emit(DaemonEvent::TurnFailed { session_id, error });
        self.emit_status(idx);
    }

    fn finish_operation_error(&mut self, idx: usize, error: String) -> String {
        if let Some(op) = self.sessions[idx].turn_operation.take() {
            self.sessions[idx].failed_operation = Some(op.operation_id);
            op.record(
                "agent_daemon",
                "turn_failed",
                "failed",
                serde_json::json!({"error_code":"backend_failed"}),
            );
            format!("{error} [diagnostics {}]", op.operation_id)
        } else {
            error
        }
    }

    fn emit_status(&mut self, idx: usize) {
        let s = &self.sessions[idx];
        let elapsed_ms = s
            .task_started
            .map(|t| t.elapsed().as_millis() as u64)
            .unwrap_or_else(|| s.task_elapsed.as_millis() as u64);
        let event = DaemonEvent::SessionStatusChanged {
            session_id: s.id.clone(),
            status: s.status,
            last_error: s.last_error.clone(),
            tool_status: s.tool_status.clone(),
            task_started_ms: s.task_started_ms,
            task_elapsed_ms: elapsed_ms,
        };
        self.emit(event);
    }

    /// Drive one non-blocking poll tick across all sessions, backends, host tools, and title jobs.
    pub fn poll_tick(&mut self) {
        self.poll_retiring();
        self.poll_background_tools();
        for idx in 0..self.sessions.len() {
            self.poll_session_controls(idx);
            self.poll_session_host_tools(idx);
            self.poll_session_events(idx);
            self.poll_session_title_job(idx);
            self.flush_session(idx, false);
        }
        self.reap_idle_acp_sessions();
        if self.sidebar_dirty {
            self.flush_sidebar();
        }
    }

    fn reap_idle_acp_sessions(&mut self) {
        let now = Instant::now();
        let policy = self.acp_idle_policy;
        let mut retired = Vec::new();
        for idx in 0..self.sessions.len() {
            let session = &self.sessions[idx];
            if session.backend_kind != AgentBackendKind::Acp || !session.backend.is_connected() {
                continue;
            }
            if session.status.is_active()
                || session.pending_permission.is_some()
                || session.pending_host_tool.is_some()
                || session.pending_file_change.is_some()
                || session.pending_bg_tool.is_some()
                || !session.queue.is_empty()
            {
                continue;
            }
            let expired = if session.settled {
                policy.settled_idle_timeout.is_some_and(|timeout| {
                    let idle_since = session
                        .settled_at
                        .map_or(session.last_runtime_activity, |settled_at| {
                            settled_at.max(session.last_runtime_activity)
                        });
                    now.saturating_duration_since(idle_since) >= timeout
                })
            } else {
                policy.session_idle_timeout.is_some_and(|timeout| {
                    now.saturating_duration_since(session.last_runtime_activity) >= timeout
                })
            };
            if expired {
                self.sessions[idx].retire_idle_acp_backend();
                let snap = self.sessions[idx].snapshot();
                self.flush_session(idx, true);
                retired.push(snap);
            }
        }
        for snap in retired {
            self.emit(DaemonEvent::SessionUpdated {
                session: Box::new(snap),
            });
        }
    }

    fn poll_retiring(&mut self) {
        self.acp_pool.poll_shutdown();
        self.retiring_backends.retain_mut(|b| {
            b.poll_shutdown();
            b.shutdown_pending()
        });
        for session in &mut self.sessions {
            session.poll_shutdown();
        }
    }

    fn poll_session_controls(&mut self, idx: usize) {
        if self.sessions[idx].backend_kind != AgentBackendKind::Acp {
            return;
        }
        let Some(controls) = self.sessions[idx].backend.acp_controls() else {
            return;
        };
        if self.sessions[idx].last_acp_controls.as_ref() == Some(&controls) {
            return;
        }
        self.sessions[idx].touch_runtime();
        let session_id = self.sessions[idx].id.clone();
        if let Some(remote_id) = controls.session_id.clone()
            && self.sessions[idx].acp_session_id.as_deref() != Some(remote_id.as_str())
        {
            self.sessions[idx].acp_session_id = Some(remote_id);
            self.sessions[idx].touch_runtime();
            self.sessions[idx].dirty = true;
            self.sidebar_dirty = true;
        }
        if let Some(model) = controls
            .config
            .options
            .iter()
            .find(|o| o.category.as_deref() == Some("model") || o.id == "model")
            .map(|o| o.current.clone())
        {
            self.sessions[idx].acp_model = Some(model);
            self.sessions[idx].touch_runtime();
            self.sessions[idx].dirty = true;
        }
        let status = self.sessions[idx].status;
        let connect_failed = self.sessions[idx].connect_failed;
        let mut drain_queue = false;
        if controls.ready
            && (status == SessionStatus::Connecting
                || (connect_failed && status == SessionStatus::Error))
        {
            // Prompts sent while connecting were queued because `Connecting` counts as
            // active; only turn completion drains the queue otherwise, so drain here.
            self.sessions[idx].connect_failed = false;
            self.sessions[idx].status = SessionStatus::Idle;
            self.sessions[idx].last_error = None;
            self.sessions[idx].tool_status = None;
            self.emit_status(idx);
            drain_queue = true;
        } else if status == SessionStatus::Connecting
            && !controls.pending
            && (controls.error.is_some() || controls.auth_required)
        {
            // A failed or auth-gated connection must leave `Connecting`, or the session
            // would stay active forever. The queue is kept for the next ready transition.
            self.sessions[idx].connect_failed = true;
            self.sessions[idx].status = SessionStatus::Error;
            self.sessions[idx].last_error = controls.error.clone();
            if let Some(error) = controls.error.as_deref() {
                tracing::warn!(session_id = %self.sessions[idx].id, error = %error, "ACP connection failed");
            }
            self.sessions[idx].tool_status = controls.error.clone();
            self.emit_status(idx);
        }
        self.sessions[idx].last_acp_controls = Some(controls.clone());
        self.emit(DaemonEvent::AcpControlsUpdated {
            session_id,
            controls,
        });
        // Clients should observe the ready controls before the drained turn starts.
        if drain_queue {
            self.dequeue_and_submit_next(idx);
        }
    }

    fn poll_session_host_tools(&mut self, idx: usize) {
        if let Some(bg) = &self.sessions[idx].pending_bg_tool {
            if matches!(bg.kind, PendingHostToolKind::AcpMcp)
                && !self.sessions[idx].backend.host_tool_is_pending(&bg.call.id)
            {
                self.sessions[idx].pending_bg_tool = None;
                self.sessions[idx].tool_status = None;
                self.emit_status(idx);
            }
            return;
        }
        if self.sessions[idx].pending_file_change.is_some() {
            if let Some(pending) = &self.sessions[idx].pending_file_change
                && matches!(pending.kind, PendingHostToolKind::AcpMcp)
                && !self.sessions[idx]
                    .backend
                    .host_tool_is_pending(&pending.view.call_id)
            {
                let call_id = pending.view.call_id.clone();
                let session_id = self.sessions[idx].id.clone();
                self.sessions[idx].pending_file_change = None;
                if self.sessions[idx].status == SessionStatus::WaitingForFileApproval {
                    self.sessions[idx].status = SessionStatus::Running;
                    self.sessions[idx].tool_status = None;
                    self.emit_status(idx);
                }
                self.emit(DaemonEvent::FileChangeResolved {
                    session_id,
                    call_id,
                    approved: false,
                    resolved_by_client: "daemon".into(),
                });
            }
            return;
        }
        if self.sessions[idx].pending_host_tool.is_some() {
            // Check if a parked ACP MCP call was cancelled/dropped by the agent.
            if let Some(pending) = &self.sessions[idx].pending_host_tool
                && matches!(pending.kind, PendingHostToolKind::AcpMcp)
                && !self.sessions[idx]
                    .backend
                    .host_tool_is_pending(&pending.view.call_id)
            {
                let call_id = pending.view.call_id.clone();
                let session_id = self.sessions[idx].id.clone();
                self.sessions[idx].pending_host_tool = None;
                if self.sessions[idx].status == SessionStatus::WaitingForHostTool {
                    self.sessions[idx].status = SessionStatus::Running;
                    self.emit_status(idx);
                }
                self.emit(DaemonEvent::HostToolResolved {
                    session_id,
                    call_id,
                });
            }
            return;
        }
        if let Some(request) = self.sessions[idx].backend.host_tool_request() {
            if !request.is_pending() {
                return;
            }
            if self.sessions[idx].backend.status() != AgentBackendStatus::Running {
                request.respond(Err("ACP conversation has no active turn".into()));
                return;
            }
            let session_id = self.sessions[idx].id.clone();
            if is_supported_headless_tool(&request.call.name) {
                let (project_root, agent_dir) = match self.sessions[idx].tool_roots() {
                    Ok(roots) => roots,
                    Err(err) => {
                        request.respond(Err(err.to_string()));
                        return;
                    }
                };
                if is_blocking_headless_tool(&request.call.name) {
                    let call = request.call.clone();
                    self.sessions[idx].backend.defer_host_tool(request);
                    self.spawn_background_headless_tool(
                        idx,
                        project_root,
                        agent_dir,
                        call,
                        PendingHostToolKind::AcpMcp,
                    );
                    return;
                }
                let outcome = execute_tool(
                    &project_root,
                    &agent_dir,
                    &request.call,
                    &mut self.sessions[idx].generation,
                );
                self.emit_headless_side_effects(
                    &session_id,
                    &project_root,
                    outcome.ui_hint,
                    outcome.modified_files,
                );
                if let Some(change) = outcome.proposed_file_change {
                    let manual = self.sessions[idx]
                        .effective_approval_mode()
                        .requires_manual_approval();
                    if !manual {
                        match apply_file_change_to_disk(&change) {
                            Ok(()) => {
                                self.emit(DaemonEvent::ExternalFilesModified {
                                    project_root: change.project_root.clone(),
                                    paths: vec![change.absolute_path.clone()],
                                });
                                request.respond(outcome.result);
                            }
                            Err(err) => {
                                request.respond(Err(format!("Failed to apply file change: {err}")));
                            }
                        }
                        return;
                    }
                    let call = request.call.clone();
                    let success_message = outcome
                        .result
                        .unwrap_or_else(|err| format!("Applied change: {err}"));
                    self.sessions[idx].backend.defer_host_tool(request);
                    self.sessions[idx].pending_file_change = Some(PendingFileChangeState {
                        view: change.clone(),
                        call,
                        success_message,
                        observation_message: outcome.observation_message,
                        kind: PendingHostToolKind::AcpMcp,
                    });
                    self.sessions[idx].status = SessionStatus::WaitingForFileApproval;
                    self.sessions[idx].tool_status =
                        Some(format!("Awaiting approval: {}", change.description));
                    self.emit(DaemonEvent::FileChangeRequested { session_id, change });
                    self.emit_status(idx);
                } else {
                    request.respond(outcome.result);
                }
                return;
            }
            let view = PendingHostToolView {
                call_id: request.call.id.clone(),
                project_root: self.sessions[idx].project_root.clone(),
                call: request.call.clone(),
                claimed_by: None,
            };
            self.sessions[idx].backend.defer_host_tool(request);
            self.sessions[idx].pending_host_tool = Some(PendingHostToolState {
                view: view.clone(),
                kind: PendingHostToolKind::AcpMcp,
            });
            self.sessions[idx].status = SessionStatus::WaitingForHostTool;
            self.sessions[idx].tool_status =
                Some(format!("Waiting for client tool {}...", view.call.name));
            self.emit(DaemonEvent::HostToolRequested {
                session_id,
                request: view,
            });
            self.emit_status(idx);
        }
    }

    fn poll_session_events(&mut self, idx: usize) {
        let session_id = self.sessions[idx].id.clone();
        let was_connecting = self.sessions[idx].status == SessionStatus::Connecting;
        self.drain_session_events(idx, &session_id);
        // Connection failures surface as backend events; remember them so the next
        // `ready` controls transition still drains prompts queued while connecting.
        if was_connecting && self.sessions[idx].status == SessionStatus::Error {
            self.sessions[idx].connect_failed = true;
        }
    }

    fn flush_pending_acp_reasoning_update(
        &mut self,
        idx: usize,
        session_id: &str,
        pending: &mut Option<usize>,
    ) {
        let Some(msg_idx) = pending.take() else {
            return;
        };
        if let Some(msg) = self.sessions[idx].backend.messages().get(msg_idx).cloned() {
            self.emit(DaemonEvent::MessageUpdated {
                session_id: session_id.to_string(),
                index: msg_idx,
                message: msg,
            });
        }
    }

    fn drain_session_events(&mut self, idx: usize, session_id: &str) {
        let session_id = session_id.to_string();
        let mut pending_acp_reasoning_update: Option<usize> = None;
        loop {
            let before_len = self.sessions[idx].backend.messages().len();
            let next_event = match self.sessions[idx].backend.try_next_event() {
                Ok(None) | Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Ok(Some(AgentBackendEvent::Ignored)) => continue,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.flush_pending_acp_reasoning_update(
                        idx,
                        &session_id,
                        &mut pending_acp_reasoning_update,
                    );
                    if self.sessions[idx].status.is_active() {
                        self.fail_session(idx, "Agent backend disconnected");
                    }
                    break;
                }
                Ok(Some(event)) => event,
            };

            self.sessions[idx].touch_runtime();
            self.sessions[idx].dirty = true;
            // Emit any messages newly appended inside `AgentBackendRuntime::try_next_event`
            // (for example, ACP reasoning/activity records or completed assistant replies).
            let after_len = self.sessions[idx].backend.messages().len();
            if after_len > before_len {
                self.flush_pending_acp_reasoning_update(
                    idx,
                    &session_id,
                    &mut pending_acp_reasoning_update,
                );
                let appended =
                    self.sessions[idx].backend.messages()[before_len..after_len].to_vec();
                for (offset, msg) in appended.into_iter().enumerate() {
                    self.emit(DaemonEvent::MessageAppended {
                        session_id: session_id.clone(),
                        index: before_len + offset,
                        message: msg,
                    });
                }
            }
            if !matches!(next_event, AgentBackendEvent::ReasoningChunk { .. }) {
                self.flush_pending_acp_reasoning_update(
                    idx,
                    &session_id,
                    &mut pending_acp_reasoning_update,
                );
            }

            match next_event {
                AgentBackendEvent::MessageChunk { content } => {
                    if !content.is_empty() {
                        self.emit(DaemonEvent::StreamDelta {
                            session_id: session_id.clone(),
                            is_reasoning: false,
                            delta: content,
                        });
                    }
                }
                AgentBackendEvent::ReasoningChunk { content } => {
                    let is_acp_reasoning = self.sessions[idx]
                        .backend
                        .messages()
                        .last()
                        .is_some_and(|m| m.source.as_deref() == Some("acp_reasoning"))
                        && self.sessions[idx].backend.partial_reasoning().is_empty();
                    if is_acp_reasoning {
                        if after_len == before_len {
                            pending_acp_reasoning_update = after_len.checked_sub(1);
                            if !content.is_empty() {
                                self.emit(DaemonEvent::StreamDelta {
                                    session_id: session_id.clone(),
                                    is_reasoning: true,
                                    delta: content,
                                });
                            }
                        }
                    } else if !content.is_empty() {
                        self.emit(DaemonEvent::StreamDelta {
                            session_id: session_id.clone(),
                            is_reasoning: true,
                            delta: content,
                        });
                    }
                }
                AgentBackendEvent::PermissionRequest {
                    request_id,
                    options,
                    summary,
                } => {
                    let permission = PendingPermissionView {
                        summary,
                        request_id,
                        options,
                    };
                    self.sessions[idx].pending_permission = Some(permission.clone());
                    self.sessions[idx].status = SessionStatus::WaitingForPermission;
                    self.sessions[idx].tool_status = Some("Waiting for permission...".into());
                    self.emit(DaemonEvent::PermissionRequested {
                        session_id: session_id.clone(),
                        permission,
                    });
                    self.emit_status(idx);
                }
                AgentBackendEvent::ExternalToolActivity {
                    tool_call_id,
                    title,
                    status,
                    ..
                } => {
                    self.sessions[idx].tool_status =
                        external_tool_status_label(title, status.as_deref());
                    // If an existing ACP activity message was updated in place, emit `MessageUpdated`.
                    if let Some(call_id) = tool_call_id
                        && let Some((msg_idx, msg)) = self.sessions[idx]
                            .backend
                            .messages()
                            .iter()
                            .enumerate()
                            .rev()
                            .find(|(_, m)| {
                                m.source.as_deref() == Some("acp_activity")
                                    && m.tool_call_id.as_deref() == Some(call_id.as_str())
                            })
                    {
                        let msg = msg.clone();
                        self.emit(DaemonEvent::MessageUpdated {
                            session_id: session_id.clone(),
                            index: msg_idx,
                            message: msg,
                        });
                    }
                    self.emit_status(idx);
                }
                AgentBackendEvent::ToolActivity {
                    tool_calls,
                    assistant_message_index,
                    finish_reason,
                } => {
                    self.sessions[idx].last_finish_reason = finish_reason;
                    let remaining: VecDeque<ToolCall> = tool_calls.into();
                    let system_prompt = self.sessions[idx].last_system_prompt.clone();
                    let tools = self.sessions[idx].host_tools_catalog.clone();
                    self.drive_native_tool_batch(
                        idx,
                        assistant_message_index,
                        remaining,
                        system_prompt,
                        tools,
                    );
                }
                AgentBackendEvent::AvailableCommands { commands } => {
                    self.sessions[idx].acp_commands = commands.clone();
                    self.emit(DaemonEvent::AcpCommandsUpdated {
                        session_id: session_id.clone(),
                        commands,
                    });
                }
                AgentBackendEvent::PlanUpdate { entries } => {
                    self.sessions[idx].plan_entries = entries.clone();
                    self.emit(DaemonEvent::PlanUpdated {
                        session_id: session_id.clone(),
                        entries,
                    });
                }
                AgentBackendEvent::SessionTitle { title } => {
                    if let Some(job) = self.sessions[idx].title_job.take() {
                        job.cancel();
                    }
                    self.sessions[idx].agent_title = title
                        .map(|t| t.trim().to_string())
                        .filter(|t| !t.is_empty());
                    self.sessions[idx].touch_runtime();
                    self.sessions[idx].dirty = true;
                    let snap = self.sessions[idx].snapshot();
                    self.emit(DaemonEvent::SessionUpdated {
                        session: Box::new(snap),
                    });
                }
                AgentBackendEvent::Retrying {
                    attempt,
                    max_attempts,
                    delay,
                    reason,
                } => {
                    self.sessions[idx].tool_status =
                        Some(format!("Retrying ({attempt}/{max_attempts}): {reason}"));
                    self.emit(DaemonEvent::TurnRetrying {
                        session_id: session_id.clone(),
                        attempt,
                        max_attempts,
                        delay_ms: delay.as_millis() as u64,
                        reason,
                    });
                    self.emit_status(idx);
                }
                AgentBackendEvent::Completed {
                    model,
                    input_tokens,
                    output_tokens,
                    finish_reason,
                    detail,
                } => {
                    if let Some(op) = self.sessions[idx].turn_operation.take() {
                        op.record(
                            "agent_daemon",
                            "turn_settled",
                            "ok",
                            serde_json::Value::Null,
                        );
                    }
                    let completed_normally = !matches!(
                        finish_reason.as_deref(),
                        Some(
                            "cancelled" | "refusal" | "max_tokens" | "length" | "max_turn_requests"
                        )
                    );
                    if let Some(start) = self.sessions[idx].task_started.take() {
                        self.sessions[idx].task_elapsed = start.elapsed();
                    }
                    self.sessions[idx].task_started_ms = None;
                    self.sessions[idx].status = SessionStatus::Idle;
                    self.sessions[idx].last_error = None;
                    self.sessions[idx].tool_status = None;
                    self.sessions[idx].pending_permission = None;
                    self.sessions[idx].pending_bg_tool = None;
                    if let Some(pending) = self.sessions[idx].pending_host_tool.take() {
                        if matches!(pending.kind, PendingHostToolKind::AcpMcp) {
                            let _ = self.sessions[idx].backend.resolve_host_tool(
                                &pending.view.call_id,
                                Err("Turn completed".into()),
                            );
                        }
                        self.emit(DaemonEvent::HostToolResolved {
                            session_id: session_id.clone(),
                            call_id: pending.view.call_id,
                        });
                    }
                    if let Some(pending) = self.sessions[idx].pending_file_change.take() {
                        self.emit(DaemonEvent::FileChangeResolved {
                            session_id: session_id.clone(),
                            call_id: pending.view.call_id,
                            approved: false,
                            resolved_by_client: "daemon".into(),
                        });
                    }
                    self.sessions[idx].last_finish_reason = finish_reason.clone();
                    self.sessions[idx].last_stop_detail = detail.clone().filter(|d| !d.is_empty());
                    self.sessions[idx].total_input_tokens += u64::from(input_tokens.unwrap_or(0));
                    self.sessions[idx].total_output_tokens += u64::from(output_tokens.unwrap_or(0));
                    self.sessions[idx].last_input_tokens = input_tokens;
                    let now_ms = ManagedSession::now_ms();
                    self.sessions[idx].last_activity_ms = now_ms;
                    let completed_answer_index = if completed_normally {
                        let answer = latest_answer_index(self.sessions[idx].backend.messages());
                        if let Some(answer_idx) = answer {
                            self.sessions[idx].completed_answers.insert(answer_idx);
                        }
                        answer
                    } else {
                        None
                    };
                    let seq = self.emit(DaemonEvent::TurnCompleted {
                        session_id: session_id.clone(),
                        model,
                        input_tokens,
                        output_tokens,
                        finish_reason,
                        detail,
                        completed_answer_index,
                        last_activity_ms: now_ms,
                    });
                    if completed_normally {
                        self.sessions[idx].last_completed_seq = seq;
                        // Record the completion so the unread ✓ survives every
                        // client disconnecting; clients acknowledge it later
                        // through MarkCompletionSeen.
                        if let Some(answer_idx) = completed_answer_index {
                            self.sessions[idx].last_completion =
                                Some(teshi_agent_runtime::session::PersistedCompletion {
                                    answer_index: answer_idx,
                                    completed_at_ms: now_ms,
                                    seen: false,
                                });
                        }
                        self.maybe_start_title_refresh(idx);
                    }
                    self.emit_status(idx);
                    self.flush_session(idx, true);

                    // Auto-dequeue next queued prompt even when zero clients are attached.
                    if completed_normally {
                        self.dequeue_and_submit_next(idx);
                    }
                }
                AgentBackendEvent::Failed(error) => {
                    let error = self.finish_operation_error(idx, error);
                    if let Some(start) = self.sessions[idx].task_started.take() {
                        self.sessions[idx].task_elapsed = start.elapsed();
                    }
                    self.sessions[idx].task_started_ms = None;
                    self.sessions[idx].tool_status = None;
                    self.sessions[idx].pending_permission = None;
                    self.sessions[idx].pending_bg_tool = None;
                    if let Some(pending) = self.sessions[idx].pending_host_tool.take() {
                        if matches!(pending.kind, PendingHostToolKind::AcpMcp) {
                            let _ = self.sessions[idx].backend.resolve_host_tool(
                                &pending.view.call_id,
                                Err("Turn failed".into()),
                            );
                        }
                        self.emit(DaemonEvent::HostToolResolved {
                            session_id: session_id.clone(),
                            call_id: pending.view.call_id,
                        });
                    }
                    if let Some(pending) = self.sessions[idx].pending_file_change.take() {
                        self.emit(DaemonEvent::FileChangeResolved {
                            session_id: session_id.clone(),
                            call_id: pending.view.call_id,
                            approved: false,
                            resolved_by_client: "daemon".into(),
                        });
                    }
                    self.record_session_error(idx, &error);
                    self.emit(DaemonEvent::TurnFailed {
                        session_id: session_id.clone(),
                        error,
                    });
                    self.emit_status(idx);
                    self.flush_session(idx, true);
                }
                AgentBackendEvent::Ignored => {}
            }
        }
        self.flush_pending_acp_reasoning_update(
            idx,
            &session_id,
            &mut pending_acp_reasoning_update,
        );
    }

    fn dequeue_and_submit_next(&mut self, idx: usize) {
        let Some((next_prompt, operation)) = self.sessions[idx].queue.pop_front() else {
            return;
        };
        let session_id = self.sessions[idx].id.clone();
        let remaining: Vec<String> = self.sessions[idx]
            .queue
            .iter()
            .map(|(text, _)| text.clone())
            .collect();
        self.emit(DaemonEvent::QueueUpdated {
            session_id: session_id.clone(),
            queue: remaining,
        });
        let system_prompt = self.sessions[idx].last_system_prompt.clone();
        let tools = self.sessions[idx].host_tools_catalog.clone();
        let project = self.sessions[idx].project_root.clone();
        let approval = self.sessions[idx].approval_mode;
        let inject = self.sessions[idx].inject_prompt_sections;
        let op = operation.unwrap_or_else(|| Operation::new(Entry::Daemon, true));
        let _ = op.enter(|| {
            self.submit_turn_now(
                idx,
                next_prompt,
                system_prompt,
                None,
                tools,
                project.as_deref(),
                approval,
                inject,
            )
        });
    }

    fn maybe_start_title_refresh(&mut self, idx: usize) {
        if !self.sessions[idx].allows_auto_title() {
            return;
        }
        let transcript = chat_title::conversation_transcript(self.sessions[idx].backend.messages());
        if transcript.is_empty() {
            return;
        }
        let Ok(config) = teshi_engine::effective_llm_config() else {
            return;
        };
        let existing = self.sessions[idx].generated_title.as_deref();
        self.sessions[idx].title_job = chat_title::start_job(config, transcript, existing);
    }

    fn poll_session_title_job(&mut self, idx: usize) {
        let Some(job) = self.sessions[idx].title_job.as_mut() else {
            return;
        };
        match job.poll() {
            PollResult::Pending => {}
            PollResult::Done(title) => {
                self.sessions[idx].title_job = None;
                if !title.is_empty() && self.sessions[idx].allows_auto_title() {
                    self.sessions[idx].generated_title = Some(title);
                    self.sessions[idx].touch_runtime();
                    self.sessions[idx].dirty = true;
                    let snap = self.sessions[idx].snapshot();
                    self.flush_session(idx, true);
                    self.emit(DaemonEvent::SessionUpdated {
                        session: Box::new(snap),
                    });
                }
            }
            PollResult::Failed => {
                self.sessions[idx].title_job = None;
            }
        }
    }

    fn flush_session(&mut self, idx: usize, force: bool) {
        if !self.sessions[idx].dirty {
            return;
        }
        if !force
            && self.sessions[idx]
                .last_saved
                .is_some_and(|last| last.elapsed() < STREAM_SAVE_DEBOUNCE)
        {
            return;
        }
        if let Some(persisted) = self.sessions[idx].to_persisted_session() {
            if let Err(err) = persisted.save() {
                tracing::warn!(session_id = %self.sessions[idx].id, error = %err, "failed to save session");
                return;
            }
            if !self.sessions[idx].persisted_once {
                self.sessions[idx].persisted_once = true;
                self.sidebar_dirty = true;
            }
        }
        self.sessions[idx].dirty = false;
        self.sessions[idx].last_saved = Some(Instant::now());
    }

    fn flush_sidebar(&mut self) {
        if self.restore_error.is_some() {
            return;
        }
        let mut open_session_ids = Vec::new();
        let mut pending_acp_tabs = Vec::new();
        for session in &self.sessions {
            if session.persisted_once || !session.backend.messages().is_empty() {
                open_session_ids.push(session.id.clone());
            } else if let Some(tab) = session.to_pending_acp_tab() {
                pending_acp_tabs.push(tab);
            }
        }
        let active_session_id = self
            .active_session_id
            .as_ref()
            .filter(|id| open_session_ids.contains(id))
            .cloned()
            .or_else(|| open_session_ids.first().cloned());
        let state = GlobalSidebarState {
            open_session_ids,
            active_session_id,
            pending_acp_tabs,
            active_pending_acp_index: None,
            sidebar_collapsed: self.sidebar_collapsed,
            settled_expanded: self.settled_expanded,
            collapsed_groups: self.collapsed_groups.clone(),
        };
        if let Err(err) = state.save() {
            tracing::warn!(error = %err, "failed to save global-sidebar.json");
        }
        self.sidebar_dirty = false;
    }

    /// Persist all sessions and gracefully tear down every live backend and the ACP pool.
    pub fn shutdown_all(&mut self) {
        for idx in 0..self.sessions.len() {
            self.sessions[idx].dirty = true;
            self.flush_session(idx, true);
            if let Some(job) = self.sessions[idx].title_job.take() {
                job.cancel();
            }
            self.sessions[idx].backend.request_shutdown();
            for backend in &mut self.sessions[idx].retiring_backends {
                backend.request_shutdown();
            }
        }
        self.flush_sidebar();
        self.acp_pool.request_shutdown();

        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            self.poll_retiring();
            let any_pending = self
                .sessions
                .iter()
                .any(|s| s.backend.shutdown_pending() || !s.retiring_backends.is_empty())
                || !self.retiring_backends.is_empty()
                || self.acp_pool.shutdown_pending();
            if !any_pending {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Project a host tool may write: the session's own root, never another client's cwd.
fn session_bound_project_root(
    unassigned_dir: bool,
    project_root: Option<&Path>,
    member_dir: Option<&Path>,
) -> Option<PathBuf> {
    if unassigned_dir {
        return None;
    }
    project_root.or(member_dir).map(Path::to_path_buf)
}

/// Format the transient live `tool_status` banner for an external (ACP) tool update.
///
/// Mirrors standalone TUI handling (`crates/teshi-tui/src/app.rs`): terminal tool states
/// clear the banner so completed tools do not linger with a wait spinner while the model
/// prepares its next step.
fn external_tool_status_label(title: String, status: Option<&str>) -> Option<String> {
    if matches!(
        status,
        Some("completed" | "failed" | "cancelled" | "canceled")
    ) {
        return None;
    }
    Some(match status {
        Some(st) if !st.is_empty() => format!("{title} ({st})"),
        _ => title,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn persisted_session_with(state: Session) -> Session {
        state
    }

    #[test]
    fn persisted_completion_and_draft_round_trip() {
        let mut session = Session::from_messages(
            vec![teshi_agent_runtime::AiChatMessage {
                role: teshi_agent_runtime::AiRole::User,
                content: "hello".into(),
                tool_calls: None,
                tool_call_id: None,
                reasoning_content: None,
                source: None,
                activity: None,
                timestamp_ms: Some(1),
            }],
            Some("test-model".into()),
        );
        session.last_completion = Some(teshi_agent_runtime::session::PersistedCompletion {
            answer_index: 1,
            completed_at_ms: 1735000000000,
            seen: false,
        });
        session.draft = "unsent composer body".into();
        let managed = ManagedSession::from_persisted(persisted_session_with(session));
        let snapshot = managed.snapshot();
        assert_eq!(snapshot.draft, "unsent composer body");
        let completion = snapshot.last_completion.expect("completion record");
        assert_eq!(completion.answer_index, 1);
        assert_eq!(completion.completed_at_ms, 1735000000000);
        assert!(!completion.seen);
        let repersisted = managed.to_persisted_session().expect("session persists");
        assert_eq!(repersisted.draft, "unsent composer body");
        assert_eq!(
            repersisted.last_completion,
            Some(teshi_agent_runtime::session::PersistedCompletion {
                answer_index: 1,
                completed_at_ms: 1735000000000,
                seen: false,
            })
        );
    }

    #[test]
    fn draft_only_session_stays_cleared_after_daemon_restart() {
        let storage = tempfile::tempdir().unwrap();
        teshi_agent_runtime::session::with_session_dir_override(storage.path().into(), |_| {
            let mut manager = SessionManager::new(0);
            let session_id = "draft-only".to_string();
            manager
                .handle_command(
                    "test",
                    DaemonCommand::CreateSession {
                        session_id: Some(session_id.clone()),
                        project_root: None,
                        member_dir: None,
                        workspace_id: None,
                        unassigned_dir: true,
                        backend_kind: AgentBackendKind::Native,
                        backend_selected: true,
                        acp_agent_id: None,
                        profile_id: None,
                    },
                )
                .unwrap();
            assert!(Session::load_by_id(&session_id).is_none());

            for draft in ["just a draft", ""] {
                manager
                    .handle_command(
                        "test",
                        DaemonCommand::SetDraft {
                            session_id: session_id.clone(),
                            text: draft.into(),
                        },
                    )
                    .unwrap();
                let saved = Session::load_by_id(&session_id).expect("draft checkpoint");
                assert_eq!(saved.draft, draft);
                assert!(saved.messages.is_empty());
                assert!(saved.pending_messages.is_empty());
            }
            manager.poll_tick();
            let reopened = SessionManager::new(0);
            let idx = reopened.find_session_idx(&session_id).unwrap();
            assert!(reopened.sessions[idx].draft.is_empty());
        });
    }

    #[test]
    fn read_completion_survives_reload_without_resurrecting() {
        let mut session = Session::from_messages(
            vec![teshi_agent_runtime::AiChatMessage {
                role: teshi_agent_runtime::AiRole::User,
                content: "hello".into(),
                tool_calls: None,
                tool_call_id: None,
                reasoning_content: None,
                source: None,
                activity: None,
                timestamp_ms: Some(1),
            }],
            None,
        );
        session.completed_answers = vec![0];
        session.last_completion = Some(teshi_agent_runtime::session::PersistedCompletion {
            answer_index: 0,
            completed_at_ms: 42,
            seen: true,
        });
        let managed = ManagedSession::from_persisted(session);
        let repersisted = managed.to_persisted_session().expect("messages exist");
        assert!(repersisted.last_completion.expect("record").seen);
    }

    #[test]
    fn tool_roots_refuse_unbound_and_unassigned_sessions() {
        assert_eq!(
            session_bound_project_root(false, Some(Path::new("/proj")), None),
            Some(PathBuf::from("/proj"))
        );
        assert_eq!(
            session_bound_project_root(false, None, Some(Path::new("/member"))),
            Some(PathBuf::from("/member"))
        );
        assert_eq!(
            session_bound_project_root(false, None, None),
            None,
            "an unbound session must not fall back to cwd or a random client"
        );
        assert_eq!(
            session_bound_project_root(true, Some(Path::new("/proj")), Some(Path::new("/member"))),
            None,
            "unassigned sessions must not execute project tools"
        );
    }

    #[test]
    fn test_desktop_notifications_deduplicate_and_honor_duration_threshold() {
        let storage = tempfile::tempdir().unwrap();
        teshi_agent_runtime::session::with_session_dir_override(storage.path().into(), |_| {
            let captured = Arc::new(std::sync::Mutex::new(Vec::<DesktopNotification>::new()));
            let sink_captured = Arc::clone(&captured);
            let mut manager = SessionManager::new(0);
            manager.set_notifier_for_test(DesktopNotifier::with_sink(
                Duration::from_secs(15),
                Arc::new(move |notification| {
                    sink_captured.lock().unwrap().push(notification);
                }),
            ));

            let session_id = "notify-session".to_string();
            manager
                .handle_command(
                    "test",
                    DaemonCommand::CreateSession {
                        session_id: Some(session_id.clone()),
                        project_root: None,
                        member_dir: None,
                        workspace_id: None,
                        unassigned_dir: true,
                        backend_kind: AgentBackendKind::Native,
                        backend_selected: true,
                        acp_agent_id: None,
                        profile_id: None,
                    },
                )
                .unwrap();
            let idx = manager.find_session_idx(&session_id).unwrap();
            manager.sessions[idx].custom_title = Some("Refactor auth".into());

            // While an OSC-777-capable TUI client is attached, the daemon skips OS notifications.
            manager.register_client("conn-tui".into(), "tui-1".into(), None, None, true);
            assert!(manager.has_terminal_notifying_client());

            manager.sessions[idx].task_elapsed = Duration::from_secs(30);
            manager.emit(DaemonEvent::TurnCompleted {
                session_id: session_id.clone(),
                model: "gpt-5".into(),
                input_tokens: None,
                output_tokens: None,
                finish_reason: Some("stop".into()),
                detail: None,
                completed_answer_index: Some(0),
                last_activity_ms: 1000,
            });
            manager.emit(DaemonEvent::TurnFailed {
                session_id: session_id.clone(),
                error: "timeout".into(),
            });
            assert!(
                captured.lock().unwrap().is_empty(),
                "daemon must suppress desktop notifications when an OSC 777 client is connected"
            );

            // A non-terminal client does not suppress daemon notifications once the TUI leaves.
            manager.register_client("conn-web".into(), "web-1".into(), None, None, false);
            manager.unregister_client("conn-tui");
            assert!(!manager.has_terminal_notifying_client());

            manager.emit(DaemonEvent::PermissionRequested {
                session_id: session_id.clone(),
                permission: PendingPermissionView {
                    summary: String::new(),
                    request_id: 1,
                    options: vec![
                        teshi_agent::backend::PermissionChoice {
                            id: "allow".into(),
                            label: Some("Allow once".into()),
                            kind: Some("allow_once".into()),
                        },
                        teshi_agent::backend::PermissionChoice {
                            id: "reject".into(),
                            label: Some("Reject".into()),
                            kind: Some("reject_once".into()),
                        },
                    ],
                },
            });
            manager.emit(DaemonEvent::FileChangeRequested {
                session_id: session_id.clone(),
                change: PendingFileChangeView {
                    call_id: "call-1".into(),
                    project_root: PathBuf::from("/proj"),
                    file_path: "features/auth.feature".into(),
                    absolute_path: PathBuf::from("/proj/features/auth.feature"),
                    description: "Add login scenario".into(),
                    is_new_file: false,
                    old_content: String::new(),
                    new_content: String::new(),
                },
            });
            manager.emit(DaemonEvent::TurnFailed {
                session_id: session_id.clone(),
                error: "upstream 502".into(),
            });

            // Short completion (< 15s) and cancelled turns are skipped.
            manager.sessions[idx].task_elapsed = Duration::from_secs(5);
            manager.emit(DaemonEvent::TurnCompleted {
                session_id: session_id.clone(),
                model: "gpt-5".into(),
                input_tokens: None,
                output_tokens: None,
                finish_reason: Some("stop".into()),
                detail: None,
                completed_answer_index: Some(0),
                last_activity_ms: 2000,
            });
            manager.sessions[idx].task_elapsed = Duration::from_secs(20);
            manager.emit(DaemonEvent::TurnCompleted {
                session_id: session_id.clone(),
                model: "gpt-5".into(),
                input_tokens: None,
                output_tokens: None,
                finish_reason: Some("cancelled".into()),
                detail: None,
                completed_answer_index: None,
                last_activity_ms: 2500,
            });

            // Long normal completion (>= 15s) emits a Normal notification.
            manager.emit(DaemonEvent::TurnCompleted {
                session_id,
                model: "gpt-5".into(),
                input_tokens: None,
                output_tokens: None,
                finish_reason: Some("stop".into()),
                detail: None,
                completed_answer_index: Some(1),
                last_activity_ms: 3000,
            });

            let events = captured.lock().unwrap().clone();
            assert_eq!(
                events.len(),
                4,
                "expected 4 desktop notifications: {events:?}"
            );
            assert_eq!(events[0].title, "Teshi - Approval required");
            assert_eq!(events[0].body, "Refactor auth: Allow once / Reject");
            assert_eq!(events[0].urgency, NotificationUrgency::Critical);

            assert_eq!(events[1].title, "Teshi - Approval required");
            assert_eq!(
                events[1].body,
                "Refactor auth: features/auth.feature - Add login scenario"
            );
            assert_eq!(events[1].urgency, NotificationUrgency::Critical);

            assert_eq!(events[2].title, "Teshi - Task failed");
            assert_eq!(events[2].body, "Refactor auth: upstream 502");
            assert_eq!(events[2].urgency, NotificationUrgency::Critical);

            assert_eq!(events[3].title, "Teshi - Task completed");
            assert_eq!(events[3].body, "Refactor auth (gpt-5)");
            assert_eq!(events[3].urgency, NotificationUrgency::Normal);
        });
    }

    #[test]
    fn test_desktop_notifications_use_zh_cn_copy() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let captured = Arc::new(std::sync::Mutex::new(Vec::new()));
            let sink_captured = Arc::clone(&captured);
            let mut manager = SessionManager::new(0);
            manager.set_notifier_for_test(DesktopNotifier::with_sink_locale(
                Duration::from_secs(15),
                teshi_engine::EffectiveUiLocale::ZhCn,
                Arc::new(move |notification| {
                    sink_captured.lock().unwrap().push(notification);
                }),
            ));

            let session_id = "notify-zh".to_string();
            manager
                .handle_command(
                    "test",
                    DaemonCommand::CreateSession {
                        session_id: Some(session_id.clone()),
                        project_root: None,
                        member_dir: None,
                        workspace_id: None,
                        unassigned_dir: true,
                        backend_kind: AgentBackendKind::Native,
                        backend_selected: true,
                        acp_agent_id: None,
                        profile_id: None,
                    },
                )
                .unwrap();
            let idx = manager.find_session_idx(&session_id).unwrap();
            manager.sessions[idx].custom_title = Some("重构登录".into());
            manager.sessions[idx].task_elapsed = Duration::from_secs(20);

            manager.emit(DaemonEvent::TurnCompleted {
                session_id: session_id.clone(),
                model: "gpt-5".into(),
                input_tokens: None,
                output_tokens: None,
                finish_reason: Some("stop".into()),
                detail: None,
                completed_answer_index: Some(0),
                last_activity_ms: 1000,
            });
            manager.emit(DaemonEvent::TurnFailed {
                session_id: session_id.clone(),
                error: "网络超时".into(),
            });
            manager.emit(DaemonEvent::PermissionRequested {
                session_id,
                permission: PendingPermissionView {
                    summary: String::new(),
                    request_id: 1,
                    options: vec![],
                },
            });

            let events = captured.lock().unwrap().clone();
            assert_eq!(events.len(), 3);
            assert_eq!(events[0].title, "Teshi - 任务已完成");
            assert_eq!(events[0].body, "重构登录 (gpt-5)");
            assert_eq!(events[1].title, "Teshi - 任务失败");
            assert_eq!(events[1].body, "重构登录: 网络超时");
            assert_eq!(events[2].title, "Teshi - 需要审批");
            assert_eq!(events[2].body, "重构登录: 请求权限");
        });
    }

    #[test]
    fn test_external_tool_status_label_clears_on_terminal_states() {
        for terminal in ["completed", "failed", "cancelled", "canceled"] {
            assert_eq!(
                external_tool_status_label("ACP agent tool".into(), Some(terminal)),
                None,
                "terminal status {terminal} must clear tool_status"
            );
        }
        assert_eq!(
            external_tool_status_label("grep".into(), Some("in_progress")),
            Some("grep (in_progress)".into())
        );
        assert_eq!(
            external_tool_status_label("read".into(), None),
            Some("read".into())
        );
    }
}
