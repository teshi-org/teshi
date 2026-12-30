//! Bridge connecting `teshi-tui` to the persistent user-level agent daemon.
//!
//! When attached to the daemon, `App::agents` acts as a live projection of the
//! daemon's authoritative sessions while retaining per-window UI state (draft
//! composer text, scroll position, and turn folding).

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use teshi_acp::PermissionPolicy;
use teshi_agent::backend::AgentBackendKind;
use teshi_agent_daemon::{
    ClientNotification, DaemonClient, DaemonCommand, DaemonEvent, PendingHostToolView,
    SequencedEvent, SessionSnapshot, SessionStatus, SidebarSnapshot, UiHint, WireChatMessage,
};
use teshi_core::llm::{ChatMessage, ToolDefinition};

use crate::app::{AcpPermissionPrompt, AgentThread, AiStatus, App};

// The daemon treats connecting as busy so it can queue prompts until ACP is ready.
// In the TUI, only a submitted prompt counts as conversation activity.
fn daemon_status_to_ai_status(status: SessionStatus, has_queued_prompt: bool) -> AiStatus {
    match status {
        SessionStatus::Connecting if has_queued_prompt => AiStatus::Waiting,
        SessionStatus::Idle | SessionStatus::Connecting => AiStatus::Idle,
        SessionStatus::Running | SessionStatus::WaitingForHostTool => AiStatus::Waiting,
        SessionStatus::WaitingForPermission | SessionStatus::WaitingForFileApproval => {
            AiStatus::AwaitingApproval
        }
        SessionStatus::Error => AiStatus::Error,
    }
}

fn unix_ms_to_system_time(ms: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(ms)
}

impl AgentThread {
    /// Effective backend connection state, preferring the daemon mirror when attached.
    pub(crate) fn effective_is_connected(&self) -> bool {
        if self.daemon_session_id.is_some() {
            self.mirrored_connected
        } else {
            self.backend.is_connected()
        }
    }

    /// Whether the ACP toolbar or settings picker is currently showing a connection spinner.
    pub(crate) fn is_controls_animating(&self) -> bool {
        if self.daemon_session_id.is_some() {
            self.backend_kind() == AgentBackendKind::Acp
                && (self.mirrored_connecting
                    || self
                        .mirrored_acp_controls
                        .as_ref()
                        .is_some_and(|c| c.pending)
                    || (self.acp_controls_ui.discovery_started
                        && self.acp_controls_ui.discovery_error.is_none()
                        && self.mirrored_acp_controls.is_none()))
        } else {
            self.acp_controls_ui.is_backend_animating(&self.backend)
        }
    }

    /// Effective partial reasoning text, preferring the daemon mirror when attached.
    pub(crate) fn effective_partial_reasoning(&self) -> &str {
        if self.daemon_session_id.is_some() {
            &self.mirrored_partial_reasoning
        } else {
            self.backend.partial_reasoning()
        }
    }

    /// Effective ACP controls snapshot, preferring the daemon mirror when attached.
    pub(crate) fn effective_acp_controls(&self) -> Option<teshi_agent_runtime::AcpControls> {
        if self.daemon_session_id.is_some() {
            if self.backend_kind() == AgentBackendKind::Acp {
                Some(self.mirrored_acp_controls.clone().unwrap_or_default())
            } else {
                None
            }
        } else {
            self.backend.acp_controls()
        }
    }

    /// Whether this conversation has live work that closing the tab would interrupt.
    pub(crate) fn is_actively_running(&self) -> bool {
        matches!(self.status, AiStatus::Waiting | AiStatus::AwaitingApproval)
            || self.pending_acp_permission.is_some()
            || matches!(
                self.backend.status(),
                teshi_agent::backend::AgentBackendStatus::Running
                    | teshi_agent::backend::AgentBackendStatus::WaitingForPermission
                    | teshi_agent::backend::AgentBackendStatus::WaitingForHumanReview
            )
    }

    fn apply_daemon_status(&mut self, status: SessionStatus) {
        let connecting = status == SessionStatus::Connecting;
        if connecting && !self.mirrored_connecting {
            self.acp_controls_ui.begin_connection();
        }
        self.mirrored_connecting = connecting;
        self.status = daemon_status_to_ai_status(status, !self.chat.queue.is_empty());
        if self.is_working() {
            self.set_unseen_completion(false);
        }
    }

    /// Hydrate this `AgentThread` from a daemon [`SessionSnapshot`], preserving
    /// window-local UI state (composer draft, scroll, folding).
    pub(crate) fn apply_daemon_snapshot(&mut self, snap: &SessionSnapshot) {
        let first_snapshot = self.daemon_session_id.as_deref() != Some(snap.id.as_str());
        let was_connected = self.mirrored_connected
            || self
                .mirrored_acp_controls
                .as_ref()
                .is_some_and(|controls| controls.ready);
        self.daemon_session_id = Some(snap.id.clone());
        self.title = snap.title.clone();
        self.chat.queue = snap.queue.iter().cloned().collect();
        self.apply_daemon_status(snap.status);
        self.last_error = if self.status == AiStatus::Error {
            snap.last_error.as_deref().map(|error| {
                crate::i18n::fill(
                    crate::i18n::t("status.ai_error"),
                    &[("error", &crate::i18n::arg(error))],
                )
            })
        } else {
            None
        };
        self.mirrored_connected = snap.is_connected;
        if self.backend.kind() != snap.backend_kind {
            self.backend = teshi_agent_runtime::backend::AgentBackendRuntime::new(
                snap.backend_kind,
                teshi_agent_runtime::max_agent_iterations(),
            );
        }
        *self.backend.messages_mut() = snap.messages.clone();
        *self.backend.partial_response_mut() = snap.partial_response.clone();
        self.mirrored_partial_reasoning = snap.partial_reasoning.clone();
        self.tool_status = snap.tool_status.clone();
        self.task_elapsed = Duration::from_millis(snap.task_elapsed_ms);
        self.task_started = if self.is_working() && !self.mirrored_connecting {
            Some(
                Instant::now()
                    .checked_sub(Duration::from_millis(snap.task_elapsed_ms))
                    .unwrap_or_else(Instant::now),
            )
        } else {
            None
        };
        self.total_input_tokens = snap.total_input_tokens;
        self.total_output_tokens = snap.total_output_tokens;
        self.last_input_tokens = snap.last_input_tokens;
        self.last_finish_reason = snap.last_finish_reason.clone();
        self.last_stop_detail = snap.last_stop_detail.clone();
        self.profile_id = snap.profile_id.clone();
        self.selection_warning = snap.selection_warning.clone();
        self.selected_acp_id = snap.selected_acp_id.clone();
        self.acp_model = snap.acp_model.clone();
        self.backend_selected = snap.backend_selected;
        self.acp_approval = snap.acp_approval;
        self.pending_acp_session_id = snap.acp_session_id.clone();
        self.unassigned_dir = snap.unassigned_dir;
        self.member_dir = if snap.unassigned_dir {
            None
        } else {
            snap.member_dir
                .clone()
                .or_else(|| snap.project_root.clone())
        };
        self.completed_answers = snap.completed_answers.iter().copied().collect();
        // Hydrate the unread completion record so a turn that finished while
        // this window was closed still shows its ✓ exactly once. A record this
        // window already knows about (or acknowledged locally) is never
        // re-badged, even if an older snapshot still says unread.
        let previous_completion_ms = self.last_completion.as_ref().map(|c| c.completed_at_ms);
        self.last_completion = snap.last_completion.clone();
        if let Some(completion) = snap.last_completion.as_ref()
            && !completion.seen
            && (self.unseen_completion
                || previous_completion_ms != Some(completion.completed_at_ms))
        {
            self.unseen_completion = true;
            self.pending_completion_ms = Some(completion.completed_at_ms);
        }
        // An empty composer in a known session can be a local clear waiting
        // to sync. Only seed it from disk when first attaching to the session.
        if first_snapshot {
            self.daemon_draft_synced = snap.draft.clone();
            if self.input.text().is_empty() && !snap.draft.is_empty() {
                self.input.set_text(snap.draft.clone());
            }
        }
        self.generated_title = snap.generated_title.clone();
        self.agent_title = snap.agent_title.clone();
        self.custom_title = snap.custom_title.clone();
        self.settled = snap.settled;
        self.last_activity_at = unix_ms_to_system_time(snap.last_activity_ms);
        self.mirrored_acp_controls = snap.acp_controls.clone();
        self.acp_commands = snap.acp_commands.clone();
        let prev_selected = self
            .pending_acp_permission
            .as_ref()
            .filter(|cur| {
                Some(cur.request_id) == snap.pending_permission.as_ref().map(|p| p.request_id)
            })
            .map(|cur| cur.selected)
            .unwrap_or(0);
        self.pending_acp_permission =
            snap.pending_permission
                .as_ref()
                .map(|p| AcpPermissionPrompt {
                    summary: p.summary.clone(),
                    request_id: p.request_id,
                    options: p.options.clone(),
                    selected: prev_selected.min(p.options.len().saturating_sub(1)),
                });
        self.chat.revision = self.chat.revision.wrapping_add(1);
        self.chat.messages_revision = self.chat.messages_revision.wrapping_add(1);
        if was_connected
            && !snap.is_connected
            && snap.acp_controls.is_none()
            && snap.status == SessionStatus::Idle
            && snap.last_error.is_none()
        {
            self.acp_controls_ui.discovery_started = false;
            self.acp_controls_ui.discovery_error = None;
        }
    }

    fn reset_as_unbacked_placeholder(&mut self) {
        self.daemon_session_id = None;
        self.status = AiStatus::Idle;
        self.set_unseen_completion(false);
        self.last_error = None;
        self.selection_warning = None;
        self.mirrored_connected = false;
        self.mirrored_connecting = false;
        self.mirrored_acp_controls = None;
        self.mirrored_partial_reasoning.clear();
        self.backend.messages_mut().clear();
        self.partial_response_mut().clear();
        self.tool_status = None;
        self.task_started = None;
        self.task_elapsed = Duration::ZERO;
        self.pending_acp_permission = None;
        self.acp_commands.clear();
        self.chat.queue.clear();
        self.chat.revision = self.chat.revision.wrapping_add(1);
        self.chat.messages_revision = self.chat.messages_revision.wrapping_add(1);
    }
}

impl App {
    /// Returns `true` when this TUI window is backed by the persistent user-level agent daemon.
    pub fn is_daemon_mode(&self) -> bool {
        self.daemon_client.is_some()
    }

    /// Count `(active_running, awaiting_permission)` agents across all open tabs.
    ///
    /// Used by the `Ctrl+Q` exit confirmation dialog to tell the user clearly
    /// how many background agents will keep running after the UI closes.
    pub fn active_background_agent_counts(&self) -> (usize, usize) {
        let mut active = 0usize;
        let mut awaiting_permission = 0usize;
        for agent in &self.agents {
            if agent.is_actively_running() {
                active += 1;
            }
            if agent.pending_acp_permission.is_some() || agent.status == AiStatus::AwaitingApproval
            {
                awaiting_permission += 1;
            }
        }
        (active, awaiting_permission)
    }

    /// The event loop receives the initial snapshot and, for an empty
    /// sidebar, the subsequent SessionCreated just like any other update.
    pub(crate) fn attach_daemon_client(&mut self, client: DaemonClient, build_differs: bool) {
        self.daemon_client = Some(client);
        self.daemon_connected = false;
        if build_differs {
            let notice = crate::i18n::t("status.daemon_build_mismatch").to_string();
            self.daemon_notice = Some(notice.clone());
            self.set_status_message(notice);
        }
    }

    /// An unbacked placeholder must never take edits that a snapshot would discard.
    pub(crate) fn daemon_sessions_loading(&self) -> bool {
        self.is_daemon_mode()
            && self.agents.len() == 1
            && self.agents[0].daemon_session_id.is_none()
            && (!self.daemon_connected || !self.daemon_pending_select_ids.is_empty())
    }

    /// Maximum daemon notifications drained per UI poll cycle so rapid token
    /// bursts cannot starve keyboard input or delay interactive paints.
    pub(crate) const MAX_DAEMON_EVENTS_PER_POLL: usize = 128;

    /// Poll a bounded batch of pending notifications from the connected daemon
    /// client without blocking, coalescing adjacent `StreamDelta` chunks for
    /// the same `(session_id, is_reasoning)`.
    pub(crate) fn poll_daemon_events(&mut self) -> bool {
        let mut notifications = Vec::new();
        let mut hit_cap = false;
        if let Some(client) = &self.daemon_client {
            while notifications.len() < Self::MAX_DAEMON_EVENTS_PER_POLL {
                let Some(notif) = client.try_recv() else {
                    break;
                };
                notifications.push(notif);
            }
            if notifications.len() >= Self::MAX_DAEMON_EVENTS_PER_POLL {
                // Peek one more notification into the batch only to detect backlog
                // without dropping it.
                if let Some(extra) = client.try_recv() {
                    notifications.push(extra);
                    hit_cap = true;
                }
            }
        } else {
            self.agent_has_backlog = false;
            return false;
        }
        self.agent_has_backlog = hit_cap;
        self.apply_daemon_notification_batch(notifications)
    }

    /// Apply a batch of daemon notifications, coalescing adjacent `StreamDelta`
    /// chunks for the same `(session_id, is_reasoning)` and only ticking
    /// `task_elapsed` redraws when the displayed whole second changes.
    pub(crate) fn apply_daemon_notification_batch(
        &mut self,
        notifications: Vec<ClientNotification>,
    ) -> bool {
        if notifications.is_empty() {
            // Advance elapsed timers for active mirrored agents, but only ask
            // for a redraw when the displayed whole second actually changes.
            let mut ticked = false;
            for agent in &mut self.agents {
                if let Some(start) = agent.task_started
                    && matches!(agent.status, AiStatus::Waiting | AiStatus::AwaitingApproval)
                {
                    let prev_secs = agent.task_elapsed.as_secs();
                    agent.task_elapsed = start.elapsed();
                    if agent.task_elapsed.as_secs() != prev_secs {
                        ticked = true;
                    }
                }
            }
            return ticked;
        }
        let mut saw_non_delta = false;
        let mut pending_delta: Option<(u64, String, bool, String)> = None;
        for notif in notifications {
            match notif {
                ClientNotification::Event(SequencedEvent {
                    seq,
                    event:
                        DaemonEvent::StreamDelta {
                            session_id,
                            is_reasoning,
                            delta,
                        },
                }) => {
                    self.daemon_connected = true;
                    if let Some((last_seq, last_sid, last_reasoning, buf)) = pending_delta.as_mut()
                        && *last_sid == session_id
                        && *last_reasoning == is_reasoning
                    {
                        *last_seq = seq;
                        buf.push_str(&delta);
                    } else {
                        if let Some((p_seq, p_sid, p_reasoning, p_delta)) = pending_delta.take() {
                            self.apply_daemon_event_inner(
                                SequencedEvent {
                                    seq: p_seq,
                                    event: DaemonEvent::StreamDelta {
                                        session_id: p_sid,
                                        is_reasoning: p_reasoning,
                                        delta: p_delta,
                                    },
                                },
                                true,
                            );
                        }
                        pending_delta = Some((seq, session_id, is_reasoning, delta));
                    }
                }
                other => {
                    if let Some((p_seq, p_sid, p_reasoning, p_delta)) = pending_delta.take() {
                        self.apply_daemon_event_inner(
                            SequencedEvent {
                                seq: p_seq,
                                event: DaemonEvent::StreamDelta {
                                    session_id: p_sid,
                                    is_reasoning: p_reasoning,
                                    delta: p_delta,
                                },
                            },
                            true,
                        );
                    }
                    saw_non_delta = true;
                    self.handle_daemon_notification(other);
                }
            }
        }
        if let Some((p_seq, p_sid, p_reasoning, p_delta)) = pending_delta.take() {
            self.apply_daemon_event_inner(
                SequencedEvent {
                    seq: p_seq,
                    event: DaemonEvent::StreamDelta {
                        session_id: p_sid,
                        is_reasoning: p_reasoning,
                        delta: p_delta,
                    },
                },
                true,
            );
        }
        if saw_non_delta {
            self.refresh_acp_controls();
        }
        true
    }

    fn handle_daemon_notification(&mut self, notif: ClientNotification) {
        match notif {
            ClientNotification::Snapshot {
                sidebar, sessions, ..
            } => {
                let initial = self.daemon_sessions_loading();
                self.daemon_connected = true;
                // A delayed or failed handshake says nothing about the daemon's sidebar.
                let needs_initial_session = sessions.is_empty()
                    && self.daemon_pending_select_ids.is_empty()
                    && self.agents.iter().all(|a| a.daemon_session_id.is_none());
                let has_existing_chats =
                    sessions.len() > 1 || sessions.iter().any(|s| !s.messages.is_empty());
                self.reconcile_daemon_snapshot(sidebar, sessions);
                if has_existing_chats && (initial || self.active_tab != crate::app::MainTab::Ai) {
                    self.ai_chat_empty = true;
                    if self.active_tab == crate::app::MainTab::Ai {
                        self.ai_sidebar_focused = true;
                        self.ai_sidebar_cursor = self.first_ai_sidebar_workspace_cursor();
                    }
                }
                if needs_initial_session {
                    self.create_initial_daemon_session();
                }
            }
            ClientNotification::Replayed { events, .. } => {
                self.daemon_connected = true;
                for evt in events {
                    self.apply_daemon_event_inner(evt, false);
                }
            }
            ClientNotification::Event(evt) => {
                self.daemon_connected = true;
                self.apply_daemon_event_inner(evt, true);
            }
            ClientNotification::Ack { req_id, .. } => {
                self.daemon_pending_prompt_reqs.remove(&req_id);
            }
            ClientNotification::Error {
                req_id, message, ..
            } => {
                let mut display = message.clone();
                if let Some(id) = req_id
                    && let Some(session_id) = self.daemon_pending_prompt_reqs.remove(&id)
                    && let Some(idx) = self.find_daemon_agent_idx(&session_id)
                    && self.agents[idx].status == AiStatus::Waiting
                {
                    display = crate::i18n::fill(
                        crate::i18n::t("status.ai_error"),
                        &[("error", &crate::i18n::arg(&message))],
                    );
                    self.agents[idx].task_started = None;
                    self.agents[idx].tool_status = None;
                    self.agents[idx].set_ai_error(display.clone());
                }
                self.status = display.clone();
                self.set_status_message(display);
            }
            ClientNotification::Disconnected { reason } => {
                self.daemon_connected = false;
                let msg = format!("Reconnecting to agent daemon ({reason})...");
                self.status = msg.clone();
                self.set_status_message(msg);
            }
            ClientNotification::DaemonShuttingDown => {
                self.daemon_connected = false;
                let msg = "Agent daemon is shutting down".to_string();
                self.status = msg.clone();
                self.set_status_message(msg);
            }
        }
    }

    fn create_initial_daemon_session(&mut self) {
        // Keep only the first standalone tab as a placeholder for SessionCreated.
        if self.agents.len() > 1 {
            self.agents.truncate(1);
            self.selected_agent = 0;
        }
        let backend_kind = self
            .agents
            .first()
            .map(AgentThread::backend_kind)
            .unwrap_or(AgentBackendKind::Native);
        let acp_id = self.agents.first().and_then(|a| a.selected_acp_id.clone());
        let backend_selected = self.agents.first().is_some_and(|a| a.backend_selected);
        self.daemon_create_session(
            Some(self.project.root_dir.clone()),
            None,
            false,
            backend_kind,
            backend_selected,
            acp_id,
            None,
        );
    }

    fn reconcile_daemon_snapshot(
        &mut self,
        sidebar: SidebarSnapshot,
        sessions: Vec<SessionSnapshot>,
    ) {
        self.ai_sidebar_settled_expanded = sidebar.settled_expanded;
        self.ai_sidebar_collapsed_groups = sidebar.collapsed_groups.into_iter().collect();

        let initial_selection = self.daemon_initial_selection.take();
        if sessions.is_empty() {
            self.daemon_pending_host_tools.clear();
            let stale_ids: Vec<String> = self.daemon_pending_file_changes.keys().cloned().collect();
            for stale_id in stale_ids {
                self.daemon_pending_file_changes.remove(&stale_id);
                self.remove_pending_agent_change_by_call_id(&stale_id);
            }
            if self.agents.iter().any(|a| a.daemon_session_id.is_some()) {
                self.agents.truncate(1);
                self.selected_agent = 0;
                self.agents[0].reset_as_unbacked_placeholder();
            }
            return;
        }

        let prev_selected_id = self
            .agents
            .get(self.selected_agent)
            .and_then(|a| a.daemon_session_id.clone());

        // Preserve local UI state (drafts, scroll, folding) for already-known sessions.
        let mut existing: HashMap<String, AgentThread> = HashMap::new();
        for agent in self.agents.drain(..) {
            if let Some(id) = agent.daemon_session_id.clone() {
                existing.insert(id, agent);
            }
        }

        let mut next_agents = Vec::with_capacity(sessions.len());
        let mut pending_tools_to_claim = Vec::new();
        let mut pending_file_changes = Vec::new();
        for snap in sessions {
            if let Some(tool) = &snap.pending_host_tool
                && tool.claimed_by.is_none()
            {
                pending_tools_to_claim.push((snap.id.clone(), tool.clone()));
            }
            if let Some(change) = &snap.pending_file_change
                && teshi_engine::workspace::path_matches(
                    &change.project_root,
                    &self.project.root_dir,
                )
            {
                pending_file_changes.push((snap.id.clone(), change.clone()));
            }
            let mut thread = match existing.remove(&snap.id) {
                Some(mut existing_thread) => {
                    existing_thread.apply_daemon_snapshot(&snap);
                    existing_thread
                }
                None => {
                    let id = self.next_agent_id;
                    self.next_agent_id += 1;
                    let mut created =
                        AgentThread::new_with_backend(id, &snap.title, snap.backend_kind);
                    created.apply_daemon_snapshot(&snap);
                    created
                }
            };
            if thread.member_dir.as_ref().is_some_and(|dir| {
                teshi_engine::workspace::path_matches(dir, &self.project.root_dir)
            }) {
                thread.member_dir = None;
            }
            next_agents.push(thread);
        }

        self.agents = next_agents;
        if let Some(prev_id) = prev_selected_id
            && let Some(pos) = self
                .agents
                .iter()
                .position(|a| a.daemon_session_id.as_deref() == Some(prev_id.as_str()))
        {
            self.selected_agent = pos;
        } else {
            let clamped = initial_selection
                .as_deref()
                .and_then(|id| self.find_daemon_agent_idx(id))
                .unwrap_or_else(|| self.selected_agent.min(self.agents.len().saturating_sub(1)));
            self.selected_agent = if self.agents.get(clamped).is_some_and(|a| !a.settled) {
                clamped
            } else {
                self.agents
                    .iter()
                    .position(|a| !a.settled)
                    .unwrap_or(clamped)
            };
        }

        let active_change_ids: std::collections::HashSet<String> = pending_file_changes
            .iter()
            .map(|(_, c)| c.call_id.clone())
            .collect();
        let stale_change_ids: Vec<String> = self
            .daemon_pending_file_changes
            .keys()
            .filter(|id| !active_change_ids.contains(*id))
            .cloned()
            .collect();
        for stale_id in stale_change_ids {
            self.daemon_pending_file_changes.remove(&stale_id);
            self.remove_pending_agent_change_by_call_id(&stale_id);
        }
        for (session_id, change) in pending_file_changes {
            if let Some(agent_idx) = self.find_daemon_agent_idx(&session_id) {
                self.queue_daemon_file_change(&session_id, agent_idx, &change);
            }
        }
        for (session_id, tool) in pending_tools_to_claim {
            self.maybe_claim_daemon_host_tool(&session_id, tool);
        }
    }

    pub(crate) fn find_daemon_agent_idx(&self, session_id: &str) -> Option<usize> {
        self.agents
            .iter()
            .position(|a| a.daemon_session_id.as_deref() == Some(session_id))
    }

    #[cfg_attr(not(any(test, feature = "bench")), allow(dead_code))]
    pub(crate) fn apply_daemon_event(&mut self, sequenced: SequencedEvent) {
        self.apply_daemon_event_inner(sequenced, true);
    }

    fn apply_daemon_event_inner(&mut self, sequenced: SequencedEvent, is_live: bool) {
        match sequenced.event {
            DaemonEvent::SessionCreated { session } => {
                let is_newly_requested = self.daemon_pending_select_ids.remove(&session.id);
                if let Some(idx) = self.find_daemon_agent_idx(&session.id) {
                    self.agents[idx].apply_daemon_snapshot(&session);
                    if let Some(change) = &session.pending_file_change
                        && teshi_engine::workspace::path_matches(
                            &change.project_root,
                            &self.project.root_dir,
                        )
                    {
                        self.queue_daemon_file_change(&session.id, idx, change);
                    }
                    if is_newly_requested {
                        self.selected_agent = idx;
                        self.ai_chat_empty = false;
                    }
                    return;
                }
                let id = self.next_agent_id;
                self.next_agent_id += 1;
                let mut thread =
                    AgentThread::new_with_backend(id, &session.title, session.backend_kind);
                thread.apply_daemon_snapshot(&session);
                if thread.member_dir.as_ref().is_some_and(|dir| {
                    teshi_engine::workspace::path_matches(dir, &self.project.root_dir)
                }) {
                    thread.member_dir = None;
                }
                // Replace an initial unbacked placeholder thread if one exists.
                let inserted_idx =
                    if self.agents.len() == 1 && self.agents[0].daemon_session_id.is_none() {
                        self.agents[0] = thread;
                        self.selected_agent = 0;
                        0
                    } else {
                        self.agents.push(thread);
                        let last = self.agents.len() - 1;
                        if is_newly_requested {
                            self.selected_agent = last;
                            self.ai_chat_empty = false;
                        }
                        last
                    };
                if let Some(change) = &session.pending_file_change
                    && teshi_engine::workspace::path_matches(
                        &change.project_root,
                        &self.project.root_dir,
                    )
                {
                    self.queue_daemon_file_change(&session.id, inserted_idx, change);
                }
            }
            DaemonEvent::SessionUpdated { session } => {
                if let Some(idx) = self.find_daemon_agent_idx(&session.id) {
                    self.agents[idx].apply_daemon_snapshot(&session);
                    if self.agents[idx].member_dir.as_ref().is_some_and(|dir| {
                        teshi_engine::workspace::path_matches(dir, &self.project.root_dir)
                    }) {
                        self.agents[idx].member_dir = None;
                    }
                }
            }
            DaemonEvent::SessionClosed { session_id }
            | DaemonEvent::SessionDeleted { session_id } => {
                let removed_calls: Vec<String> = self
                    .daemon_pending_file_changes
                    .iter()
                    .filter_map(|(cid, sid)| (sid == &session_id).then_some(cid.clone()))
                    .collect();
                for call_id in removed_calls {
                    self.daemon_pending_file_changes.remove(&call_id);
                    self.remove_pending_agent_change_by_call_id(&call_id);
                }
                if let Some(idx) = self.find_daemon_agent_idx(&session_id) {
                    if self.agents.len() > 1 {
                        self.agents.remove(idx);
                        for change in &mut self.pending_agent_changes {
                            if change.agent_idx > idx {
                                change.agent_idx -= 1;
                            }
                        }
                        // Closing a tab before the focused one must keep the same
                        // session selected; only clamp when the focused tab itself
                        // was the last entry.
                        if self.selected_agent > idx {
                            self.selected_agent -= 1;
                        } else if self.selected_agent >= self.agents.len() {
                            self.selected_agent = self.agents.len().saturating_sub(1);
                        }
                    } else {
                        // Reset the last placeholder cleanly and spin up a fresh session if none is pending.
                        let kind = self.agents[0].backend_kind();
                        let backend_selected = self.agents[0].backend_selected;
                        let acp_id = self.agents[0].selected_acp_id.clone();
                        self.agents[0].reset_as_unbacked_placeholder();
                        if self.daemon_pending_select_ids.is_empty() {
                            self.daemon_create_session(
                                Some(self.project.root_dir.clone()),
                                None,
                                false,
                                kind,
                                backend_selected,
                                acp_id,
                                None,
                            );
                        }
                    }
                }
            }
            DaemonEvent::SidebarUpdated { sidebar } => {
                self.ai_sidebar_settled_expanded = sidebar.settled_expanded;
                self.ai_sidebar_collapsed_groups = sidebar.collapsed_groups.into_iter().collect();
            }
            DaemonEvent::MessageAppended {
                session_id,
                index,
                message,
            } => {
                if let Some(idx) = self.find_daemon_agent_idx(&session_id) {
                    let acp_reasoning_seed = (message.source.as_deref() == Some("acp_reasoning"))
                        .then(|| message.reasoning_content.clone())
                        .flatten()
                        .filter(|text| !text.is_empty());
                    let msgs = self.agents[idx].backend.messages_mut();
                    if index == msgs.len() {
                        msgs.push(message);
                    } else if index < msgs.len() {
                        msgs[index] = message;
                    } else {
                        msgs.push(message);
                    }
                    if msgs
                        .last()
                        .is_some_and(|m| m.role == crate::app::AiRole::Assistant)
                    {
                        self.agents[idx].partial_response_mut().clear();
                        self.agents[idx].mirrored_partial_reasoning.clear();
                    }
                    if let Some(seed) = acp_reasoning_seed {
                        let now = Instant::now();
                        self.agents[idx].chat.last_activity = Some(now);
                        self.agents[idx].chat.reply_rate.clear();
                        self.agents[idx].chat.reasoning_rate.record(&seed, now);
                    }
                    self.agents[idx].refresh_display_title();
                    self.agents[idx].chat.revision = self.agents[idx].chat.revision.wrapping_add(1);
                    self.agents[idx].chat.messages_revision =
                        self.agents[idx].chat.messages_revision.wrapping_add(1);
                }
            }
            DaemonEvent::MessageUpdated {
                session_id,
                index,
                message,
            } => {
                if let Some(idx) = self.find_daemon_agent_idx(&session_id) {
                    let msgs = self.agents[idx].backend.messages_mut();
                    if index < msgs.len() {
                        msgs[index] = message;
                        self.agents[idx].chat.revision =
                            self.agents[idx].chat.revision.wrapping_add(1);
                        self.agents[idx].chat.messages_revision =
                            self.agents[idx].chat.messages_revision.wrapping_add(1);
                    }
                }
            }
            DaemonEvent::StreamDelta {
                session_id,
                is_reasoning,
                delta,
            } => {
                if let Some(idx) = self.find_daemon_agent_idx(&session_id) {
                    let now = Instant::now();
                    self.agents[idx].chat.last_activity = Some(now);
                    if is_reasoning {
                        self.agents[idx].chat.reply_rate.clear();
                        self.agents[idx].chat.reasoning_rate.record(&delta, now);
                        if let Some(last) = self.agents[idx].backend.messages_mut().last_mut()
                            && last.source.as_deref() == Some("acp_reasoning")
                        {
                            last.reasoning_content
                                .get_or_insert_default()
                                .push_str(&delta);
                            self.agents[idx].chat.messages_revision =
                                self.agents[idx].chat.messages_revision.wrapping_add(1);
                        } else {
                            self.agents[idx].mirrored_partial_reasoning.push_str(&delta);
                        }
                    } else {
                        self.agents[idx].chat.reasoning_rate.clear();
                        self.agents[idx].chat.reply_rate.record(&delta, now);
                        self.agents[idx].partial_response_mut().push_str(&delta);
                    }
                    self.agents[idx].chat.revision = self.agents[idx].chat.revision.wrapping_add(1);
                }
            }
            DaemonEvent::SessionStatusChanged {
                session_id,
                status,
                last_error,
                tool_status,
                task_elapsed_ms,
                ..
            } => {
                if let Some(idx) = self.find_daemon_agent_idx(&session_id) {
                    let agent = &mut self.agents[idx];
                    agent.apply_daemon_status(status);
                    if agent.status == AiStatus::Error {
                        agent.last_error = last_error.as_deref().map(|error| {
                            crate::i18n::fill(
                                crate::i18n::t("status.ai_error"),
                                &[("error", &crate::i18n::arg(error))],
                            )
                        });
                    } else {
                        agent.clear_ai_error();
                    }
                    agent.tool_status = tool_status;
                    agent.task_elapsed = Duration::from_millis(task_elapsed_ms);
                    if agent.is_working() && !agent.mirrored_connecting {
                        agent.task_started.get_or_insert_with(Instant::now);
                    } else {
                        agent.task_started = None;
                        agent.mirrored_partial_reasoning.clear();
                    }
                }
            }
            DaemonEvent::AcpControlsUpdated {
                session_id,
                controls,
            } => {
                if let Some(idx) = self.find_daemon_agent_idx(&session_id) {
                    self.agents[idx].mirrored_connected =
                        controls.ready || controls.session_id.is_some();
                    if let Some(remote_id) = controls.session_id.clone() {
                        self.agents[idx].pending_acp_session_id = Some(remote_id);
                    }
                    if let Some(model) = controls
                        .config
                        .options
                        .iter()
                        .find(|o| o.category.as_deref() == Some("model") || o.id == "model")
                        .map(|o| o.current.clone())
                    {
                        self.agents[idx].acp_model = Some(model);
                    }
                    self.agents[idx].mirrored_acp_controls = Some(controls);
                }
            }
            DaemonEvent::AcpCommandsUpdated {
                session_id,
                commands,
            } => {
                if let Some(idx) = self.find_daemon_agent_idx(&session_id) {
                    self.agents[idx].acp_commands = commands;
                }
            }
            DaemonEvent::PlanUpdated { .. } => {}
            DaemonEvent::QueueUpdated { session_id, queue } => {
                if let Some(idx) = self.find_daemon_agent_idx(&session_id) {
                    let agent = &mut self.agents[idx];
                    agent.chat.queue = queue.into_iter().collect();
                    if agent.mirrored_connecting {
                        agent.apply_daemon_status(SessionStatus::Connecting);
                    }
                    agent.chat.revision = agent.chat.revision.wrapping_add(1);
                }
            }
            DaemonEvent::TurnCompleted {
                session_id,
                model,
                input_tokens,
                output_tokens,
                finish_reason,
                detail,
                completed_answer_index,
                last_activity_ms,
            } => {
                if let Some(idx) = self.find_daemon_agent_idx(&session_id) {
                    self.agents[idx].chat.clear_rates();
                    self.agents[idx].status = AiStatus::Idle;
                    self.agents[idx].clear_ai_error();
                    self.agents[idx].task_started = None;
                    self.agents[idx].tool_status = None;
                    self.agents[idx].pending_acp_permission = None;
                    self.agents[idx].partial_response_mut().clear();
                    self.agents[idx].mirrored_partial_reasoning.clear();
                    self.agents[idx].last_finish_reason = finish_reason;
                    self.agents[idx].last_stop_detail = detail;
                    self.agents[idx].total_input_tokens += u64::from(input_tokens.unwrap_or(0));
                    self.agents[idx].total_output_tokens += u64::from(output_tokens.unwrap_or(0));
                    self.agents[idx].last_input_tokens = input_tokens;
                    self.agents[idx].last_activity_at = unix_ms_to_system_time(last_activity_ms);
                    if let Some(answer_idx) = completed_answer_index {
                        self.agents[idx].note_normal_completion(answer_idx, last_activity_ms);
                    }
                    let session_title = self.agents[idx].title.clone();
                    let finish_reason_copy = self.agents[idx].last_finish_reason.clone();
                    if idx == self.selected_agent {
                        self.status = crate::i18n::fill(
                            crate::i18n::t("status.ai_response_received"),
                            &[("model", &crate::i18n::arg(&model))],
                        );
                    }
                    if is_live {
                        if completed_answer_index.is_some() {
                            crate::terminal_notify::notify_turn_completed(&session_title, &model);
                        } else if let Some(reason) = finish_reason_copy.as_deref()
                            && matches!(
                                reason,
                                "refusal" | "max_tokens" | "length" | "max_turn_requests"
                            )
                        {
                            crate::terminal_notify::notify_turn_interrupted(&session_title, reason);
                        }
                    }
                }
            }
            DaemonEvent::TurnFailed { session_id, error } => {
                if let Some(idx) = self.find_daemon_agent_idx(&session_id) {
                    let display = crate::i18n::fill(
                        crate::i18n::t("status.ai_error"),
                        &[("error", &crate::i18n::arg(&error))],
                    );
                    let session_title = self.agents[idx].title.clone();
                    self.agents[idx].chat.clear_rates();
                    self.agents[idx].set_ai_error(display.clone());
                    self.agents[idx].task_started = None;
                    self.agents[idx].tool_status = None;
                    self.agents[idx].pending_acp_permission = None;
                    self.agents[idx].partial_response_mut().clear();
                    self.agents[idx].mirrored_partial_reasoning.clear();
                    if idx == self.selected_agent {
                        self.status = display;
                    }
                    if is_live {
                        crate::terminal_notify::notify_turn_failed(&session_title, &error);
                    }
                }
            }
            DaemonEvent::TurnRetrying {
                session_id,
                attempt,
                max_attempts,
                reason,
                ..
            } => {
                if let Some(idx) = self.find_daemon_agent_idx(&session_id) {
                    self.agents[idx].tool_status =
                        Some(format!("Retrying ({attempt}/{max_attempts}): {reason}"));
                }
            }
            DaemonEvent::PermissionRequested {
                session_id,
                permission,
            } => {
                if let Some(idx) = self.find_daemon_agent_idx(&session_id) {
                    let session_title = self.agents[idx].title.clone();
                    if is_live {
                        crate::terminal_notify::notify_permission_requested(
                            &session_title,
                            &permission.options,
                        );
                    }
                    self.agents[idx].pending_acp_permission = Some(AcpPermissionPrompt {
                        summary: permission.summary,
                        request_id: permission.request_id,
                        options: permission.options,
                        selected: 0,
                    });
                    self.agents[idx].status = AiStatus::AwaitingApproval;
                }
            }
            DaemonEvent::PermissionResolved {
                session_id,
                request_id,
                ..
            } => {
                if let Some(idx) = self.find_daemon_agent_idx(&session_id)
                    && self.agents[idx]
                        .pending_acp_permission
                        .as_ref()
                        .is_some_and(|p| p.request_id == request_id)
                {
                    self.agents[idx].pending_acp_permission = None;
                    if self.agents[idx].status == AiStatus::AwaitingApproval {
                        self.agents[idx].status = AiStatus::Waiting;
                    }
                }
            }
            DaemonEvent::HostToolRequested {
                session_id,
                request,
            } => {
                self.maybe_claim_daemon_host_tool(&session_id, request);
            }
            DaemonEvent::HostToolClaimed {
                session_id,
                call_id,
                client_id,
            } => {
                let is_mine = self
                    .daemon_client
                    .as_ref()
                    .is_some_and(|c| c.client_id() == client_id);
                if is_mine {
                    self.execute_claimed_daemon_host_tool(&session_id, &call_id);
                } else {
                    self.daemon_pending_host_tools
                        .retain(|(sid, tool)| !(sid == &session_id && tool.call_id == call_id));
                }
            }
            DaemonEvent::HostToolResolved {
                session_id,
                call_id,
            } => {
                self.daemon_pending_host_tools
                    .retain(|(sid, tool)| !(sid == &session_id && tool.call_id == call_id));
            }
            DaemonEvent::FileChangeRequested { session_id, change } => {
                if teshi_engine::workspace::path_matches(
                    &change.project_root,
                    &self.project.root_dir,
                ) && let Some(idx) = self.find_daemon_agent_idx(&session_id)
                {
                    let session_title = self.agents[idx].title.clone();
                    self.agents[idx].status = AiStatus::AwaitingApproval;
                    self.queue_daemon_file_change(&session_id, idx, &change);
                    if is_live {
                        crate::terminal_notify::notify_file_change_requested(
                            &session_title,
                            &change.file_path,
                            &change.description,
                        );
                    }
                }
            }
            DaemonEvent::FileChangeResolved {
                session_id,
                call_id,
                approved,
                ..
            } => {
                self.daemon_pending_file_changes.remove(&call_id);
                let removed = self.remove_pending_agent_change_by_call_id(&call_id);
                if let Some(idx) = self.find_daemon_agent_idx(&session_id)
                    && self.agents[idx].status == AiStatus::AwaitingApproval
                    && self.agents[idx].pending_acp_permission.is_none()
                {
                    self.agents[idx].status = AiStatus::Waiting;
                }
                if removed {
                    self.status = if approved {
                        "Agent file change approved".into()
                    } else {
                        "Agent file change rejected".into()
                    };
                }
            }
            DaemonEvent::ExternalFilesModified {
                project_root,
                paths,
            } => {
                if teshi_engine::workspace::path_matches(&project_root, &self.project.root_dir) {
                    self.reload_external_paths_from_daemon(&paths);
                }
            }
            DaemonEvent::UiHint {
                project_root, hint, ..
            } => {
                let project_matches = project_root.as_ref().is_none_or(|root| {
                    teshi_engine::workspace::path_matches(root, &self.project.root_dir)
                });
                if project_matches {
                    match hint {
                        UiHint::HighlightMindmapNodes {
                            step_contains,
                            color,
                        } => {
                            let parsed_color = crate::mindmap::parse_color(&color)
                                .unwrap_or(teshi_core::mindmap::HighlightColor::Yellow);
                            self.apply_mindmap_highlights(vec![crate::mindmap::HighlightRule {
                                condition: crate::mindmap::MatchCondition::StepContains(
                                    step_contains,
                                ),
                                color: parsed_color,
                            }]);
                        }
                        UiHint::FilterMindmapByName { value } => {
                            self.apply_mindmap_filter(crate::mindmap::MindMapFilter::NameContains(
                                value,
                            ));
                        }
                        UiHint::ClearMindmapFilter => {
                            self.clear_mindmap_filter();
                            self.clear_mindmap_highlights();
                        }
                    }
                }
            }
        }
    }

    fn maybe_claim_daemon_host_tool(&mut self, session_id: &str, request: PendingHostToolView) {
        if request.claimed_by.is_some() {
            return;
        }
        let project_matches = request
            .project_root
            .as_ref()
            .is_none_or(|root| teshi_engine::workspace::path_matches(root, &self.project.root_dir));
        if !project_matches {
            return;
        }
        let call_id = request.call_id.clone();
        self.daemon_pending_host_tools
            .retain(|(sid, t)| !(sid == session_id && t.call_id == call_id));
        self.daemon_pending_host_tools
            .push((session_id.to_string(), request));
        if let Some(client) = &self.daemon_client {
            client.send_command(DaemonCommand::ClaimHostTool {
                session_id: session_id.to_string(),
                call_id,
            });
        }
    }

    fn execute_claimed_daemon_host_tool(&mut self, session_id: &str, call_id: &str) {
        let Some(pos) = self
            .daemon_pending_host_tools
            .iter()
            .position(|(sid, t)| sid == session_id && t.call_id == call_id)
        else {
            return;
        };
        let (_, tool) = self.daemon_pending_host_tools.remove(pos);
        let Some(agent_idx) = self.find_daemon_agent_idx(session_id) else {
            if let Some(client) = &self.daemon_client {
                client.send_command(DaemonCommand::SubmitHostToolResult {
                    session_id: session_id.to_string(),
                    call_id: call_id.to_string(),
                    result: Err("Session no longer open in client".into()),
                    observation_message: None,
                });
            }
            return;
        };

        // `accept_agent_change` always applies `pending_agent_changes[0]`, so a relayed
        // tool may only run while that queue is empty; otherwise an unrelated change
        // (possibly another session's) would be applied and reported as this result.
        if self.has_agent_change_prompt() {
            if let Some(client) = &self.daemon_client {
                client.send_command(DaemonCommand::SubmitHostToolResult {
                    session_id: session_id.to_string(),
                    call_id: call_id.to_string(),
                    result: Err(
                        "Wait for the pending file approval before calling another host tool"
                            .into(),
                    ),
                    observation_message: None,
                });
            }
            return;
        }

        let pending_before = self.pending_agent_changes.len();
        let result = teshi_agent::execute_tool(
            self,
            &tool.call.name,
            &tool.call.arguments,
            &tool.call.id,
            agent_idx,
        )
        .map_err(|e| e.to_string());

        if result.is_ok() && self.pending_agent_changes.len() > pending_before {
            if !self
                .thread_approval_mode(agent_idx)
                .requires_manual_approval()
            {
                let applied = self
                    .accept_agent_change()
                    .map(|(_, res)| res)
                    .map_err(|e| e.to_string());
                if let Some(client) = &self.daemon_client {
                    client.send_command(DaemonCommand::SubmitHostToolResult {
                        session_id: session_id.to_string(),
                        call_id: call_id.to_string(),
                        result: applied,
                        observation_message: None,
                    });
                }
            } else {
                // Deferred until the user accepts or rejects `pending_agent_changes`.
                self.daemon_deferred_host_tools
                    .insert(call_id.to_string(), session_id.to_string());
            }
            return;
        }

        if let Some(client) = &self.daemon_client {
            client.send_command(DaemonCommand::SubmitHostToolResult {
                session_id: session_id.to_string(),
                call_id: call_id.to_string(),
                result,
                observation_message: None,
            });
        }
    }

    /// Resolve a daemon-owned headless file-change proposal via `RespondFileChange`.
    pub(crate) fn daemon_respond_file_change(&mut self, call_id: &str, approved: bool) -> bool {
        let Some(session_id) = self.daemon_pending_file_changes.remove(call_id) else {
            return false;
        };
        if let Some(client) = &self.daemon_client {
            client.send_command(DaemonCommand::RespondFileChange {
                session_id,
                call_id: call_id.to_string(),
                approved,
            });
            true
        } else {
            false
        }
    }

    /// Resolve a deferred daemon host tool call after manual file-change accept/reject.
    pub(crate) fn resolve_daemon_deferred_host_tool(
        &mut self,
        call_id: &str,
        result: Result<String, String>,
    ) -> bool {
        let Some(session_id) = self.daemon_deferred_host_tools.remove(call_id) else {
            return false;
        };
        if let Some(client) = &self.daemon_client {
            client.send_command(DaemonCommand::SubmitHostToolResult {
                session_id,
                call_id: call_id.to_string(),
                result,
                observation_message: None,
            });
            true
        } else {
            false
        }
    }

    /// Send a `CreateSession` command to the daemon.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn daemon_create_session(
        &mut self,
        project_root: Option<PathBuf>,
        member_dir: Option<PathBuf>,
        unassigned_dir: bool,
        backend_kind: AgentBackendKind,
        backend_selected: bool,
        acp_agent_id: Option<String>,
        profile_id: Option<String>,
    ) {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let seq = self.next_agent_id;
        self.next_agent_id = self.next_agent_id.wrapping_add(1);
        let session_id = format!("s-{nanos:x}-{}-{seq}", std::process::id());
        self.daemon_pending_select_ids.insert(session_id.clone());
        let workspace_id = if unassigned_dir {
            None
        } else {
            member_dir
                .as_deref()
                .or(project_root.as_deref())
                .and_then(|d| teshi_engine::workspace::context(d).map(|c| c.workspace_id))
        };
        if let Some(client) = &self.daemon_client {
            client.send_command(DaemonCommand::CreateSession {
                session_id: Some(session_id),
                project_root,
                member_dir,
                workspace_id,
                unassigned_dir,
                backend_kind,
                backend_selected,
                acp_agent_id,
                profile_id,
            });
        }
    }

    /// Send a prompt to the daemon for `agent_idx`.
    pub(crate) fn daemon_send_prompt(
        &mut self,
        agent_idx: usize,
        display_text: String,
        system_prompt: Option<String>,
        messages: Vec<ChatMessage>,
        tools: Vec<ToolDefinition>,
    ) -> bool {
        self.daemon_send_prompt_with_interrupt(
            agent_idx,
            display_text,
            system_prompt,
            messages,
            tools,
            false,
        )
    }

    /// Send a prompt to the daemon for `agent_idx`, optionally interrupting any active turn.
    pub(crate) fn daemon_send_prompt_with_interrupt(
        &mut self,
        agent_idx: usize,
        display_text: String,
        system_prompt: Option<String>,
        messages: Vec<ChatMessage>,
        tools: Vec<ToolDefinition>,
        interrupt: bool,
    ) -> bool {
        let Some(session_id) = self
            .agents
            .get(agent_idx)
            .and_then(|a| a.daemon_session_id.clone())
        else {
            return false;
        };
        let approval_mode = self.thread_approval_mode(agent_idx);
        let inject_prompt_sections = self.inject_prompt_sections;
        let project_root = Some(self.project.root_dir.clone());
        let wire_messages = messages
            .iter()
            .map(WireChatMessage::from_chat_message)
            .collect();
        if let Some(client) = &self.daemon_client {
            let req_id = client.send_command(DaemonCommand::SendPrompt {
                session_id: session_id.clone(),
                display_text,
                system_prompt,
                messages: wire_messages,
                tools,
                project_root,
                approval_mode,
                inject_prompt_sections,
                interrupt,
            });
            self.daemon_pending_prompt_reqs.insert(req_id, session_id);
            true
        } else {
            false
        }
    }

    /// Send a programmatic prompt (test-point continuation, MindMap context, or exploration)
    /// to the daemon for `agent_idx` without pushing a duplicate local message.
    pub(crate) fn daemon_submit_programmatic_prompt(
        &mut self,
        agent_idx: usize,
        prompt_text: String,
    ) -> bool {
        let mut projected = self.build_chat_messages_for_agent(agent_idx);
        projected.push(ChatMessage::text("user", prompt_text.clone()));
        let profile = self.agent_profile(agent_idx);
        let allowed: Option<&[String]> = profile.and_then(|p| match &p.tools {
            teshi_agent::definition::ToolPermission::All => None,
            teshi_agent::definition::ToolPermission::None => Some(&[] as &[String]),
            teshi_agent::definition::ToolPermission::Whitelist(list) => Some(list.as_slice()),
        });
        let tools = teshi_agent::get_tools(allowed);
        let system = Some(self.ai_system_prompt(None, agent_idx));
        self.agents[agent_idx].reset_scroll();
        self.agents[agent_idx].last_finish_reason = None;
        self.agents[agent_idx].last_stop_detail = None;
        self.agents[agent_idx].status = AiStatus::Waiting;
        self.agents[agent_idx].clear_ai_error();
        self.daemon_send_prompt(agent_idx, prompt_text, system, projected, tools)
    }

    /// Forward turn cancellation for the selected agent to the daemon.
    pub(crate) fn daemon_cancel_turn(&self, agent_idx: usize) -> bool {
        let Some(session_id) = self
            .agents
            .get(agent_idx)
            .and_then(|a| a.daemon_session_id.clone())
        else {
            return false;
        };
        if let Some(client) = &self.daemon_client {
            client.send_command(DaemonCommand::CancelTurn { session_id });
            true
        } else {
            false
        }
    }

    /// Forward an ACP permission response to the daemon.
    pub(crate) fn daemon_respond_permission(
        &self,
        agent_idx: usize,
        request_id: u64,
        option_id: Option<String>,
    ) -> bool {
        let Some(session_id) = self
            .agents
            .get(agent_idx)
            .and_then(|a| a.daemon_session_id.clone())
        else {
            return false;
        };
        if let Some(client) = &self.daemon_client {
            client.send_command(DaemonCommand::RespondPermission {
                session_id,
                request_id,
                option_id,
            });
            true
        } else {
            false
        }
    }

    /// Forward closing an open session tab to the daemon.
    pub(crate) fn daemon_close_session(&self, agent_idx: usize, force_interrupt: bool) -> bool {
        let Some(session_id) = self
            .agents
            .get(agent_idx)
            .and_then(|a| a.daemon_session_id.clone())
        else {
            return false;
        };
        if let Some(client) = &self.daemon_client {
            client.send_command(DaemonCommand::CloseSession {
                session_id,
                force_interrupt,
            });
            true
        } else {
            false
        }
    }

    /// Forward renaming a session to the daemon.
    pub(crate) fn daemon_rename_session(
        &self,
        agent_idx: usize,
        custom_title: Option<String>,
    ) -> bool {
        let Some(session_id) = self
            .agents
            .get(agent_idx)
            .and_then(|a| a.daemon_session_id.clone())
        else {
            return false;
        };
        if let Some(client) = &self.daemon_client {
            client.send_command(DaemonCommand::RenameSession {
                session_id,
                custom_title,
            });
            true
        } else {
            false
        }
    }

    /// Forward settled toggle to the daemon.
    pub(crate) fn daemon_set_settled(&self, agent_idx: usize, settled: bool) -> bool {
        let Some(session_id) = self
            .agents
            .get(agent_idx)
            .and_then(|a| a.daemon_session_id.clone())
        else {
            return false;
        };
        if let Some(client) = &self.daemon_client {
            client.send_command(DaemonCommand::SetSettled {
                session_id,
                settled,
            });
            true
        } else {
            false
        }
    }

    /// Forward backend / ACP agent switching to the daemon.
    pub(crate) fn daemon_switch_backend(
        &self,
        agent_idx: usize,
        backend_kind: AgentBackendKind,
        acp_agent_id: Option<String>,
    ) -> bool {
        let Some(session_id) = self
            .agents
            .get(agent_idx)
            .and_then(|a| a.daemon_session_id.clone())
        else {
            return false;
        };
        let approval_mode = self.approval_mode;
        let host_tools = self.agent_tools(agent_idx);
        if let Some(client) = &self.daemon_client {
            client.send_command(DaemonCommand::SwitchBackend {
                session_id,
                backend_kind,
                acp_agent_id,
                project_root: Some(self.project.root_dir.clone()),
                approval_mode,
                inject_prompt_sections: self.inject_prompt_sections,
                host_tools,
            });
            true
        } else {
            false
        }
    }

    /// Forward proactive ACP connection discovery to the daemon.
    pub(crate) fn daemon_connect_acp(&self, agent_idx: usize) -> bool {
        let Some(session_id) = self
            .agents
            .get(agent_idx)
            .and_then(|a| a.daemon_session_id.clone())
        else {
            return false;
        };
        let approval_mode = self.thread_approval_mode(agent_idx);
        let host_tools = self.agent_tools(agent_idx);
        if let Some(client) = &self.daemon_client {
            client.send_command(DaemonCommand::ConnectAcp {
                session_id,
                project_root: Some(self.project.root_dir.clone()),
                approval_mode,
                inject_prompt_sections: self.inject_prompt_sections,
                host_tools,
            });
            true
        } else {
            false
        }
    }

    /// Forward an ACP option mutation to the daemon.
    pub(crate) fn daemon_set_acp_option(
        &self,
        agent_idx: usize,
        option_id: String,
        value: serde_json::Value,
        revision: u64,
    ) -> bool {
        let Some(session_id) = self
            .agents
            .get(agent_idx)
            .and_then(|a| a.daemon_session_id.clone())
        else {
            return false;
        };
        if let Some(client) = &self.daemon_client {
            client.send_command(DaemonCommand::SetAcpOption {
                session_id,
                option_id,
                value,
                revision,
            });
            true
        } else {
            false
        }
    }

    /// Forward interactive ACP authentication to the daemon.
    pub(crate) fn daemon_authenticate_acp(&self, agent_idx: usize, method_id: String) -> bool {
        let Some(session_id) = self
            .agents
            .get(agent_idx)
            .and_then(|a| a.daemon_session_id.clone())
        else {
            return false;
        };
        if let Some(client) = &self.daemon_client {
            client.send_command(DaemonCommand::AuthenticateAcp {
                session_id,
                method_id,
            });
            true
        } else {
            false
        }
    }

    /// Forward ACP permission policy sync to the daemon.
    pub(crate) fn daemon_set_acp_policy(&self, agent_idx: usize, policy: PermissionPolicy) -> bool {
        let Some(session_id) = self
            .agents
            .get(agent_idx)
            .and_then(|a| a.daemon_session_id.clone())
        else {
            return false;
        };
        if let Some(client) = &self.daemon_client {
            client.send_command(DaemonCommand::SetAcpPolicy { session_id, policy });
            true
        } else {
            false
        }
    }

    /// Forward opening a saved session from history to the daemon.
    pub(crate) fn daemon_open_saved_session(&mut self, session_id: String) -> bool {
        self.daemon_pending_select_ids.insert(session_id.clone());
        if let Some(client) = &self.daemon_client {
            client.send_command(DaemonCommand::OpenSavedSession { session_id });
            true
        } else {
            false
        }
    }

    /// Forward deleting a saved session to the daemon.
    pub(crate) fn daemon_delete_session(&self, session_id: String) -> bool {
        if let Some(client) = &self.daemon_client {
            client.send_command(DaemonCommand::DeleteSession { session_id });
            true
        } else {
            false
        }
    }

    /// Forward active project change to the daemon.
    pub(crate) fn daemon_update_project_context(&self) {
        if let Some(client) = &self.daemon_client {
            client.update_project_context(Some(self.project.root_dir.clone()));
        }
    }

    fn send_session_command(
        &self,
        agent_idx: usize,
        build: impl FnOnce(String) -> DaemonCommand,
    ) -> bool {
        let Some(session_id) = self
            .agents
            .get(agent_idx)
            .and_then(|a| a.daemon_session_id.clone())
        else {
            return false;
        };
        if let Some(client) = &self.daemon_client {
            client.send_command(build(session_id));
            true
        } else {
            false
        }
    }

    /// Enqueue a follow-up prompt on the daemon.
    pub(crate) fn daemon_queue_prompt(
        &self,
        agent_idx: usize,
        text: String,
        resume_if_idle: bool,
    ) -> bool {
        self.send_session_command(agent_idx, |session_id| DaemonCommand::QueuePrompt {
            session_id,
            text,
            resume_if_idle,
        })
    }

    /// Pop a withdrawn queued prompt from the daemon's queue.
    pub(crate) fn daemon_pop_queued_prompt(
        &self,
        agent_idx: usize,
        expected_text: Option<String>,
    ) -> bool {
        self.send_session_command(agent_idx, |session_id| DaemonCommand::PopQueuedPrompt {
            session_id,
            expected_text,
        })
    }

    /// Ask the daemon to cancel any active turn and immediately send the front queued prompt.
    pub(crate) fn daemon_send_queued_prompt_now(
        &mut self,
        agent_idx: usize,
        expected_text: Option<String>,
    ) -> bool {
        let Some(session_id) = self
            .agents
            .get(agent_idx)
            .and_then(|a| a.daemon_session_id.clone())
        else {
            return false;
        };
        if let Some(client) = &self.daemon_client {
            let req_id = client.send_command(DaemonCommand::SendQueuedPromptNow {
                session_id: session_id.clone(),
                expected_text,
            });
            self.daemon_pending_prompt_reqs.insert(req_id, session_id);
            true
        } else {
            false
        }
    }

    /// Forward an agent profile selection to the daemon.
    pub(crate) fn daemon_select_profile(
        &self,
        agent_idx: usize,
        profile_id: Option<String>,
    ) -> bool {
        let host_tools = self.agent_tools(agent_idx);
        self.send_session_command(agent_idx, |session_id| DaemonCommand::SelectProfile {
            session_id,
            profile_id,
            host_tools,
        })
    }

    /// Forward an approval mode change to the daemon.
    pub(crate) fn daemon_set_approval_mode(
        &self,
        agent_idx: usize,
        approval_mode: teshi_agent::approval::ApprovalMode,
    ) -> bool {
        self.send_session_command(agent_idx, |session_id| DaemonCommand::SetApprovalMode {
            session_id,
            approval_mode,
        })
    }

    /// Forward the prompt-section injection toggle to the daemon.
    pub(crate) fn daemon_set_inject_prompt_sections(
        &self,
        agent_idx: usize,
        enabled: bool,
    ) -> bool {
        self.send_session_command(agent_idx, |session_id| {
            DaemonCommand::SetInjectPromptSections {
                session_id,
                enabled,
            }
        })
    }

    /// Start a fresh daemon session replacing `agent_idx` (used by `/new`).
    pub(crate) fn daemon_new_session_replacing(&mut self, agent_idx: usize) -> bool {
        let Some(old_session_id) = self
            .agents
            .get(agent_idx)
            .and_then(|a| a.daemon_session_id.clone())
        else {
            return false;
        };
        let agent = &self.agents[agent_idx];
        let project_root = Some(self.project.root_dir.clone());
        let member_dir = if agent.unassigned_dir {
            None
        } else {
            agent.member_dir.clone()
        };
        let unassigned_dir = agent.unassigned_dir;
        let preferred = AgentThread::new_with_selection(
            agent.id,
            &agent.title,
            self.acp_selection_root(),
            self.agent_selection_directory(agent_idx),
        );
        let profile_id = agent.profile_id.clone();
        self.daemon_create_session(
            project_root,
            member_dir,
            unassigned_dir,
            preferred.backend_kind(),
            preferred.backend_selected,
            preferred.selected_acp_id,
            profile_id,
        );
        if let Some(client) = &self.daemon_client {
            client.send_command(DaemonCommand::CloseSession {
                session_id: old_session_id,
                force_interrupt: true,
            });
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};
    use teshi_agent_daemon::{AgentDaemonManifest, generate_token, serve_with_listener};

    struct LocalDaemonFixture {
        manifest: AgentDaemonManifest,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl LocalDaemonFixture {
        /// Start an in-process daemon whose session store is `session_dir`.
        ///
        /// The session directory override is thread-local, so the server runs on a
        /// current-thread runtime wrapped in that override; a multi-thread runtime
        /// would let worker threads fall back to the developer's live sessions.
        fn start(session_dir: &std::path::Path) -> Self {
            let std_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = std_listener.local_addr().unwrap().port();
            std_listener.set_nonblocking(true).unwrap();
            let token = generate_token().unwrap();
            let server_token = token.clone();
            let session_dir = session_dir.to_path_buf();
            let thread = std::thread::spawn(move || {
                teshi_agent_runtime::session::with_session_dir_override(session_dir, |_| {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .unwrap();
                    rt.block_on(async move {
                        let listener = tokio::net::TcpListener::from_std(std_listener).unwrap();
                        let _ = serve_with_listener(listener, server_token, None).await;
                    });
                });
            });
            let manifest = AgentDaemonManifest::for_local(port, token);
            Self {
                manifest,
                thread: Some(thread),
            }
        }
    }

    impl Drop for LocalDaemonFixture {
        fn drop(&mut self) {
            if let Ok(client) = reqwest::blocking::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(2))
                .build()
            {
                let _ = client
                    .post(format!(
                        "http://127.0.0.1:{}/api/v1/shutdown",
                        self.manifest.port
                    ))
                    .bearer_auth(&self.manifest.token)
                    .send();
            }
            if let Some(handle) = self.thread.take() {
                let _ = handle.join();
            }
        }
    }

    impl App {
        fn attach_and_wait(&mut self, client: DaemonClient) {
            self.attach_daemon_client(client, false);
            assert!(self.daemon_sessions_loading());
            self.wait_for_daemon_sessions();
        }

        fn wait_for_daemon_sessions(&mut self) {
            let deadline = Instant::now() + Duration::from_secs(5);
            while self.daemon_sessions_loading() {
                assert!(Instant::now() < deadline, "daemon sessions did not arrive");
                self.poll_llm_events();
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    fn test_app_in_dir(project: &std::path::Path, store: &std::path::Path) -> App {
        let feature = project.join("sample.feature");
        if !feature.exists() {
            std::fs::write(&feature, "Feature: Sample\n").unwrap();
        }
        App::from_file(
            &feature,
            crate::config::load_config().unwrap(),
            store.to_path_buf(),
        )
        .unwrap()
    }

    fn buffer_text(terminal: &Terminal<TestBackend>) -> String {
        let buf = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn snapshot_hydrates_offline_completion_and_draft() {
        use teshi_agent_daemon::{ServerMessage, manager::SessionManager};

        crate::session::with_temp_session_dir(|_| {
            let project = tempfile::tempdir().unwrap();
            let mut manager = SessionManager::new(0);
            manager
                .handle_command(
                    "test-client",
                    DaemonCommand::CreateSession {
                        session_id: Some("offline-done".into()),
                        project_root: Some(project.path().to_path_buf()),
                        member_dir: None,
                        workspace_id: None,
                        unassigned_dir: false,
                        backend_kind: AgentBackendKind::Native,
                        backend_selected: false,
                        acp_agent_id: None,
                        profile_id: None,
                    },
                )
                .unwrap();
            let ServerMessage::FullSnapshot { mut sessions, .. } = manager.full_snapshot() else {
                panic!("expected session snapshot");
            };
            let mut snap = sessions.pop().unwrap();
            // A turn that finished while this window was closed arrives with
            // the snapshot still unread.
            snap.last_completion = Some(teshi_agent_runtime::session::PersistedCompletion {
                answer_index: 0,
                completed_at_ms: 1735000000123,
                seen: false,
            });
            snap.draft = "typed while away".into();

            let mut thread = AgentThread::new(0, "Offline");
            thread.apply_daemon_snapshot(&snap);
            assert!(thread.unseen_completion);
            assert_eq!(
                thread.pending_completion_ms,
                Some(1735000000123),
                "the restored badge keeps its real completion time"
            );
            assert_eq!(thread.input.text(), "typed while away");
            assert!(
                thread.chat.queue.is_empty(),
                "adopting a draft never queues it"
            );
            thread.input.set_text(String::new());

            // A record the user already read never re-badges, even when a
            // stale snapshot still claims unread.
            thread.set_unseen_completion(false);
            thread.apply_daemon_snapshot(&snap);
            assert!(!thread.unseen_completion);
            assert_eq!(thread.pending_completion_ms, None);
            assert!(
                thread.input.text().is_empty(),
                "a snapshot still carrying the old draft must respect a local clear"
            );

            // A read record stays quiet on a fresh window too, while the
            // draft is still adopted.
            snap.last_completion.as_mut().unwrap().seen = true;
            let mut fresh = AgentThread::new(1, "Read");
            fresh.apply_daemon_snapshot(&snap);
            assert!(!fresh.unseen_completion);
            assert_eq!(fresh.pending_completion_ms, None);
            assert_eq!(fresh.input.text(), "typed while away");
        });
    }

    #[test]
    fn test_acp_connection_shows_loading_until_a_prompt_is_submitted() {
        use crate::{app::ClickableRegion, keymap::Action};
        use teshi_agent_daemon::{ServerMessage, manager::SessionManager};

        crate::session::with_temp_session_dir(|_| {
            let project = tempfile::tempdir().unwrap();
            let store = tempfile::tempdir().unwrap();
            teshi_engine::initialize_requirement_store(store.path()).unwrap();
            let mut app = test_app_in_dir(project.path(), store.path());
            app.active_tab = crate::app::MainTab::Ai;
            app.ai_chat_empty = false;
            app.ai_sidebar_collapsed = false;

            let session_id = "loading-acp";
            let mut manager = SessionManager::new(0);
            manager
                .handle_command(
                    "test-client",
                    DaemonCommand::CreateSession {
                        session_id: Some(session_id.into()),
                        project_root: Some(project.path().to_path_buf()),
                        member_dir: None,
                        workspace_id: None,
                        unassigned_dir: false,
                        backend_kind: AgentBackendKind::Acp,
                        backend_selected: true,
                        acp_agent_id: None,
                        profile_id: None,
                    },
                )
                .unwrap();
            let ServerMessage::FullSnapshot { mut sessions, .. } = manager.full_snapshot() else {
                panic!("expected session snapshot");
            };
            let mut session = sessions.pop().unwrap();
            session.status = SessionStatus::Connecting;
            app.agent_mut().apply_daemon_snapshot(&session);

            let mut terminal = Terminal::new(TestBackend::new(150, 40)).unwrap();
            let mut check_render = |app: &mut App, working: bool| {
                terminal
                    .draw(|frame| crate::ui::render(frame, app))
                    .unwrap();
                let rendered = buffer_text(&terminal);
                assert_eq!(
                    rendered.contains(crate::i18n::t("chat.sidebar.working")),
                    working,
                    "{rendered}"
                );
                assert_eq!(
                    app.clickable_regions.iter().any(|region| matches!(
                        region,
                        ClickableRegion::ActionButton {
                            action: Action::AiCancel,
                            ..
                        }
                    )),
                    working,
                    "{rendered}"
                );
                rendered
            };
            let loading = check_render(&mut app, false);
            assert!(loading.contains("Loading"), "{loading}");
            assert!(app.agent().task_started.is_none());
            assert!(!app.agent().is_actively_running());

            for (seq, (queue, working)) in [(vec!["Hello".into()], true), (vec![], false)]
                .into_iter()
                .enumerate()
            {
                app.apply_daemon_event(SequencedEvent {
                    seq: seq as u64 + 1,
                    event: DaemonEvent::QueueUpdated {
                        session_id: session_id.into(),
                        queue,
                    },
                });
                check_render(&mut app, working);
            }

            app.apply_daemon_event(SequencedEvent {
                seq: 3,
                event: DaemonEvent::SessionStatusChanged {
                    session_id: session_id.into(),
                    status: SessionStatus::Running,
                    last_error: None,
                    tool_status: None,
                    task_started_ms: Some(1),
                    task_elapsed_ms: 0,
                },
            });
            check_render(&mut app, true);
            assert!(app.agent().task_started.is_some());
        });
    }

    #[test]
    fn test_sidebar_backend_colors_follow_daemon_session_events() {
        use crate::{app::ClickableRegion, keymap::Action, theme};
        use teshi_agent_daemon::{ServerMessage, manager::SessionManager};

        crate::session::with_temp_session_dir(|_| {
            let project = tempfile::tempdir().unwrap();
            let store = tempfile::tempdir().unwrap();
            teshi_engine::initialize_requirement_store(store.path()).unwrap();
            let mut app = test_app_in_dir(project.path(), store.path());
            app.persist_sidebar_state = false;
            app.active_tab = crate::app::MainTab::Ai;
            app.ai_sidebar_collapsed = false;
            app.ai_sidebar_settled_expanded = true;
            app.active_model_label = None;
            app.agents = vec![AgentThread::new_with_backend(
                0,
                "Native",
                AgentBackendKind::Native,
            )];
            app.agents[0].daemon_session_id = Some("native".into());
            app.agents[0].mirrored_connected = true;
            app.next_agent_id = 1;

            let session_id = "acp-sidebar";
            let mut manager = SessionManager::new(0);
            manager
                .handle_command(
                    "test-client",
                    DaemonCommand::CreateSession {
                        session_id: Some(session_id.into()),
                        project_root: Some(project.path().to_path_buf()),
                        member_dir: None,
                        workspace_id: None,
                        unassigned_dir: false,
                        backend_kind: AgentBackendKind::Acp,
                        backend_selected: true,
                        acp_agent_id: Some("TestAgent".into()),
                        profile_id: None,
                    },
                )
                .unwrap();
            let ServerMessage::FullSnapshot { mut sessions, .. } = manager.full_snapshot() else {
                panic!("expected session snapshot");
            };
            let fresh = sessions.pop().unwrap();
            let controls = teshi_agent_runtime::AcpControls {
                ready: true,
                session_id: Some("remote-session".into()),
                ..Default::default()
            };
            let archived = SessionSnapshot {
                settled: true,
                is_connected: true,
                acp_session_id: controls.session_id.clone(),
                acp_controls: Some(controls.clone()),
                ..fresh.clone()
            };
            let retired = SessionSnapshot {
                is_connected: false,
                acp_controls: None,
                ..archived.clone()
            };

            let mut terminal = Terminal::new(TestBackend::new(120, 36)).unwrap();
            for (seq, (phase, event, blue)) in [
                (
                    "new",
                    DaemonEvent::SessionCreated {
                        session: Box::new(fresh),
                    },
                    false,
                ),
                (
                    "connected",
                    DaemonEvent::AcpControlsUpdated {
                        session_id: session_id.into(),
                        controls: controls.clone(),
                    },
                    true,
                ),
                (
                    "reply completed",
                    DaemonEvent::TurnCompleted {
                        session_id: session_id.into(),
                        model: "test".into(),
                        input_tokens: None,
                        output_tokens: None,
                        finish_reason: None,
                        detail: None,
                        completed_answer_index: None,
                        last_activity_ms: 1,
                    },
                    true,
                ),
                (
                    "archived",
                    DaemonEvent::SessionUpdated {
                        session: Box::new(archived),
                    },
                    true,
                ),
                (
                    "retired",
                    DaemonEvent::SessionUpdated {
                        session: Box::new(retired),
                    },
                    false,
                ),
                (
                    "reconnected",
                    DaemonEvent::AcpControlsUpdated {
                        session_id: session_id.into(),
                        controls,
                    },
                    true,
                ),
            ]
            .into_iter()
            .enumerate()
            {
                app.handle_daemon_notification(ClientNotification::Event(SequencedEvent {
                    seq: seq as u64 + 1,
                    event,
                }));

                for selected in [0, 1] {
                    app.selected_agent = selected;
                    terminal
                        .draw(|frame| crate::ui::render(frame, &mut app))
                        .unwrap();
                    let buf = terminal.backend().buffer();
                    for (idx, label) in [(0, "Native"), (1, "TestAgent")] {
                        let rect = app
                            .clickable_regions
                            .iter()
                            .find_map(|region| match region {
                                ClickableRegion::ActionButton {
                                    rect,
                                    action: Action::AgentSelect(index),
                                    ..
                                } if *index == idx => Some(*rect),
                                _ => None,
                            })
                            .expect("sidebar card");
                        let y = rect.y + 1;
                        let label_end = rect.right() - 1;
                        let label_start = label_end - label.len() as u16;
                        let rendered: String = (label_start..label_end)
                            .map(|x| buf[(x, y)].symbol())
                            .collect();
                        assert_eq!(rendered, label, "{phase}, selected={selected}");
                        let gray = if selected == idx {
                            theme::FOOTER_DESC
                        } else {
                            theme::MUTED
                        };
                        assert_eq!(buf[(rect.x + 1, y)].fg, gray, "{phase}, {label} location");
                        let expected = if idx == 1 && blue { theme::INFO } else { gray };
                        for x in label_start..label_end {
                            assert_eq!(
                                buf[(x, y)].fg,
                                expected,
                                "{phase}, {label}, selected={selected}"
                            );
                        }
                    }
                }
            }
        });
    }

    #[test]
    fn test_daemon_session_id_is_rendered_in_chat_header_and_copyable() {
        let project = tempfile::tempdir().unwrap();
        let store = tempfile::tempdir().unwrap();
        teshi_engine::initialize_requirement_store(store.path()).unwrap();
        let mut app = test_app_in_dir(project.path(), store.path());
        app.persist_sidebar_state = false;
        app.active_tab = crate::app::MainTab::Ai;
        app.ai_sidebar_collapsed = true;
        app.agents[0].daemon_session_id = Some("daemon-session-a1b2c3".into());

        let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
        terminal
            .draw(|frame| crate::ui::render(frame, &mut app))
            .unwrap();
        let rendered = buffer_text(&terminal);
        assert!(
            rendered.contains("daemon-session-a1b2c3"),
            "daemon-mode chat header must display the daemon session ID:\n{rendered}"
        );
        let copy_rect = app
            .clickable_regions
            .iter()
            .find_map(|region| match region {
                crate::app::ClickableRegion::ActionButton {
                    rect,
                    action: crate::keymap::Action::AiCopySessionId,
                    ..
                } => Some(*rect),
                _ => None,
            });
        assert!(
            copy_rect.is_some(),
            "daemon-mode session ID must be registered as a copy target"
        );
        assert_eq!(
            app.agent().current_session_id(),
            Some("daemon-session-a1b2c3")
        );

        let mut session = crate::session::Session::from_messages(Vec::new(), None);
        session.id = "daemon-session-a1b2c3".into();
        app.session_list = vec![session];
        app.session_panel_active = true;
        app.session_panel_selection = 0;
        terminal
            .draw(|frame| crate::ui::render(frame, &mut app))
            .unwrap();
        let panel = buffer_text(&terminal);
        assert!(
            panel.contains('●'),
            "daemon-mode session browser must mark the open daemon session as current:\n{panel}"
        );
    }

    #[test]
    fn startup_renders_before_daemon_history_and_restores_the_selected_draft() {
        use crate::app::MainTab;
        use crate::keymap::Action;
        use crate::session::{GlobalSidebarState, Session};

        crate::session::with_temp_session_dir(|sessions| {
            let project = tempfile::tempdir().unwrap();
            let store = tempfile::tempdir().unwrap();
            teshi_engine::initialize_requirement_store(store.path()).unwrap();
            for id in ["first", "second"] {
                let mut session = Session::from_messages(Vec::new(), None);
                session.id = id.to_owned();
                session.draft = format!("draft {id}");
                session.project_root = Some(project.path().to_owned());
                session.save().unwrap();
            }
            GlobalSidebarState {
                open_session_ids: vec!["first".into(), "second".into()],
                active_session_id: Some("second".into()),
                ..Default::default()
            }
            .save()
            .unwrap();

            let cli = crate::cli::Cli {
                command: None,
                recursive: false,
                paths: vec![project.path().display().to_string()],
                workspace: None,
                requirements_root: Some(store.path().to_owned()),
                standalone: false,
            };
            let standalone = App::from_cli(&cli).unwrap();
            assert_eq!(standalone.agents.len(), 2);
            assert_eq!(standalone.agent().input.text(), "draft second");

            let daemon = LocalDaemonFixture::start(sessions);
            let mut app = App::load_cli_project(&cli).unwrap();
            app.set_ui_locale(teshi_engine::UiLocalePreference::En);
            let client =
                DaemonClient::connect(daemon.manifest.clone(), Some(project.path().to_owned()))
                    .unwrap();
            app.attach_daemon_client(client, false);
            app.restore_startup_sidebar();
            // No notification has been polled. Drawing and changing tabs must
            // work without exposing a local copy of either transcript.
            assert!(app.daemon_sessions_loading());
            assert_eq!(app.agents.len(), 1);
            assert!(app.agent().input.is_empty());
            let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
            terminal
                .draw(|frame| crate::ui::render(frame, &mut app))
                .unwrap();
            app.handle_action(Action::SelectTab(MainTab::Ai)).unwrap();
            terminal
                .draw(|frame| crate::ui::render(frame, &mut app))
                .unwrap();
            assert!(buffer_text(&terminal).contains(crate::i18n::t("chat.sessions_loading")));
            app.handle_action(Action::AiFocusInput).unwrap();
            assert!(!app.ai_input_focused);
            app.handle_action(Action::SelectTab(MainTab::Explore))
                .unwrap();
            assert_eq!(app.active_tab, MainTab::Explore);

            app.wait_for_daemon_sessions();
            assert_eq!(app.agents.len(), 2);
            assert_eq!(app.agent().input.text(), "draft second");
            assert!(app.ai_chat_empty);
        });
    }

    #[test]
    fn test_daemon_snapshot_mirrors_backend_selection_warning() {
        crate::session::with_temp_session_dir(|sessions| {
            let project = tempfile::tempdir().unwrap();
            let store = tempfile::tempdir().unwrap();
            teshi_engine::initialize_requirement_store(store.path()).unwrap();
            let daemon = LocalDaemonFixture::start(sessions);

            let mut app = test_app_in_dir(project.path(), store.path());
            let client =
                DaemonClient::connect(daemon.manifest.clone(), Some(project.path().to_path_buf()))
                    .unwrap();
            app.attach_and_wait(client);
            assert!(app.is_daemon_mode());

            assert!(app.daemon_switch_backend(
                0,
                AgentBackendKind::Acp,
                Some("missing-daemon-acp-agent".into()),
            ));
            let deadline = Instant::now() + Duration::from_secs(10);
            while app.agent().selection_warning().is_none() && Instant::now() < deadline {
                app.poll_llm_events();
                std::thread::sleep(Duration::from_millis(15));
            }
            let warning = app
                .agent()
                .selection_warning()
                .expect("daemon snapshot selection_warning must mirror into the TUI thread");
            assert!(
                warning.contains("missing-daemon-acp-agent") || warning.contains("not installed"),
                "{warning}"
            );
        });
    }

    #[test]
    fn test_tui_daemon_quit_dialog_reports_background_agents_and_running_tab_close_warns() {
        crate::session::with_temp_session_dir(|sessions| {
            let project = tempfile::tempdir().unwrap();
            let store = tempfile::tempdir().unwrap();
            teshi_engine::initialize_requirement_store(store.path()).unwrap();
            let daemon = LocalDaemonFixture::start(sessions);

            let mut app = test_app_in_dir(project.path(), store.path());
            let client =
                DaemonClient::connect(daemon.manifest.clone(), Some(project.path().to_path_buf()))
                    .unwrap();
            app.attach_and_wait(client);
            assert!(app.is_daemon_mode());
            assert!(app.agents[0].daemon_session_id.is_some());

            // Simulate one active background agent waiting for permission.
            app.agents[0].status = AiStatus::AwaitingApproval;
            app.agents[0].pending_acp_permission = Some(AcpPermissionPrompt {
                summary: String::new(),
                request_id: 1,
                options: vec![],
                selected: 0,
            });
            app.quit_pending_confirm = true;

            let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
            terminal
                .draw(|frame| crate::ui::render(frame, &mut app))
                .unwrap();
            let rendered = buffer_text(&terminal);
            assert!(
                rendered.contains("background") || rendered.contains("后台"),
                "quit dialog in daemon mode must clarify background daemon stays running:\n{rendered}"
            );

            // Adding a second tab and trying to close the active tab should show an explicit interruption warning.
            app.quit_pending_confirm = false;
            app.daemon_create_session(
                Some(project.path().to_path_buf()),
                None,
                false,
                AgentBackendKind::Native,
                true,
                None,
                None,
            );
            let deadline = Instant::now() + Duration::from_secs(3);
            while app.agents.len() < 2 && Instant::now() < deadline {
                app.poll_llm_events();
                std::thread::sleep(Duration::from_millis(15));
            }
            assert_eq!(app.agents.len(), 2);
            app.selected_agent = 0;
            app.agents[0].status = AiStatus::Waiting;
            app.handle_action(crate::keymap::Action::AgentClose)
                .unwrap();
            let confirm = app
                .pending_delete
                .as_ref()
                .expect("closing a running tab must prompt for confirmation");
            assert!(
                confirm.label.contains("interrupt") || confirm.label.contains("中断"),
                "running tab close confirmation must warn about interruption: {}",
                confirm.label
            );
        });
    }

    #[test]
    fn test_two_tui_apps_mirror_renames_and_new_sessions_via_daemon() {
        crate::session::with_temp_session_dir(|sessions| {
            let project = tempfile::tempdir().unwrap();
            let store = tempfile::tempdir().unwrap();
            teshi_engine::initialize_requirement_store(store.path()).unwrap();
            let daemon = LocalDaemonFixture::start(sessions);

            let mut app_a = test_app_in_dir(project.path(), store.path());
            let mut app_b = test_app_in_dir(project.path(), store.path());

            let client_a =
                DaemonClient::connect(daemon.manifest.clone(), Some(project.path().to_path_buf()))
                    .unwrap();
            app_a.attach_and_wait(client_a);

            let client_b =
                DaemonClient::connect(daemon.manifest.clone(), Some(project.path().to_path_buf()))
                    .unwrap();
            app_b.attach_and_wait(client_b);

            assert_eq!(
                app_a.agents[0].daemon_session_id,
                app_b.agents[0].daemon_session_id
            );

            app_a.daemon_rename_session(0, Some("Mirrored Across Windows".into()));
            let deadline = Instant::now() + Duration::from_secs(3);
            while app_b.agents[0].title != "Mirrored Across Windows" && Instant::now() < deadline {
                app_b.poll_llm_events();
                std::thread::sleep(Duration::from_millis(15));
            }
            assert_eq!(app_b.agents[0].title, "Mirrored Across Windows");
        });
    }

    #[test]
    fn selected_daemon_completion_stays_unread_until_composer_blurs() {
        use crate::{
            app::{ClickableRegion, MainTab},
            keymap::Action,
        };

        crate::session::with_temp_session_dir(|_| {
            let project = tempfile::tempdir().unwrap();
            let store = tempfile::tempdir().unwrap();
            teshi_engine::initialize_requirement_store(store.path()).unwrap();
            let mut app = test_app_in_dir(project.path(), store.path());
            app.active_tab = MainTab::Ai;
            app.ai_chat_empty = false;
            app.ai_sidebar_collapsed = false;
            app.ai_input_focused = true;
            app.ai_sidebar_focused = false;
            let idx = app.selected_agent;
            app.agents[idx].daemon_session_id = Some("selected".into());
            app.agents[idx].status = AiStatus::Waiting;
            let completed_at_ms = 1_735_000_000_123;

            for (seq, event) in [
                DaemonEvent::TurnCompleted {
                    session_id: "selected".into(),
                    model: "test".into(),
                    input_tokens: None,
                    output_tokens: None,
                    finish_reason: None,
                    detail: None,
                    completed_answer_index: Some(0),
                    last_activity_ms: completed_at_ms,
                },
                DaemonEvent::SessionStatusChanged {
                    session_id: "selected".into(),
                    status: SessionStatus::Idle,
                    last_error: None,
                    tool_status: None,
                    task_started_ms: None,
                    task_elapsed_ms: 1_000,
                },
            ]
            .into_iter()
            .enumerate()
            {
                app.handle_daemon_notification(ClientNotification::Event(SequencedEvent {
                    seq: seq as u64 + 1,
                    event,
                }));
                assert!(
                    app.agents[idx].unseen_completion,
                    "daemon event {seq} must leave the selected conversation unread"
                );
                assert!(!app.agents[idx].last_completion.as_ref().unwrap().seen);
            }

            let mut terminal = Terminal::new(TestBackend::new(120, 36)).unwrap();
            let mut draw_has_badge = |app: &mut App| {
                terminal
                    .draw(|frame| crate::ui::render(frame, app))
                    .unwrap();
                let card = app
                    .clickable_regions
                    .iter()
                    .find_map(|region| match region {
                        ClickableRegion::ActionButton {
                            rect,
                            action: Action::AgentSelect(index),
                            ..
                        } if *index == idx => Some(*rect),
                        _ => None,
                    })
                    .expect("selected conversation card");
                let buffer = terminal.backend().buffer();
                (card.x..card.right()).any(|x| buffer[(x, card.y)].symbol() == "✓")
            };
            for _ in 0..2 {
                assert!(draw_has_badge(&mut app));
                assert!(app.ai_input_focused);
                assert_eq!(app.agents[idx].pending_completion_ms, Some(completed_at_ms));
                assert!(!app.agents[idx].last_completion.as_ref().unwrap().seen);
            }

            app.handle_action(Action::AiBlurInput).unwrap();
            assert!(!app.ai_input_focused);
            assert!(!app.agents[idx].unseen_completion);
            assert!(app.agents[idx].last_completion.as_ref().unwrap().seen);
            assert!(!draw_has_badge(&mut app));
        });
    }

    #[test]
    fn test_alt_n_visits_new_daemon_completions_in_recency_order() {
        use crate::{app::MainTab, keymap::Action};

        let project = tempfile::tempdir().unwrap();
        let store = tempfile::tempdir().unwrap();
        teshi_engine::initialize_requirement_store(store.path()).unwrap();
        let mut app = test_app_in_dir(project.path(), store.path());
        app.persist_sidebar_state = false;
        app.active_tab = MainTab::Explore;
        app.selected_agent = 0;
        app.agents = (0..4)
            .map(|id| {
                let mut agent =
                    AgentThread::new_with_backend(id, "Agent", AgentBackendKind::Native);
                agent.daemon_session_id = Some(format!("session-{id}"));
                agent
            })
            .collect();
        app.agents[0].status = AiStatus::Waiting;
        app.agents[1].unseen_completion = true;
        app.agents[1].last_activity_at = unix_ms_to_system_time(1_000);
        app.handle_action(Action::AgentNextCompleted).unwrap();
        assert_eq!(app.selected_agent, 1);

        for id in 2..4 {
            app.apply_daemon_event(SequencedEvent {
                seq: id,
                event: DaemonEvent::TurnCompleted {
                    session_id: format!("session-{id}"),
                    model: "mock".into(),
                    input_tokens: None,
                    output_tokens: None,
                    finish_reason: None,
                    detail: None,
                    completed_answer_index: Some(0),
                    last_activity_ms: id * 1_000,
                },
            });
        }

        for expected in [3, 2, 1, 0] {
            app.handle_action(Action::AgentNextCompleted).unwrap();
            assert_eq!(app.selected_agent, expected);
        }
        assert!(app.agents[2].unseen_completion);
        assert!(app.agents[3].unseen_completion);
    }

    #[test]
    fn test_tui_daemon_bridge_handles_file_changes_external_reloads_and_ui_hints() {
        let project = tempfile::tempdir().unwrap();
        let store = tempfile::tempdir().unwrap();
        teshi_engine::initialize_requirement_store(store.path()).unwrap();

        let mut app = test_app_in_dir(project.path(), store.path());
        app.agents[0].daemon_session_id = Some("sess-1".into());

        // 1. FileChangeRequested queues a diff-backed pending change and marks agent AwaitingApproval.
        let new_file = project.path().join("added_by_daemon.feature");
        let change = teshi_agent_daemon::PendingFileChangeView {
            call_id: "call-42".into(),
            description: "Create added_by_daemon.feature".into(),
            file_path: "added_by_daemon.feature".into(),
            absolute_path: new_file.clone(),
            project_root: project.path().to_path_buf(),
            is_new_file: true,
            old_content: String::new(),
            new_content: "Feature: Added\n  Scenario: Check\n    Given ready\n".into(),
        };
        app.apply_daemon_event(SequencedEvent {
            seq: 1,
            event: DaemonEvent::FileChangeRequested {
                session_id: "sess-1".into(),
                change,
            },
        });
        assert!(app.has_agent_change_prompt());
        assert_eq!(app.pending_agent_changes.len(), 1);
        assert_eq!(app.agents[0].status, AiStatus::AwaitingApproval);
        assert!(app.daemon_pending_file_changes.contains_key("call-42"));

        // 2. FileChangeResolved (e.g., approved by another TUI window) clears the local prompt.
        app.apply_daemon_event(SequencedEvent {
            seq: 2,
            event: DaemonEvent::FileChangeResolved {
                session_id: "sess-1".into(),
                call_id: "call-42".into(),
                approved: true,
                resolved_by_client: "other-client".into(),
            },
        });
        assert!(!app.has_agent_change_prompt());
        assert!(!app.daemon_pending_file_changes.contains_key("call-42"));
        assert_eq!(app.agents[0].status, AiStatus::Waiting);

        // 3. ExternalFilesModified loads newly written feature files into the TUI project.
        std::fs::write(
            &new_file,
            "Feature: Added\n  Scenario: Check\n    Given ready\n",
        )
        .unwrap();
        app.apply_daemon_event(SequencedEvent {
            seq: 3,
            event: DaemonEvent::ExternalFilesModified {
                project_root: project.path().to_path_buf(),
                paths: vec![new_file.clone()],
            },
        });
        assert!(
            app.project
                .features
                .iter()
                .any(|f| f.file_path == new_file && f.name == "Added"),
            "ExternalFilesModified must load newly created feature file into App::project"
        );

        // 4. UiHint applies MindMap highlights, filters, and clear hints cleanly.
        app.apply_daemon_event(SequencedEvent {
            seq: 4,
            event: DaemonEvent::UiHint {
                session_id: "sess-1".into(),
                project_root: Some(project.path().to_path_buf()),
                hint: UiHint::HighlightMindmapNodes {
                    step_contains: "ready".into(),
                    color: "cyan".into(),
                },
            },
        });
        assert!(
            !app.mindmap_index.highlights.is_empty(),
            "HighlightMindmapNodes hint must populate mindmap highlight rules"
        );

        app.apply_daemon_event(SequencedEvent {
            seq: 5,
            event: DaemonEvent::UiHint {
                session_id: "sess-1".into(),
                project_root: Some(project.path().to_path_buf()),
                hint: UiHint::FilterMindmapByName {
                    value: "Added".into(),
                },
            },
        });
        assert!(
            app.mindmap_index.filter.is_some(),
            "FilterMindmapByName hint must set active mindmap filter"
        );

        app.apply_daemon_event(SequencedEvent {
            seq: 6,
            event: DaemonEvent::UiHint {
                session_id: "sess-1".into(),
                project_root: Some(project.path().to_path_buf()),
                hint: UiHint::ClearMindmapFilter,
            },
        });
        assert!(app.mindmap_index.filter.is_none());
        assert!(app.mindmap_index.highlights.is_empty());
    }

    #[test]
    fn test_tui_daemon_bridge_mirrors_reasoning_queue_controls_and_slash_commands() {
        crate::session::with_temp_session_dir(|sessions| {
            let project = tempfile::tempdir().unwrap();
            let store = tempfile::tempdir().unwrap();
            teshi_engine::initialize_requirement_store(store.path()).unwrap();
            let daemon = LocalDaemonFixture::start(sessions);

            let mut app_a = test_app_in_dir(project.path(), store.path());
            let mut app_b = test_app_in_dir(project.path(), store.path());

            let client_a =
                DaemonClient::connect(daemon.manifest.clone(), Some(project.path().to_path_buf()))
                    .unwrap();
            app_a.attach_and_wait(client_a);

            let client_b =
                DaemonClient::connect(daemon.manifest.clone(), Some(project.path().to_path_buf()))
                    .unwrap();
            app_b.attach_and_wait(client_b);

            // 1. Live reasoning stream deltas mirror to `effective_partial_reasoning` and clear on completion.
            app_a.apply_daemon_event(SequencedEvent {
                seq: 900,
                event: DaemonEvent::StreamDelta {
                    session_id: app_a.agents[0].daemon_session_id.clone().unwrap(),
                    is_reasoning: true,
                    delta: "thinking step 1...".into(),
                },
            });
            assert_eq!(
                app_a.agents[0].effective_partial_reasoning(),
                "thinking step 1..."
            );
            app_a.apply_daemon_event(SequencedEvent {
                seq: 901,
                event: DaemonEvent::TurnCompleted {
                    session_id: app_a.agents[0].daemon_session_id.clone().unwrap(),
                    model: "test".into(),
                    input_tokens: None,
                    output_tokens: None,
                    finish_reason: None,
                    detail: None,
                    completed_answer_index: None,
                    last_activity_ms: 1,
                },
            });
            assert!(app_a.agents[0].effective_partial_reasoning().is_empty());

            // 2. Queuing while busy and withdrawing via `/unqueue` syncs across both TUI clients.
            app_a.agents[0].status = AiStatus::Waiting;
            app_a.agents[0].input.set_text("queued from TUI".into());
            app_a
                .handle_action(crate::keymap::Action::AiSendMessage)
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(3);
            while app_b.agents[0].chat.queue.front().map(String::as_str) != Some("queued from TUI")
                && Instant::now() < deadline
            {
                app_b.poll_llm_events();
                std::thread::sleep(Duration::from_millis(15));
            }
            assert_eq!(
                app_b.agents[0].chat.queue.front().map(String::as_str),
                Some("queued from TUI")
            );

            app_a.execute_slash_command("unqueue").unwrap();
            let deadline = Instant::now() + Duration::from_secs(3);
            while !app_b.agents[0].chat.queue.is_empty() && Instant::now() < deadline {
                app_b.poll_llm_events();
                std::thread::sleep(Duration::from_millis(15));
            }
            assert!(app_b.agents[0].chat.queue.is_empty());

            // 3. `/rename` syncs custom title through the daemon.
            app_a.execute_slash_command("rename Slash Synced").unwrap();
            let deadline = Instant::now() + Duration::from_secs(3);
            while app_b.agents[0].title != "Slash Synced" && Instant::now() < deadline {
                app_b.poll_llm_events();
                std::thread::sleep(Duration::from_millis(15));
            }
            assert_eq!(app_b.agents[0].title, "Slash Synced");

            // 4. `/new` creates a fresh daemon session cleanly without dropping daemon mode.
            let old_id = app_a.agents[0].daemon_session_id.clone().unwrap();
            app_a.execute_slash_command("new").unwrap();
            let deadline = Instant::now() + Duration::from_secs(3);
            while (app_a.agents.len() != 1
                || app_a.agents[0].daemon_session_id.as_deref() == Some(old_id.as_str()))
                && Instant::now() < deadline
            {
                app_a.poll_llm_events();
                std::thread::sleep(Duration::from_millis(15));
            }
            assert_ne!(
                app_a.agents[0].daemon_session_id.as_deref(),
                Some(old_id.as_str())
            );
        });
    }

    #[test]
    fn test_tui_daemon_bridge_effective_connected_error_rollback_and_project_scoping() {
        let project_a = tempfile::tempdir().unwrap();
        let project_b = tempfile::tempdir().unwrap();
        let store = tempfile::tempdir().unwrap();
        teshi_engine::initialize_requirement_store(store.path()).unwrap();

        let mut app = test_app_in_dir(project_a.path(), store.path());
        app.agents[0].daemon_session_id = Some("sess-1".into());
        assert!(!app.agents[0].effective_is_connected());

        app.agents[0].mirrored_connected = true;
        assert!(app.agents[0].effective_is_connected());

        // FileChangeRequested from another project must not enter this window's approval queue.
        let foreign_change = teshi_agent_daemon::PendingFileChangeView {
            call_id: "call-foreign".into(),
            description: "Create foreign.feature".into(),
            file_path: "foreign.feature".into(),
            absolute_path: project_b.path().join("foreign.feature"),
            project_root: project_b.path().to_path_buf(),
            is_new_file: true,
            old_content: String::new(),
            new_content: "Feature: Foreign\n".into(),
        };
        app.apply_daemon_event(SequencedEvent {
            seq: 10,
            event: DaemonEvent::FileChangeRequested {
                session_id: "sess-1".into(),
                change: foreign_change,
            },
        });
        assert!(!app.has_agent_change_prompt());

        // SendPrompt Error notification rolls back optimistic AiStatus::Waiting to AiStatus::Error.
        app.agents[0].status = AiStatus::Waiting;
        app.daemon_pending_prompt_reqs
            .insert(77, "sess-1".to_string());
        app.handle_daemon_notification(ClientNotification::Error {
            req_id: Some(77),
            code: "command_failed".into(),
            message: "No LLM configured".into(),
        });
        assert_eq!(app.agents[0].status, AiStatus::Error);
        let error = app.agents[0].last_error.as_deref().unwrap_or_default();
        assert!(error.contains("No LLM configured"), "{error}");
    }

    #[test]
    fn test_closing_an_earlier_tab_keeps_the_selected_session() {
        let project = tempfile::tempdir().unwrap();
        let store = tempfile::tempdir().unwrap();
        teshi_engine::initialize_requirement_store(store.path()).unwrap();

        let mut app = test_app_in_dir(project.path(), store.path());
        app.agents[0].daemon_session_id = Some("sess-a".into());
        app.agents[0].title = "A".into();

        let mut tab_b = AgentThread::new_with_backend(1, "B", AgentBackendKind::Native);
        tab_b.daemon_session_id = Some("sess-b".into());
        app.agents.push(tab_b);
        let mut tab_c = AgentThread::new_with_backend(2, "C", AgentBackendKind::Native);
        tab_c.daemon_session_id = Some("sess-c".into());
        app.agents.push(tab_c);
        app.selected_agent = 1;

        app.apply_daemon_event(SequencedEvent {
            seq: 1,
            event: DaemonEvent::SessionClosed {
                session_id: "sess-a".into(),
            },
        });

        assert_eq!(app.agents.len(), 2);
        assert_eq!(app.selected_agent, 0);
        assert_eq!(app.agents[0].daemon_session_id.as_deref(), Some("sess-b"));
        assert_eq!(app.agents[1].daemon_session_id.as_deref(), Some("sess-c"));
    }

    #[test]
    fn reconcile_daemon_snapshot_prefers_first_non_settled_session() {
        use teshi_agent_daemon::{ServerMessage, manager::SessionManager};

        crate::session::with_temp_session_dir(|_| {
            let project = tempfile::tempdir().unwrap();
            let store = tempfile::tempdir().unwrap();
            teshi_engine::initialize_requirement_store(store.path()).unwrap();

            let mut app = test_app_in_dir(project.path(), store.path());
            app.persist_sidebar_state = false;
            let mut manager = SessionManager::new(0);
            for (id, settled) in [("sess-settled", true), ("sess-active", false)] {
                manager
                    .handle_command(
                        "test-client",
                        DaemonCommand::CreateSession {
                            session_id: Some(id.into()),
                            project_root: Some(project.path().to_path_buf()),
                            member_dir: None,
                            workspace_id: None,
                            unassigned_dir: false,
                            backend_kind: AgentBackendKind::Native,
                            backend_selected: false,
                            acp_agent_id: None,
                            profile_id: None,
                        },
                    )
                    .unwrap();
                if settled {
                    manager
                        .handle_command(
                            "test-client",
                            DaemonCommand::SetSettled {
                                session_id: id.into(),
                                settled: true,
                            },
                        )
                        .unwrap();
                }
            }
            let ServerMessage::FullSnapshot {
                sidebar, sessions, ..
            } = manager.full_snapshot()
            else {
                panic!("expected session snapshot");
            };
            assert_eq!(sessions.len(), 2);
            assert!(sessions[0].settled);
            assert!(!sessions[1].settled);

            app.selected_agent = 0;
            app.reconcile_daemon_snapshot(sidebar, sessions);
            assert_eq!(app.selected_agent, 1);
            assert_eq!(
                app.agents[app.selected_agent].daemon_session_id.as_deref(),
                Some("sess-active")
            );
        });
    }

    #[test]
    fn test_send_prompt_without_daemon_session_restores_draft() {
        crate::session::with_temp_session_dir(|sessions| {
            let project = tempfile::tempdir().unwrap();
            let store = tempfile::tempdir().unwrap();
            teshi_engine::initialize_requirement_store(store.path()).unwrap();
            let daemon = LocalDaemonFixture::start(sessions);

            let mut app = test_app_in_dir(project.path(), store.path());
            let client =
                DaemonClient::connect(daemon.manifest.clone(), Some(project.path().to_path_buf()))
                    .unwrap();
            app.attach_and_wait(client);
            assert!(app.is_daemon_mode());

            let mut pending =
                AgentThread::new_with_backend(99, "Pending", AgentBackendKind::Native);
            pending.daemon_session_id = None;
            app.agents.push(pending);
            let idx = app.agents.len() - 1;
            app.selected_agent = idx;

            let sent = app
                .dispatch_user_message_for_agent(idx, "keep this draft".into(), Vec::new(), true)
                .unwrap();
            assert!(!sent);
            assert_eq!(app.agents[idx].status, AiStatus::Idle);
            assert_eq!(app.agents[idx].input.text(), "keep this draft");
            assert!(
                app.status.contains("not ready") || app.status.contains("尚未就绪"),
                "status should explain the failed send: {}",
                app.status
            );
        });
    }

    #[test]
    fn test_daemon_acp_image_prompt_sends_when_ready_and_renders_reply() {
        crate::app::tests::with_acp_store_dir(|acp_dir| {
            crate::session::with_temp_session_dir(|sessions| {
                let script = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../teshi-agent-runtime/tests/fixtures/fake_acp_agent.py");
                let agent = crate::acp_agents::InstalledAgent {
                    id: "fixture-images".into(),
                    name: "Fixture Images".into(),
                    program: if cfg!(windows) { "python" } else { "python3" }.into(),
                    args: vec![script.display().to_string(), "images".into()],
                    env: std::collections::HashMap::new(),
                    env_from: std::collections::HashMap::new(),
                    ..Default::default()
                };
                teshi_acp::profile::upsert(acp_dir, agent).unwrap();

                let project = tempfile::tempdir().unwrap();
                let store = tempfile::tempdir().unwrap();
                teshi_engine::initialize_requirement_store(store.path()).unwrap();
                let daemon = LocalDaemonFixture::start(sessions);

                let mut app = test_app_in_dir(project.path(), store.path());
                let client = DaemonClient::connect(
                    daemon.manifest.clone(),
                    Some(project.path().to_path_buf()),
                )
                .unwrap();
                app.attach_and_wait(client);
                assert!(app.is_daemon_mode());

                app.daemon_switch_backend(0, AgentBackendKind::Acp, Some("fixture-images".into()));
                let deadline = Instant::now() + Duration::from_secs(10);
                while !app
                    .agent()
                    .effective_acp_controls()
                    .is_some_and(|c| c.ready && c.image_prompts)
                    && Instant::now() < deadline
                {
                    app.poll_llm_events();
                    std::thread::sleep(Duration::from_millis(15));
                }
                assert!(
                    app.agent()
                        .effective_acp_controls()
                        .is_some_and(|c| c.ready && c.image_prompts),
                    "daemon ACP session must report ready image support"
                );
                assert_eq!(app.agent().status, AiStatus::Idle);

                image::RgbaImage::from_pixel(2, 2, image::Rgba([9, 9, 9, 255]))
                    .save(app.project.root_dir.join("shot.png"))
                    .unwrap();
                app.active_tab = crate::app::MainTab::Ai;
                app.agent_mut()
                    .input
                    .set_text("what is on @shot.png".to_string());

                let mut terminal = Terminal::new(TestBackend::new(140, 28)).unwrap();
                terminal
                    .draw(|frame| crate::ui::render(frame, &mut app))
                    .unwrap();

                app.handle_action(crate::keymap::Action::AiSendMessage)
                    .unwrap();

                terminal
                    .draw(|frame| crate::ui::render(frame, &mut app))
                    .unwrap();
                let rendered_after_send = buffer_text(&terminal);
                assert!(
                    !rendered_after_send.contains("Connecting to the agent to check image support"),
                    "ready daemon ACP session must not render the connecting-for-image-support error:\n{rendered_after_send}"
                );
                assert!(
                    app.agent().input.is_empty(),
                    "draft must be submitted and cleared, got status: {}",
                    app.status
                );

                let reply_deadline = Instant::now() + Duration::from_secs(10);
                while !(app.agent().status == AiStatus::Idle
                    && app
                        .agent()
                        .messages()
                        .iter()
                        .any(|m| m.content.contains("image/png:")))
                    && Instant::now() < reply_deadline
                {
                    app.poll_llm_events();
                    std::thread::sleep(Duration::from_millis(15));
                }
                terminal
                    .draw(|frame| crate::ui::render(frame, &mut app))
                    .unwrap();
                let rendered_reply = buffer_text(&terminal);
                assert!(
                    rendered_reply.contains("image/png:"),
                    "expected daemon ACP agent reply with image block summary on screen:\n{rendered_reply}"
                );
            });
        });
    }

    #[test]
    fn test_daemon_acp_thought_retains_full_streamed_content_when_unfolded_and_expanded() {
        use crossterm::event::{KeyModifiers, MouseButton, MouseEventKind};

        crate::app::tests::with_acp_store_dir(|acp_dir| {
            crate::session::with_temp_session_dir(|sessions| {
                let script = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../teshi-agent-runtime/tests/fixtures/fake_acp_agent.py");
                let agent = crate::acp_agents::InstalledAgent {
                    id: "fixture-long-thought".into(),
                    name: "Fixture Long Thought".into(),
                    program: if cfg!(windows) { "python" } else { "python3" }.into(),
                    args: vec![script.display().to_string(), "long_thought".into()],
                    env: std::collections::HashMap::new(),
                    env_from: std::collections::HashMap::new(),
                    ..Default::default()
                };
                teshi_acp::profile::upsert(acp_dir, agent).unwrap();

                let project = tempfile::tempdir().unwrap();
                let store = tempfile::tempdir().unwrap();
                teshi_engine::initialize_requirement_store(store.path()).unwrap();
                let daemon = LocalDaemonFixture::start(sessions);

                let mut app = test_app_in_dir(project.path(), store.path());
                let client = DaemonClient::connect(
                    daemon.manifest.clone(),
                    Some(project.path().to_path_buf()),
                )
                .unwrap();
                app.attach_and_wait(client);
                assert!(app.is_daemon_mode());

                app.daemon_switch_backend(
                    0,
                    AgentBackendKind::Acp,
                    Some("fixture-long-thought".into()),
                );
                let deadline = Instant::now() + Duration::from_secs(10);
                while !app
                    .agent()
                    .effective_acp_controls()
                    .is_some_and(|c| c.ready)
                    && Instant::now() < deadline
                {
                    app.poll_llm_events();
                    std::thread::sleep(Duration::from_millis(15));
                }
                assert!(
                    app.agent()
                        .effective_acp_controls()
                        .is_some_and(|c| c.ready),
                    "daemon ACP session must report ready"
                );

                app.active_tab = crate::app::MainTab::Ai;
                app.agent_mut().input.set_text("check project".to_string());
                app.handle_action(crate::keymap::Action::AiSendMessage)
                    .unwrap();

                let reply_deadline = Instant::now() + Duration::from_secs(10);
                while !(app.agent().status == AiStatus::Idle
                    && app
                        .agent()
                        .messages()
                        .iter()
                        .any(|m| m.content.contains("Inspection finished")))
                    && Instant::now() < reply_deadline
                {
                    app.poll_llm_events();
                    std::thread::sleep(Duration::from_millis(15));
                }

                // Verify the daemon's persisted session log (`sessions/*.json`) recorded the full reasoning.
                let persisted_logs: String = std::fs::read_dir(sessions)
                    .unwrap()
                    .filter_map(Result::ok)
                    .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
                    .map(|entry| std::fs::read_to_string(entry.path()).unwrap_or_default())
                    .collect();
                assert!(
                    persisted_logs.contains("THIRD_THOUGHT_LINE: full reasoning content"),
                    "daemon session log must contain full reasoning:\n{persisted_logs}"
                );

                let mut terminal = Terminal::new(TestBackend::new(120, 32)).unwrap();
                terminal
                    .draw(|frame| crate::ui::render(frame, &mut app))
                    .unwrap();
                let folded = buffer_text(&terminal);
                assert!(
                    folded.contains("Inspection finished") && !folded.contains("Inspecting"),
                    "turn should start folded:\n{folded}"
                );

                // Unfold the completed turn by clicking its toggle row.
                let turn_rect = app
                    .clickable_regions
                    .iter()
                    .find_map(|region| match region {
                        crate::app::ClickableRegion::ActionButton {
                            rect,
                            action: crate::keymap::Action::AiToggleTurn(_),
                            ..
                        } => Some(*rect),
                        _ => None,
                    })
                    .expect("folded turn must register AiToggleTurn hitbox");
                app.handle_mouse_event(
                    MouseEventKind::Down(MouseButton::Left),
                    turn_rect.x + 2,
                    turn_rect.y,
                    KeyModifiers::NONE,
                )
                .unwrap();

                terminal
                    .draw(|frame| crate::ui::render(frame, &mut app))
                    .unwrap();
                let unfolded_turn = buffer_text(&terminal);
                assert!(
                    unfolded_turn.contains("Inspecting"),
                    "unfolded turn must show the thought row:\n{unfolded_turn}"
                );

                // Click the thought row to expand full reasoning content.
                let thought_rect = app
                    .clickable_regions
                    .iter()
                    .find_map(|region| match region {
                        crate::app::ClickableRegion::ActionButton {
                            rect,
                            action: crate::keymap::Action::AiToggleThought(_),
                            ..
                        } => Some(*rect),
                        _ => None,
                    })
                    .expect("thought row must register AiToggleThought hitbox");
                assert!(
                    thought_rect.width > 14,
                    "thought toggle hitbox must cover the preview text, got {thought_rect:?}"
                );
                let click_x = (thought_rect.x + 16).min(thought_rect.right().saturating_sub(1));
                app.handle_mouse_event(
                    MouseEventKind::Down(MouseButton::Left),
                    click_x,
                    thought_rect.y,
                    KeyModifiers::NONE,
                )
                .unwrap();

                terminal
                    .draw(|frame| crate::ui::render(frame, &mut app))
                    .unwrap();
                let expanded_thought = buffer_text(&terminal);
                assert!(
                    expanded_thought.contains("SECOND_THOUGHT_LINE")
                        && expanded_thought.contains("THIRD_THOUGHT_LINE"),
                    "expanded thought must display full streamed reasoning instead of only the first chunk:\n{expanded_thought}"
                );
            });
        });
    }

    #[test]
    fn test_send_immediately_daemon_mode_interrupts_and_fast_tracks_queue() {
        crate::app::tests::with_acp_store_dir(|acp_dir| {
            crate::session::with_temp_session_dir(|sessions| {
                let script = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../teshi-agent-runtime/tests/fixtures/fake_acp_agent.py");
                let agent = crate::acp_agents::InstalledAgent {
                    id: "fixture-cancel-slow-ack".into(),
                    name: "Fixture Cancel Slow Ack".into(),
                    program: if cfg!(windows) { "python" } else { "python3" }.into(),
                    args: vec![script.display().to_string(), "cancel_slow_ack".into()],
                    env: std::collections::HashMap::new(),
                    env_from: std::collections::HashMap::new(),
                    ..Default::default()
                };
                teshi_acp::profile::upsert(acp_dir, agent).unwrap();

                let project = tempfile::tempdir().unwrap();
                let store = tempfile::tempdir().unwrap();
                teshi_engine::initialize_requirement_store(store.path()).unwrap();
                let daemon = LocalDaemonFixture::start(sessions);

                let mut app = test_app_in_dir(project.path(), store.path());
                let client = DaemonClient::connect(
                    daemon.manifest.clone(),
                    Some(project.path().to_path_buf()),
                )
                .unwrap();
                app.attach_and_wait(client);
                assert!(app.is_daemon_mode());

                app.daemon_switch_backend(
                    0,
                    AgentBackendKind::Acp,
                    Some("fixture-cancel-slow-ack".into()),
                );
                let ready_deadline = Instant::now() + Duration::from_secs(10);
                while !app
                    .agent()
                    .effective_acp_controls()
                    .is_some_and(|c| c.ready)
                    && Instant::now() < ready_deadline
                {
                    app.poll_llm_events();
                    std::thread::sleep(Duration::from_millis(15));
                }
                assert!(
                    app.agent()
                        .effective_acp_controls()
                        .is_some_and(|c| c.ready),
                    "daemon ACP session must connect before sending"
                );

                // Start long-running turn 1.
                app.active_tab = crate::app::MainTab::Ai;
                app.agent_mut()
                    .input
                    .set_text("initial long run".to_string());
                app.handle_action(crate::keymap::Action::AiSendMessage)
                    .unwrap();
                let stream_deadline = Instant::now() + Duration::from_secs(10);
                while !app.agent().partial_response().contains("working")
                    && Instant::now() < stream_deadline
                {
                    app.poll_llm_events();
                    std::thread::sleep(Duration::from_millis(15));
                }
                assert!(app.agent().partial_response().contains("working"));

                // Queue one follow-up with normal Enter.
                app.agent_mut()
                    .input
                    .set_text("later queued item".to_string());
                app.handle_action(crate::keymap::Action::AiSendMessage)
                    .unwrap();
                assert_eq!(app.agent().chat.queue.len(), 1);

                // Trigger SendImmediately with a new prompt: must interrupt turn 1 and jump ahead of queue.
                app.agent_mut()
                    .input
                    .set_text("immediate override".to_string());
                app.handle_action(crate::keymap::Action::AiSendImmediately)
                    .unwrap();
                assert!(!app.agent().chat.queue_ready);

                let done_deadline = Instant::now() + Duration::from_secs(15);
                while !(app.agent().status == AiStatus::Idle && app.agent().chat.queue.is_empty())
                    && Instant::now() < done_deadline
                {
                    app.poll_llm_events();
                    std::thread::sleep(Duration::from_millis(20));
                }
                assert_eq!(app.agent().status, AiStatus::Idle);
                let contents: Vec<&str> = app
                    .agent()
                    .messages()
                    .iter()
                    .map(|m| m.content.as_str())
                    .collect();
                let override_idx = contents
                    .iter()
                    .position(|c| c.contains("immediate override"))
                    .unwrap_or_else(|| panic!("missing immediate override message: {contents:?}"));
                let queued_idx = contents
                    .iter()
                    .position(|c| c.contains("later queued item"))
                    .unwrap_or_else(|| panic!("missing queued item message: {contents:?}"));
                assert!(
                    override_idx < queued_idx,
                    "immediate override must precede queued follow-up: {contents:?}"
                );

                // Empty composer + SendImmediately must fast-track the front queued prompt.
                app.agent_mut()
                    .input
                    .set_text("second long run".to_string());
                app.handle_action(crate::keymap::Action::AiSendMessage)
                    .unwrap();
                let wait_two = Instant::now() + Duration::from_secs(10);
                while app.agent().status != AiStatus::Idle && Instant::now() < wait_two {
                    app.poll_llm_events();
                    std::thread::sleep(Duration::from_millis(15));
                }
                // Queue a follow-up while idle-paused? Queue directly on daemon and fast-track.
                app.daemon_queue_prompt(0, "fast tracked item".to_string(), false);
                let q_deadline = Instant::now() + Duration::from_secs(5);
                while app.agent().chat.queue.front().map(String::as_str)
                    != Some("fast tracked item")
                    && Instant::now() < q_deadline
                {
                    app.poll_llm_events();
                    std::thread::sleep(Duration::from_millis(15));
                }
                assert_eq!(
                    app.agent().chat.queue.front().map(String::as_str),
                    Some("fast tracked item")
                );
                app.agent_mut().input.set_text(String::new());
                app.handle_action(crate::keymap::Action::AiSendImmediately)
                    .unwrap();
                let ft_deadline = Instant::now() + Duration::from_secs(10);
                while !(app.agent().status == AiStatus::Idle
                    && app.agent().chat.queue.is_empty()
                    && app
                        .agent()
                        .messages()
                        .iter()
                        .any(|m| m.content.contains("fast tracked item")))
                    && Instant::now() < ft_deadline
                {
                    app.poll_llm_events();
                    std::thread::sleep(Duration::from_millis(20));
                }
                assert!(
                    app.agent()
                        .messages()
                        .iter()
                        .any(|m| m.content.contains("fast tracked item")),
                    "empty composer SendImmediately must fast-track the front queued prompt"
                );
            });
        });
    }

    #[test]
    fn test_osc777_notifications_fire_on_live_events_and_skip_replays() {
        let project = tempfile::tempdir().unwrap();
        let other_project = tempfile::tempdir().unwrap();
        let store = tempfile::tempdir().unwrap();
        teshi_engine::initialize_requirement_store(store.path()).unwrap();
        let mut app = test_app_in_dir(project.path(), store.path());
        app.persist_sidebar_state = false;

        let mut agent =
            AgentThread::new_with_backend(0, "Notification Test", AgentBackendKind::Native);
        agent.daemon_session_id = Some("s-osc777".into());
        app.agents = vec![agent];

        // Replayed events must never emit OSC 777 notifications.
        let (_, replayed) = crate::terminal_notify::with_captured_notifications(|| {
            app.handle_daemon_notification(ClientNotification::Replayed {
                current_seq: 3,
                events: vec![
                    SequencedEvent {
                        seq: 1,
                        event: DaemonEvent::TurnCompleted {
                            session_id: "s-osc777".into(),
                            model: "gpt-5".into(),
                            input_tokens: None,
                            output_tokens: None,
                            finish_reason: Some("stop".into()),
                            detail: None,
                            completed_answer_index: Some(0),
                            last_activity_ms: 1000,
                        },
                    },
                    SequencedEvent {
                        seq: 2,
                        event: DaemonEvent::TurnFailed {
                            session_id: "s-osc777".into(),
                            error: "stale failure".into(),
                        },
                    },
                    SequencedEvent {
                        seq: 3,
                        event: DaemonEvent::PermissionRequested {
                            session_id: "s-osc777".into(),
                            permission: teshi_agent_daemon::PendingPermissionView {
                                summary: String::new(),
                                request_id: 1,
                                options: vec![teshi_agent::backend::PermissionChoice {
                                    id: "allow".into(),
                                    label: Some("Allow".into()),
                                    kind: Some("allow_once".into()),
                                }],
                            },
                        },
                    },
                ],
            });
        });
        assert!(
            replayed.is_empty(),
            "replayed events must not emit OSC 777 notifications: {replayed:?}"
        );

        // Live events emit notifications except for cancelled turns or unrelated projects.
        let (_, live) = crate::terminal_notify::with_captured_notifications(|| {
            app.handle_daemon_notification(ClientNotification::Event(SequencedEvent {
                seq: 4,
                event: DaemonEvent::TurnCompleted {
                    session_id: "s-osc777".into(),
                    model: "gpt-5".into(),
                    input_tokens: None,
                    output_tokens: None,
                    finish_reason: Some("cancelled".into()),
                    detail: None,
                    completed_answer_index: None,
                    last_activity_ms: 1100,
                },
            }));
            app.handle_daemon_notification(ClientNotification::Event(SequencedEvent {
                seq: 5,
                event: DaemonEvent::TurnCompleted {
                    session_id: "s-osc777".into(),
                    model: "gpt-5".into(),
                    input_tokens: None,
                    output_tokens: None,
                    finish_reason: Some("stop".into()),
                    detail: None,
                    completed_answer_index: Some(1),
                    last_activity_ms: 1200,
                },
            }));
            app.handle_daemon_notification(ClientNotification::Event(SequencedEvent {
                seq: 6,
                event: DaemonEvent::TurnFailed {
                    session_id: "s-osc777".into(),
                    error: "network reset".into(),
                },
            }));
            app.handle_daemon_notification(ClientNotification::Event(SequencedEvent {
                seq: 7,
                event: DaemonEvent::PermissionRequested {
                    session_id: "s-osc777".into(),
                    permission: teshi_agent_daemon::PendingPermissionView {
                        summary: String::new(),
                        request_id: 2,
                        options: vec![teshi_agent::backend::PermissionChoice {
                            id: "allow".into(),
                            label: Some("Allow once".into()),
                            kind: Some("allow_once".into()),
                        }],
                    },
                },
            }));
            app.handle_daemon_notification(ClientNotification::Event(SequencedEvent {
                seq: 8,
                event: DaemonEvent::FileChangeRequested {
                    session_id: "s-osc777".into(),
                    change: teshi_agent_daemon::PendingFileChangeView {
                        call_id: "call-other".into(),
                        project_root: other_project.path().to_path_buf(),
                        file_path: "features/other.feature".into(),
                        absolute_path: other_project.path().join("features/other.feature"),
                        description: "Unrelated".into(),
                        is_new_file: false,
                        old_content: String::new(),
                        new_content: String::new(),
                    },
                },
            }));
            app.handle_daemon_notification(ClientNotification::Event(SequencedEvent {
                seq: 9,
                event: DaemonEvent::FileChangeRequested {
                    session_id: "s-osc777".into(),
                    change: teshi_agent_daemon::PendingFileChangeView {
                        call_id: "call-match".into(),
                        project_root: project.path().to_path_buf(),
                        file_path: "features/login.feature".into(),
                        absolute_path: project.path().join("features/login.feature"),
                        description: "Update login".into(),
                        is_new_file: false,
                        old_content: String::new(),
                        new_content: String::new(),
                    },
                },
            }));
        });

        assert_eq!(
            live,
            vec![
                (
                    "Teshi - Task completed".to_string(),
                    "Notification Test (gpt-5)".to_string(),
                ),
                (
                    "Teshi - Task failed".to_string(),
                    "Notification Test: network reset".to_string(),
                ),
                (
                    "Teshi - Approval required".to_string(),
                    "Notification Test: Allow once".to_string(),
                ),
                (
                    "Teshi - Approval required".to_string(),
                    "Notification Test: features/login.feature - Update login".to_string(),
                ),
            ]
        );
    }
}
