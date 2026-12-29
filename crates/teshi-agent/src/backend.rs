//! Agent backend taxonomy shared by frontends.
//!
//! Native backends use Teshi's existing LLM/tool-call loop. ACP backends launch
//! an external Agent Client Protocol server that owns its own agent loop. The
//! distinction is intentionally not represented as an LLM provider.

use serde::{Deserialize, Serialize};
use teshi_core::llm::ToolCall;

/// Product-level state of one agent turn. Permission and mandatory workflow
/// review are distinct states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentBackendStatus {
    Idle,
    Running,
    WaitingForPermission,
    WaitingForHumanReview,
    Completed,
    Failed,
    Cancelled,
    Unavailable,
}

/// A decision after Teshi has executed a batch of host tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentBackendDecision {
    Continue { allow_tools: bool },
    WaitForPermission,
    WaitForHumanReview,
    StopEmptyProject,
    StopAfterFailure,
    Cancelled,
}

/// One option offered by an external ACP agent when it asks for permission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionChoice {
    pub id: String,
    pub label: Option<String>,
    pub kind: Option<String>,
}

/// Optional structured facts supplied by an external tool, without guessing from its title.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolActivityInfo {
    /// ACP tool kind, such as `read`, `search`, `edit`, or `execute`.
    pub kind: Option<String>,
    /// Tool arguments when the agent elects to expose them.
    pub input: Option<serde_json::Value>,
    /// Paths explicitly reported by the tool's locations.
    #[serde(default)]
    pub locations: Vec<String>,
}

/// Slash command advertised dynamically by an external ACP agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcpSlashCommand {
    pub name: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_hint: Option<String>,
}

/// One step in a dynamic execution plan published by an ACP agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcpPlanEntry {
    pub content: String,
    #[serde(default)]
    pub priority: String,
    #[serde(default)]
    pub status: String,
}

impl PermissionChoice {
    /// Best available display text for a frontend list.
    pub fn display_label(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.id)
    }
}

/// Events seen by a frontend. Neither provider nor ACP wire messages cross
/// this boundary.
#[derive(Debug)]
pub enum AgentBackendEvent {
    MessageChunk {
        content: String,
    },
    /// Visible reasoning supplied by the external agent.
    ReasoningChunk {
        content: String,
    },
    /// An external ACP agent asked the frontend to choose a permission option.
    /// The frontend answers through the backend with the matching
    /// `request_id`; the turn stays parked until it does.
    PermissionRequest {
        summary: String,
        request_id: u64,
        options: Vec<PermissionChoice>,
    },
    Completed {
        model: String,
        input_tokens: Option<u32>,
        output_tokens: Option<u32>,
        finish_reason: Option<String>,
        /// User-facing explanation supplied with an abnormal ACP stop.
        detail: Option<String>,
    },
    ToolActivity {
        tool_calls: Vec<ToolCall>,
        assistant_message_index: usize,
        finish_reason: Option<String>,
    },
    /// Progress from a tool owned and executed by the external ACP agent.
    ExternalToolActivity {
        tool_call_id: Option<String>,
        title: String,
        status: Option<String>,
        details: ToolActivityInfo,
    },
    /// Dynamic slash commands advertised by the active ACP session.
    AvailableCommands {
        commands: Vec<AcpSlashCommand>,
    },
    /// Structured task plan snapshot (or cleared plan when empty) from the ACP agent.
    PlanUpdate {
        entries: Vec<AcpPlanEntry>,
    },
    /// The external agent published a title for this session, or cleared it
    /// with `None`. An agent-published title owns the conversation label, so
    /// the client must stop generating its own.
    SessionTitle {
        title: Option<String>,
    },
    /// A transient failure ended the turn's latest attempt and the backend
    /// will retry after `delay`. The turn is still running: a terminal
    /// `Completed` or `Failed` event follows unless the user cancels.
    Retrying {
        /// One-based number of this retry.
        attempt: u32,
        /// Retry budget for the turn.
        max_attempts: u32,
        delay: std::time::Duration,
        /// The agent's description of the failure.
        reason: String,
    },
    Failed(String),
    Ignored,
}

/// Result of one AgentHost operation, supplied by the application after a
/// backend requests a tool. Permission remains separate from workflow review.
pub struct AgentToolOutcome {
    pub result: Result<String, String>,
    pub pending_permission: bool,
    pub observation_message: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentBackendKind {
    Native,
    Acp,
}

impl AgentBackendKind {
    pub fn owns_agent_loop(self) -> &'static str {
        match self {
            AgentBackendKind::Native => "teshi",
            AgentBackendKind::Acp => "external_agent",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{approval::ApprovalMode, pipeline::GenerationStage};

    #[test]
    fn acp_is_not_a_native_llm_backend() {
        assert_eq!(AgentBackendKind::Native.owns_agent_loop(), "teshi");
        assert_eq!(AgentBackendKind::Acp.owns_agent_loop(), "external_agent");
    }

    #[test]
    fn approval_modes_never_stall_in_human_test_point_review_gate() {
        for mode in [
            ApprovalMode::Manual,
            ApprovalMode::Auto,
            ApprovalMode::Bypass,
        ] {
            assert!(
                !GenerationStage::ReviewingTestPoints.is_human_review_gate(),
                "{mode:?} must not block on abolished review gate"
            );
        }
    }
}
