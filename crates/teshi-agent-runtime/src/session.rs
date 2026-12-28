//! Persistent AI chat sessions and sidebar workspace state.
//!
//! Shared by both the persistent user-level agent daemon and TUI frontends.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use teshi_agent::approval::ApprovalMode;

use crate::{AiChatMessage, AiRole};

const SESSION_DIR_ENV: &str = "TESHI_SESSION_DIR";

#[cfg(any(test, feature = "test-fixtures"))]
std::thread_local! {
    static TEST_SESSION_DIR_OVERRIDE: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

/// Whether a session directory override is active.
///
/// Production honors `TESHI_SESSION_DIR`. Unit tests only count the
/// thread-local session directory: a process-wide env value is racy under
/// `cargo test` and can point at the developer's live conversations.
pub fn has_session_dir_override() -> bool {
    #[cfg(any(test, feature = "test-fixtures"))]
    {
        if TEST_SESSION_DIR_OVERRIDE.with(|slot| slot.borrow().is_some()) {
            return true;
        }
        // When `test-fixtures` is enabled for integration tests or dev builds,
        // still allow explicit `TESHI_SESSION_DIR` when no thread-local is set,
        // except inside this crate's own unit tests.
        #[cfg(test)]
        {
            false
        }
        #[cfg(not(test))]
        {
            std::env::var_os(SESSION_DIR_ENV).is_some_and(|val| !val.is_empty())
        }
    }
    #[cfg(not(any(test, feature = "test-fixtures")))]
    {
        std::env::var_os(SESSION_DIR_ENV).is_some_and(|val| !val.is_empty())
    }
}

/// Whether a thread-local test override is active for the current thread.
#[cfg(any(test, feature = "test-fixtures"))]
pub fn has_thread_local_session_dir_override() -> bool {
    TEST_SESSION_DIR_OVERRIDE.with(|slot| slot.borrow().is_some())
}

/// Run `f` with a thread-local session storage directory override.
#[cfg(any(test, feature = "test-fixtures"))]
pub fn with_session_dir_override<R>(dir: PathBuf, f: impl FnOnce(&Path) -> R) -> R {
    struct Restore(Option<PathBuf>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let previous = self.0.take();
            TEST_SESSION_DIR_OVERRIDE.with(|slot| {
                *slot.borrow_mut() = previous;
            });
        }
    }
    let previous = TEST_SESSION_DIR_OVERRIDE.with(|slot| slot.borrow_mut().replace(dir.clone()));
    let _restore = Restore(previous);
    f(&dir)
}

/// The most recent normally-completed turn of a conversation, persisted so the
/// unread "✓" badge survives restarting the TUI.
///
/// Only the latest completion is tracked: older ones are superseded, and once
/// `seen` is set a completion never resurrects on reopen.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PersistedCompletion {
    /// Index of the assistant answer that finished the turn.
    pub answer_index: usize,
    /// Unix epoch milliseconds when the turn completed normally. Used to order
    /// priority jumps after a restart, so no in-process clock is persisted.
    pub completed_at_ms: u64,
    /// Whether the user has already seen the completion (focused, jumped to, or
    /// started a new turn). Read completions stay read across restarts.
    pub seen: bool,
}

/// A saved AI chat session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    pub created_at: String,
    pub updated_at: String,
    pub model_label: Option<String>,
    pub message_count: usize,
    pub messages: Vec<AiChatMessage>,
    /// Project owning this conversation; absent in legacy sessions.
    #[serde(default)]
    pub project_root: Option<PathBuf>,
    /// Backend selection only; credentials and transient ACP settings are excluded.
    #[serde(default)]
    pub backend_kind: Option<teshi_agent::backend::AgentBackendKind>,
    /// Installed ACP agent ID used for this conversation.
    #[serde(default)]
    pub acp_agent_id: Option<String>,
    /// Remote ACP `sessionId` for `session/resume` or `session/load`.
    ///
    /// Distinct from Teshi's local [`Session::id`] file name. Absent in legacy
    /// checkpoints and native conversations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp_session_id: Option<String>,
    /// Last confirmed ACP model value for this conversation, restored on reconnect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp_model: Option<serde_json::Value>,
    /// Conversation approval mode for daemon-managed ACP sessions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp_approval: Option<ApprovalMode>,
    /// Workspace directory the conversation ran in; absent when it ran
    /// in the project root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member_dir: Option<PathBuf>,
    /// Workspace that owned the conversation; absent in legacy sessions and
    /// when the directory was not registered. A deleted workspace still leaves
    /// this id on disk so the session can fall back to Unspecified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    /// Unsent drafts survive restart, but are never automatically sent on restore.
    #[serde(default)]
    pub pending_messages: std::collections::VecDeque<String>,
    /// Assistant answers that completed a normal turn.
    ///
    /// Sessions written before this list existed stored one `completed_answer`
    /// (an index or `null`); accepting that shape keeps their green bar alive
    /// when an old conversation is loaded.
    #[serde(
        default,
        alias = "completed_answer",
        deserialize_with = "completed_answers_compat"
    )]
    pub completed_answers: Vec<usize>,
    /// Latest normal turn completion and its read state, so the unread "✓"
    /// badge survives a restart. Absent in legacy sessions and in sessions
    /// whose latest completion was already read before this existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_completion: Option<PersistedCompletion>,
    /// Unsent composer draft text. Restored into the input box on reopen and
    /// never sent automatically; kept out of the transcript and queue.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub draft: String,
    /// Title produced by the automatic naming call after a finished turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated_title: Option<String>,
    /// Title published by the external ACP agent; outranks the generated one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_title: Option<String>,
    /// Title set by the user with `/rename`; outranks every automatic source
    /// and pauses further automatic refreshes while set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_title: Option<String>,
    /// Whether the user marked this conversation as Settled (archived in the sidebar).
    #[serde(default)]
    pub settled: bool,
    /// Whether this conversation is unassigned (no directory/project; shared across workspaces).
    #[serde(default)]
    pub unassigned_dir: bool,
}

fn completed_answers_compat<'de, D>(deserializer: D) -> Result<Vec<usize>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Shape {
        One(Option<usize>),
        Many(Vec<usize>),
    }
    Ok(match Shape::deserialize(deserializer)? {
        Shape::One(index) => index.into_iter().collect(),
        Shape::Many(indices) => indices,
    })
}

impl Session {
    /// Human-readable title.
    ///
    /// A manual rename wins, then the agent's own title, then the generated
    /// one. Sessions without any stored title keep the historical behavior:
    /// the first user line, or a short session id.
    pub fn display_title(&self) -> String {
        if let Some(title) = self
            .custom_title
            .as_deref()
            .or(self.agent_title.as_deref())
            .or(self.generated_title.as_deref())
            .map(str::trim)
            .filter(|title| !title.is_empty())
        {
            return title.to_string();
        }
        let first = self
            .messages
            .iter()
            .find(|message| message.role == AiRole::User)
            .map(|message| message.content.as_str())
            .unwrap_or("");
        let line = first.lines().next().unwrap_or("").trim();
        if line.is_empty() {
            let short: String = self.id.chars().take(8).collect();
            format!("Session {short}")
        } else {
            line.chars().take(48).collect()
        }
    }

    /// On-disk size of this session, without loading its messages.
    pub fn file_size(&self) -> Option<u64> {
        std::fs::metadata(Self::storage_dir().join(format!("{}.json", self.id)))
            .ok()
            .map(|metadata| metadata.len())
    }

    /// Directory where session JSON files are stored.
    pub fn storage_dir() -> PathBuf {
        #[cfg(any(test, feature = "test-fixtures"))]
        if let Some(dir) = TEST_SESSION_DIR_OVERRIDE.with(|slot| slot.borrow().clone()) {
            return dir;
        }
        if let Ok(override_dir) = std::env::var(SESSION_DIR_ENV) {
            let trimmed = override_dir.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("teshi")
            .join("sessions")
    }

    /// Create a new session from messages, generating a unique ID.
    pub fn from_messages(messages: Vec<AiChatMessage>, model_label: Option<String>) -> Self {
        let now = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let id = format!("{:x}", now.as_nanos());
        let ts = now.as_millis().to_string();
        let message_count = messages.len();
        Self {
            id,
            created_at: ts.clone(),
            updated_at: ts,
            model_label,
            message_count,
            messages,
            project_root: None,
            backend_kind: None,
            acp_agent_id: None,
            acp_session_id: None,
            acp_model: None,
            acp_approval: None,
            member_dir: None,
            workspace_id: None,
            pending_messages: Default::default(),
            completed_answers: Vec::new(),
            last_completion: None,
            draft: String::new(),
            generated_title: None,
            agent_title: None,
            custom_title: None,
            settled: false,
            unassigned_dir: false,
        }
    }

    /// Atomically persist this session into `dir/<id>.json`.
    ///
    /// # Errors
    /// Returns serialization or filesystem write errors.
    pub fn save_to(&self, dir: &Path) -> anyhow::Result<()> {
        teshi_engine::write_atomic(&dir.join(format!("{}.json", self.id)), self)
    }

    /// Atomically persist this session into [`Self::storage_dir`].
    ///
    /// # Errors
    /// Returns serialization or filesystem write errors.
    pub fn save(&self) -> anyhow::Result<()> {
        self.save_to(&Self::storage_dir())
    }

    /// Load a session from a JSON file path.
    ///
    /// # Errors
    /// Returns file-read or JSON deserialization errors.
    pub fn load_from_file(path: &PathBuf) -> Result<Self, Box<dyn std::error::Error>> {
        let json = std::fs::read_to_string(path)?;
        let session: Session = serde_json::from_str(&json)?;
        Ok(session)
    }

    /// Load all sessions from the storage directory, sorted newest-first.
    pub fn load_all() -> Vec<Self> {
        let dir = Self::storage_dir();
        if !dir.exists() {
            return Vec::new();
        }
        let mut sessions: Vec<Self> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("json")
                    && let Ok(session) = Self::load_from_file(&path)
                {
                    sessions.push(session);
                }
            }
        }
        sessions.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        sessions
    }

    /// Load a session by ID from the storage directory.
    pub fn load_by_id(id: &str) -> Option<Self> {
        let path = Self::storage_dir().join(format!("{id}.json"));
        Self::load_from_file(&path).ok()
    }

    /// Delete a session by its ID.
    ///
    /// # Errors
    /// Returns filesystem deletion errors if the file exists and cannot be removed.
    pub fn delete(id: &str) -> Result<(), Box<dyn std::error::Error>> {
        let path = Self::storage_dir().join(format!("{id}.json"));
        if path.exists() {
            std::fs::remove_file(&path)?;
        }
        Ok(())
    }
}

/// Uncommitted ACP conversation tab (zero local messages) persisted inside
/// [`SidebarWorkspaceState`] so its remote `acp_session_id` survives restart
/// without creating an empty `Session` file in `sessions/*.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PendingAcpWorkspaceTab {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp_agent_id: Option<String>,
    pub acp_session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp_model: Option<serde_json::Value>,
    /// Conversation approval mode for daemon-managed ACP tabs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp_approval: Option<ApprovalMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member_dir: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_title: Option<String>,
    #[serde(default)]
    pub settled: bool,
    #[serde(default)]
    pub unassigned_dir: bool,
}

/// Globally shared AI sidebar state persisted across all workspaces and projects.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct GlobalSidebarState {
    #[serde(default)]
    pub open_session_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_acp_tabs: Vec<PendingAcpWorkspaceTab>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_pending_acp_index: Option<usize>,
    #[serde(default)]
    pub sidebar_collapsed: bool,
    #[serde(default)]
    pub settled_expanded: bool,
    /// Workspace-group keys collapsed in the AI sidebar.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collapsed_groups: Vec<String>,
}

impl GlobalSidebarState {
    fn file_path() -> PathBuf {
        Session::storage_dir()
            .join("workspaces")
            .join("global-sidebar.json")
    }

    /// Load globally shared sidebar conversations and flags, if present.
    pub fn load() -> Option<Self> {
        Self::load_checked().ok().flatten()
    }

    /// Load the sidebar index, distinguishing a missing file from an unreadable index.
    ///
    /// # Errors
    /// Returns an error if the index exists but cannot be read or decoded.
    pub fn load_checked() -> anyhow::Result<Option<Self>> {
        use anyhow::Context as _;

        let path = Self::file_path();
        let json = match std::fs::read_to_string(&path) {
            Ok(json) => json,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err).with_context(|| format!("read {}", path.display())),
        };
        let state =
            serde_json::from_str(&json).with_context(|| format!("decode {}", path.display()))?;
        Ok(Some(state))
    }

    /// Atomically persist globally shared sidebar conversations and flags.
    ///
    /// # Errors
    /// Returns serialization or filesystem write errors.
    pub fn save(&self) -> anyhow::Result<()> {
        teshi_engine::write_atomic(&Self::file_path(), self)
    }
}

/// Legacy global unassigned AI conversations persisted prior to [`GlobalSidebarState`].
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SidebarUnassignedState {
    #[serde(default)]
    pub open_session_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_acp_tabs: Vec<PendingAcpWorkspaceTab>,
}

impl SidebarUnassignedState {
    fn file_path() -> PathBuf {
        Session::storage_dir()
            .join("workspaces")
            .join("unassigned.json")
    }

    /// Load legacy globally shared unassigned sidebar conversations, if present.
    pub fn load() -> Option<Self> {
        let json = std::fs::read_to_string(Self::file_path()).ok()?;
        serde_json::from_str(&json).ok()
    }
}

/// Per-project persisted AI sidebar workspace state (open cards, active card, drawer flags).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SidebarWorkspaceState {
    #[serde(default)]
    pub open_session_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_acp_tabs: Vec<PendingAcpWorkspaceTab>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_pending_acp_index: Option<usize>,
    #[serde(default)]
    pub sidebar_collapsed: bool,
    #[serde(default)]
    pub settled_expanded: bool,
    #[serde(default)]
    pub explore_details_collapsed: bool,
    /// Explore Features column collapsed for this project.
    #[serde(default)]
    pub explore_features_collapsed: bool,
    /// Requirements tree collapsed for this project.
    #[serde(default)]
    pub requirements_tree_collapsed: bool,
    /// Test Points FE requirement sidebar collapsed for this project.
    #[serde(default)]
    pub test_points_fe_collapsed: bool,
    /// MindMap tree collapsed for this project.
    #[serde(default)]
    pub mindmap_tree_collapsed: bool,
}

impl SidebarWorkspaceState {
    /// Resolve the shared workspace sidebar file path if `workspace_id` is valid.
    pub fn workspace_file(workspace_id: &str) -> Option<PathBuf> {
        if !teshi_engine::workspace::is_safe_workspace_id(workspace_id) {
            return None;
        }
        Some(
            Session::storage_dir()
                .join("workspaces")
                .join(format!("ws-{workspace_id}.json")),
        )
    }

    fn project_file(project_root: &Path) -> PathBuf {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        let identity = teshi_engine::ProjectIdentity::new(project_root)
            .unwrap_or_else(|_| teshi_engine::ProjectIdentity::from_root(project_root));
        let mut hasher = DefaultHasher::new();
        identity.root().hash(&mut hasher);
        Session::storage_dir()
            .join("workspaces")
            .join(format!("{:016x}.json", hasher.finish()))
    }

    fn preferred_file(project_root: &Path) -> PathBuf {
        teshi_engine::workspace::context(project_root)
            .and_then(|ctx| Self::workspace_file(&ctx.workspace_id))
            .unwrap_or_else(|| Self::project_file(project_root))
    }

    /// Load persisted sidebar workspace state for `project_root`, if present and readable.
    ///
    /// Members of one workspace share `ws-<id>.json`. Unregistered directories
    /// keep the historical per-project hash file. A newly registered workspace
    /// still reads that hash file until the first save writes the shared path.
    pub fn load_for_project(project_root: &Path) -> Option<Self> {
        let preferred = Self::preferred_file(project_root);
        if let Ok(json) = std::fs::read_to_string(&preferred) {
            return serde_json::from_str(&json).ok();
        }
        let legacy = Self::project_file(project_root);
        if legacy != preferred {
            let json = std::fs::read_to_string(legacy).ok()?;
            return serde_json::from_str(&json).ok();
        }
        None
    }

    /// Atomically persist sidebar workspace state for `project_root`.
    ///
    /// # Errors
    /// Returns serialization or filesystem write errors.
    pub fn save_for_project(project_root: &Path, state: &Self) -> anyhow::Result<()> {
        teshi_engine::write_atomic(&Self::preferred_file(project_root), state)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use tempfile::tempdir;

    fn with_temp_session_dir<R>(f: impl FnOnce(&std::path::Path) -> R) -> R {
        let temp = tempdir().unwrap();
        super::with_session_dir_override(temp.path().to_path_buf(), f)
    }

    #[test]
    fn global_sidebar_state_round_trips_across_projects() {
        with_temp_session_dir(|_| {
            assert!(super::GlobalSidebarState::load().is_none());
            let state = super::GlobalSidebarState {
                open_session_ids: vec!["alpha-1".into(), "beta-1".into(), "unassigned-1".into()],
                active_session_id: Some("beta-1".into()),
                pending_acp_tabs: vec![super::PendingAcpWorkspaceTab {
                    acp_agent_id: Some("antigravity-acp".into()),
                    acp_session_id: "remote-1".into(),
                    acp_model: None,
                    acp_approval: None,
                    member_dir: Some(PathBuf::from("/tmp/alpha")),
                    agent_title: Some("Draft".into()),
                    custom_title: None,
                    settled: false,
                    unassigned_dir: false,
                }],
                active_pending_acp_index: None,
                sidebar_collapsed: true,
                settled_expanded: true,
                collapsed_groups: vec!["ws:beta".into()],
            };
            state.save().unwrap();
            assert_eq!(super::GlobalSidebarState::load(), Some(state));
        });
    }

    #[test]
    fn sidebar_workspace_state_round_trips_per_project() {
        with_temp_session_dir(|_| {
            let proj_a = tempdir().unwrap();
            let proj_b = tempdir().unwrap();
            assert!(super::SidebarWorkspaceState::load_for_project(proj_a.path()).is_none());

            let state_a = super::SidebarWorkspaceState {
                open_session_ids: vec!["s1".into(), "s2".into()],
                active_session_id: Some("s2".into()),
                pending_acp_tabs: vec![super::PendingAcpWorkspaceTab {
                    acp_agent_id: Some("antigravity-acp".into()),
                    acp_session_id: "remote-1".into(),
                    acp_model: None,
                    acp_approval: None,
                    member_dir: None,
                    agent_title: Some("Draft".into()),
                    custom_title: None,
                    settled: false,
                    unassigned_dir: false,
                }],
                active_pending_acp_index: Some(0),
                sidebar_collapsed: false,
                settled_expanded: true,
                explore_details_collapsed: true,
                explore_features_collapsed: true,
                requirements_tree_collapsed: true,
                test_points_fe_collapsed: true,
                mindmap_tree_collapsed: true,
            };
            super::SidebarWorkspaceState::save_for_project(proj_a.path(), &state_a).unwrap();

            assert_eq!(
                super::SidebarWorkspaceState::load_for_project(proj_a.path()),
                Some(state_a)
            );
            assert!(super::SidebarWorkspaceState::load_for_project(proj_b.path()).is_none());

            let legacy: super::SidebarWorkspaceState = serde_json::from_value(serde_json::json!({
                "open_session_ids": ["s1"],
                "active_session_id": "s1",
                "sidebar_collapsed": true
            }))
            .unwrap();
            assert!(legacy.pending_acp_tabs.is_empty());
            assert_eq!(legacy.active_pending_acp_index, None);
        });
    }

    #[test]
    fn display_title_prefers_custom_then_agent_then_generated() {
        let mut session: super::Session = serde_json::from_value(serde_json::json!({
            "id": "titled", "created_at": "1", "updated_at": "1", "model_label": null,
            "message_count": 1, "messages": [{
                "role": "User", "content": "first question", "tool_calls": null,
                "tool_call_id": null, "reasoning_content": null, "source": null
            }]
        }))
        .unwrap();
        assert_eq!(session.display_title(), "first question");

        session.generated_title = Some("Generated".into());
        assert_eq!(session.display_title(), "Generated");

        session.agent_title = Some("Agent title".into());
        assert_eq!(session.display_title(), "Agent title");

        session.custom_title = Some("Manual".into());
        assert_eq!(session.display_title(), "Manual");

        session.custom_title = None;
        assert_eq!(session.display_title(), "Agent title");
        session.agent_title = None;
        assert_eq!(session.display_title(), "Generated");
    }

    #[test]
    fn legacy_sessions_without_titles_still_load() {
        let session: super::Session = serde_json::from_value(serde_json::json!({
            "id": "old", "created_at": "1", "updated_at": "1", "model_label": null,
            "message_count": 0, "messages": []
        }))
        .unwrap();
        assert!(session.generated_title.is_none());
        assert!(session.agent_title.is_none());
        assert!(session.custom_title.is_none());
    }

    #[test]
    fn legacy_sessions_without_metadata_remain_readable() {
        let session: super::Session = serde_json::from_value(serde_json::json!({
            "id": "old", "created_at": "1", "updated_at": "1", "model_label": null,
            "message_count": 0, "messages": []
        }))
        .unwrap();
        assert!(session.project_root.is_none());
        assert!(session.backend_kind.is_none());
        assert!(session.acp_agent_id.is_none());
        assert!(session.acp_session_id.is_none());
        assert!(session.workspace_id.is_none());
    }

    #[test]
    fn single_answer_marker_from_older_sessions_still_loads() {
        let session: super::Session = serde_json::from_value(serde_json::json!({
            "id": "old", "created_at": "1", "updated_at": "1", "model_label": null,
            "message_count": 0, "messages": [], "completed_answer": 16
        }))
        .unwrap();
        assert_eq!(session.completed_answers, vec![16]);

        let idle: super::Session = serde_json::from_value(serde_json::json!({
            "id": "old", "created_at": "1", "updated_at": "1", "model_label": null,
            "message_count": 0, "messages": [], "completed_answer": null
        }))
        .unwrap();
        assert!(idle.completed_answers.is_empty());
    }

    #[test]
    fn sessions_without_completion_or_draft_state_load_with_defaults() {
        let session: super::Session = serde_json::from_value(serde_json::json!({
            "id": "old", "created_at": "1", "updated_at": "1", "model_label": null,
            "message_count": 0, "messages": [], "completed_answers": [2]
        }))
        .unwrap();
        assert!(session.last_completion.is_none());
        assert!(session.draft.is_empty());
    }

    #[test]
    fn completion_and_draft_state_round_trip() {
        let session = super::Session {
            last_completion: Some(super::PersistedCompletion {
                answer_index: 4,
                completed_at_ms: 1_700_000_000_123,
                seen: false,
            }),
            draft: "unsent draft".to_string(),
            ..super::Session::from_messages(Vec::new(), None)
        };
        let json = serde_json::to_value(&session).unwrap();
        assert_eq!(
            json["last_completion"]["answer_index"],
            serde_json::json!(4)
        );
        assert_eq!(json["last_completion"]["seen"], serde_json::json!(false));
        assert_eq!(json["draft"], serde_json::json!("unsent draft"));

        let loaded: super::Session = serde_json::from_value(json).unwrap();
        assert_eq!(loaded.last_completion, session.last_completion);
        assert_eq!(loaded.draft, "unsent draft");
    }

    #[test]
    fn empty_draft_and_read_completion_omit_fields_from_json() {
        let session = super::Session::from_messages(Vec::new(), None);
        let json = serde_json::to_value(&session).unwrap();
        assert!(json.get("draft").is_none());
        assert!(json.get("last_completion").is_none());
    }

    #[test]
    fn answer_marker_list_round_trips() {
        let session: super::Session = serde_json::from_value(serde_json::json!({
            "id": "new", "created_at": "1", "updated_at": "1", "model_label": null,
            "message_count": 0, "messages": [], "completed_answers": [1, 3]
        }))
        .unwrap();
        assert_eq!(session.completed_answers, vec![1, 3]);
        let json = serde_json::to_value(&session).unwrap();
        assert_eq!(json["completed_answers"], serde_json::json!([1, 3]));
    }

    #[test]
    fn storage_dir_uses_non_empty_environment_override() {
        with_temp_session_dir(|dir| {
            assert_eq!(super::Session::storage_dir(), dir);
        });
    }

    #[test]
    fn storage_dir_ignores_empty_environment_override() {
        with_temp_session_dir(|_| {
            struct Restore(Option<std::ffi::OsString>);
            impl Drop for Restore {
                fn drop(&mut self) {
                    match self.0.take() {
                        Some(value) => unsafe { std::env::set_var(super::SESSION_DIR_ENV, value) },
                        None => unsafe { std::env::remove_var(super::SESSION_DIR_ENV) },
                    }
                }
            }
            let _restore = Restore(std::env::var_os(super::SESSION_DIR_ENV));
            unsafe { std::env::set_var(super::SESSION_DIR_ENV, "   ") };
            assert_ne!(super::Session::storage_dir(), PathBuf::from("   "));
        });
    }

    #[test]
    fn workspace_file_rejects_unsafe_workspace_ids() {
        with_temp_session_dir(|_| {
            assert!(super::SidebarWorkspaceState::workspace_file("ws-1").is_some());
            assert!(super::SidebarWorkspaceState::workspace_file("").is_none());
            assert!(super::SidebarWorkspaceState::workspace_file("..").is_none());
            assert!(super::SidebarWorkspaceState::workspace_file("../escape").is_none());
            assert!(super::SidebarWorkspaceState::workspace_file("a\\b").is_none());
        });
    }
}
