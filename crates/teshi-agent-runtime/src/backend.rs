//! Application-facing backend composition.

use std::sync::mpsc::TryRecvError;
use teshi_agent::backend::{
    AgentBackendDecision, AgentBackendEvent, AgentBackendKind, AgentBackendStatus, AgentToolOutcome,
};
use teshi_agent::pipeline::GenerationStage;
use teshi_core::llm::{ChatMessage, ToolCall, ToolDefinition};
use teshi_engine::llm::LlmConfig;

use crate::{
    AiChatMessage, NativeAgentRuntime, NativeContinuation, NativeRuntimeEvent, NativeToolExecution,
    NativeTurnState, acp_backend::AcpAgentBackend,
};

#[derive(Debug)]
pub struct NativeAgentBackend {
    runtime: NativeAgentRuntime,
}

impl NativeAgentBackend {
    pub fn new(max_loops: u32) -> Self {
        Self {
            runtime: NativeAgentRuntime::new(max_loops),
        }
    }
}

pub use crate::acp_backend::AcpBackendConfig;
pub use crate::acp_retry::TurnRetryPolicy;

/// One owned backend per conversation. Enum dispatch keeps the two possible
/// implementations visible to the compiler without shared mutable UI state.
#[derive(Debug)]
pub enum AgentBackendRuntime {
    Native(Box<NativeAgentBackend>),
    Acp(Box<AcpAgentBackend>),
}

impl AgentBackendRuntime {
    /// Reconnect ACP with a new profile's MCP catalog and retain local history.
    ///
    /// # Errors
    /// Returns configuration, bridge, or worker startup errors for ACP backends.
    pub fn reconnect_acp_host_tools(
        &mut self,
        tools: crate::tool_bridge::ToolBridgeConfig,
    ) -> anyhow::Result<()> {
        match self {
            Self::Acp(backend) => backend.reconnect_host_tools(tools),
            Self::Native(_) => Ok(()),
        }
    }
    /// Poll a live MCP call from the external agent without blocking the UI.
    pub fn host_tool_request(&self) -> Option<crate::tool_bridge::HostToolRequest> {
        match self {
            Self::Acp(backend) => backend.host_tool_request(),
            Self::Native(_) => None,
        }
    }

    /// Keep an MCP call pending while the existing file approval UI is open.
    pub fn defer_host_tool(&mut self, request: crate::tool_bridge::HostToolRequest) {
        if let Self::Acp(backend) = self {
            backend.defer_host_tool(request);
        }
    }

    /// Deliver an accepted or rejected file change to its waiting MCP caller.
    pub fn resolve_host_tool(&mut self, id: &str, result: Result<String, String>) -> bool {
        match self {
            Self::Acp(backend) => backend.resolve_host_tool(id, result),
            Self::Native(_) => false,
        }
    }

    /// Check that a queued file mutation still belongs to a connected MCP call.
    pub fn host_tool_is_pending(&self, id: &str) -> bool {
        match self {
            Self::Acp(backend) => backend.host_tool_is_pending(id),
            Self::Native(_) => false,
        }
    }
    /// Discover ACP controls without sending a prompt.
    ///
    /// # Errors
    /// Returns connection or configuration errors for ACP backends.
    pub fn connect_acp(&mut self) -> anyhow::Result<()> {
        match self {
            Self::Acp(backend) => backend.connect(),
            Self::Native(_) => Ok(()),
        }
    }

    /// Snapshot of external-agent settings, absent for native conversations.
    pub fn acp_controls(&self) -> Option<crate::AcpControls> {
        match self {
            Self::Acp(backend) => Some(backend.controls()),
            Self::Native(_) => None,
        }
    }

    /// Effective ACP permission policy without cloning the full controls snapshot.
    /// Returns `Some(policy)` for ACP backends and `None` for native backends.
    pub fn acp_policy(&self) -> Option<Option<teshi_acp::PermissionPolicy>> {
        match self {
            Self::Acp(backend) => Some(backend.policy()),
            Self::Native(_) => None,
        }
    }

    /// Current remote ACP session ID without cloning the full controls snapshot.
    pub fn acp_session_id(&self) -> Option<String> {
        match self {
            Self::Acp(backend) => backend.session_id(),
            Self::Native(_) => None,
        }
    }

    /// Whether an ACP backend's status bar or picker is currently animating,
    /// without cloning the full controls snapshot.
    pub fn acp_controls_animating(
        &self,
        discovery_started: bool,
        no_discovery_error: bool,
    ) -> bool {
        match self {
            Self::Acp(backend) => backend.controls_animating(discovery_started, no_discovery_error),
            Self::Native(_) => false,
        }
    }

    /// Change one advertised setting on the current remote session.
    ///
    /// # Errors
    /// Rejects unsupported backends, stale selections, and busy sessions.
    pub fn set_acp_option(
        &mut self,
        id: &str,
        value: serde_json::Value,
        revision: u64,
    ) -> anyhow::Result<()> {
        match self {
            Self::Acp(backend) => backend.set_option(id, value, revision),
            Self::Native(_) => anyhow::bail!("No ACP agent selected"),
        }
    }

    /// Synchronize the effective client approval policy.
    ///
    /// # Errors
    /// Returns an error if the external worker exited.
    pub fn set_acp_policy(&mut self, policy: teshi_acp::PermissionPolicy) -> anyhow::Result<()> {
        match self {
            Self::Acp(backend) => backend.set_policy(policy),
            Self::Native(_) => Ok(()),
        }
    }

    /// Authenticate an active ACP backend awaiting interactive auth method selection.
    ///
    /// # Errors
    /// Rejects non-ACP backends or workers not awaiting authentication.
    pub fn authenticate_acp(&mut self, method_id: String) -> anyhow::Result<()> {
        match self {
            Self::Acp(backend) => backend.authenticate(method_id),
            Self::Native(_) => anyhow::bail!("No ACP agent selected"),
        }
    }
    /// Temporarily releases the backend while AgentHost calls mutate the
    /// application. The replacement has the same selected kind.
    pub fn take_for_host_call(&mut self) -> Self {
        let replacement = Self::new(self.kind(), crate::max_agent_iterations());
        std::mem::replace(self, replacement)
    }
    /// Test fixture hook; production model events stay inside the Native adapter.
    #[doc(hidden)]
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn attach_model_event_receiver_for_tests(
        &mut self,
        rx: std::sync::mpsc::Receiver<teshi_engine::llm::LlmEvent>,
    ) {
        if let Self::Native(backend) = self {
            backend.runtime.llm_rx = Some(rx);
        }
    }
    pub fn new(kind: AgentBackendKind, max_loops: u32) -> Self {
        match kind {
            AgentBackendKind::Native => Self::Native(Box::new(NativeAgentBackend::new(max_loops))),
            AgentBackendKind::Acp => Self::Acp(Box::default()),
        }
    }

    pub fn kind(&self) -> AgentBackendKind {
        match self {
            Self::Native(_) => AgentBackendKind::Native,
            Self::Acp(_) => AgentBackendKind::Acp,
        }
    }

    pub fn configure_acp(&mut self, config: AcpBackendConfig) -> anyhow::Result<()> {
        match self {
            Self::Acp(backend) => {
                backend.poll_shutdown();
                anyhow::ensure!(
                    !backend.shutdown_pending(),
                    "ACP backend is still stopping; retry after exit"
                );
                backend.configure(config);
                Ok(())
            }
            Self::Native(_) => anyhow::bail!("cannot configure ACP on a Native backend"),
        }
    }

    pub fn status(&self) -> AgentBackendStatus {
        match self {
            Self::Native(backend) => match backend.runtime.state() {
                NativeTurnState::Idle => AgentBackendStatus::Idle,
                NativeTurnState::WaitingForModel => AgentBackendStatus::Running,
                NativeTurnState::WaitingForApproval => AgentBackendStatus::WaitingForPermission,
                NativeTurnState::WaitingForHumanReview => AgentBackendStatus::WaitingForHumanReview,
                NativeTurnState::Completed => AgentBackendStatus::Completed,
                NativeTurnState::Failed => AgentBackendStatus::Failed,
                NativeTurnState::Cancelled => AgentBackendStatus::Cancelled,
            },
            Self::Acp(backend) => backend.status(),
        }
    }

    pub fn is_connected(&self) -> bool {
        match self {
            Self::Native(backend) => backend.runtime.llm_handle.is_some(),
            Self::Acp(backend) => backend.is_connected(),
        }
    }

    pub fn attach_native_model(&mut self, config: LlmConfig) -> anyhow::Result<()> {
        match self {
            Self::Native(backend) => {
                backend.runtime.attach_model(config);
                Ok(())
            }
            Self::Acp(_) => anyhow::bail!("a Native model cannot be attached to an ACP backend"),
        }
    }

    /// Applies the frontend's prompt-injection preference to future ACP turns.
    ///
    /// Returns `true` when an idle ACP session reconnected to add or remove the
    /// `teshi-authoring` MCP bridge. Native turns only receive Teshi's extra
    /// sections through the system prompt, so they never reconnect here.
    pub fn set_inject_prompt_sections(&mut self, enabled: bool) -> bool {
        match self {
            Self::Acp(backend) => backend.set_inject_prompt_sections(enabled),
            Self::Native(_) => false,
        }
    }

    pub fn start(&mut self) -> anyhow::Result<()> {
        match self {
            Self::Native(backend) => {
                backend.runtime.start();
                Ok(())
            }
            Self::Acp(backend) => backend.start(),
        }
    }

    /// Submit the next turn with Teshi's projected conversation and available
    /// host capabilities. Native translates this into its model request.
    pub fn submit_turn(
        &mut self,
        system: Option<String>,
        messages: Vec<ChatMessage>,
        tools: Option<Vec<ToolDefinition>>,
    ) -> anyhow::Result<()> {
        match self {
            Self::Native(backend) => backend.runtime.send_chat(system, messages, tools),
            Self::Acp(backend) => {
                backend.set_host_tools(tools.unwrap_or_default());
                backend.submit_turn(system, &messages)
            }
        }
    }

    pub fn cancel(&mut self) {
        match self {
            Self::Native(backend) => backend.runtime.cancel(),
            Self::Acp(backend) => backend.cancel(),
        }
    }

    /// Request complete teardown of the current project's model/ACP resources.
    /// The frontend must poll shutdown before replacing project-owned state.
    pub fn request_shutdown(&mut self) {
        match self {
            Self::Native(backend) => backend.runtime.cancel(),
            Self::Acp(backend) => backend.request_shutdown(),
        }
    }

    /// Whether stopped or replaced backend resources still need exit acknowledgement.
    pub fn shutdown_pending(&self) -> bool {
        match self {
            Self::Native(backend) => backend.runtime.shutdown_pending(),
            Self::Acp(backend) => backend.shutdown_pending(),
        }
    }

    /// Reap exited workers without waiting synchronously for live work.
    pub fn poll_shutdown(&mut self) {
        match self {
            Self::Native(backend) => backend.runtime.poll_shutdown(),
            Self::Acp(backend) => backend.poll_shutdown(),
        }
    }

    /// Answer a pending ACP `session/request_permission`. `None` rejects.
    /// Native backends never prompt through this path and return false.
    pub fn respond_permission(&mut self, request_id: u64, option_id: Option<String>) -> bool {
        match self {
            Self::Native(_) => false,
            Self::Acp(backend) => backend.respond_permission(request_id, option_id),
        }
    }

    pub fn try_next_event(&mut self) -> Result<Option<AgentBackendEvent>, TryRecvError> {
        match self {
            Self::Native(backend) => backend
                .runtime
                .try_next_event()
                .map(|event| event.map(Into::into)),
            Self::Acp(backend) => backend.try_next_event(),
        }
    }

    pub fn execute_tool_batch(
        &mut self,
        assistant_idx: usize,
        tool_calls: &[ToolCall],
        mut execute: impl FnMut(&ToolCall) -> AgentToolOutcome,
    ) -> bool {
        match self {
            Self::Native(backend) => {
                backend
                    .runtime
                    .execute_tool_batch(assistant_idx, tool_calls, |call| {
                        let outcome = execute(call);
                        NativeToolExecution {
                            result: outcome.result,
                            pending_approval: outcome.pending_permission,
                            observation_message: outcome.observation_message,
                        }
                    })
            }
            Self::Acp(_) => false,
        }
    }

    pub fn after_tools(
        &mut self,
        stage: GenerationStage,
        approval_pending: bool,
        manual_approval: bool,
        project_has_features: bool,
    ) -> AgentBackendDecision {
        match self {
            Self::Native(backend) => backend
                .runtime
                .after_tools(
                    stage,
                    approval_pending,
                    manual_approval,
                    project_has_features,
                )
                .into(),
            Self::Acp(_) => AgentBackendDecision::StopAfterFailure,
        }
    }

    pub fn resume_after_approval(&mut self, project_has_features: bool) -> AgentBackendDecision {
        match self {
            Self::Native(backend) => backend
                .runtime
                .resume_after_approval(project_has_features)
                .into(),
            Self::Acp(_) => AgentBackendDecision::StopAfterFailure,
        }
    }

    pub fn messages(&self) -> &[AiChatMessage] {
        match self {
            Self::Native(backend) => &backend.runtime.messages,
            Self::Acp(backend) => &backend.messages,
        }
    }

    pub fn messages_mut(&mut self) -> &mut Vec<AiChatMessage> {
        match self {
            Self::Native(backend) => &mut backend.runtime.messages,
            Self::Acp(backend) => &mut backend.messages,
        }
    }

    pub fn partial_response(&self) -> &str {
        match self {
            Self::Native(backend) => &backend.runtime.partial_response,
            Self::Acp(backend) => &backend.partial_response,
        }
    }

    /// Reasoning streamed by a native provider before response completion.
    pub fn partial_reasoning(&self) -> &str {
        match self {
            Self::Native(backend) => &backend.runtime.partial_reasoning,
            Self::Acp(_) => "",
        }
    }

    /// Move streamed reasoning into a retained interrupted response.
    pub fn take_partial_reasoning(&mut self) -> String {
        match self {
            Self::Native(backend) => std::mem::take(&mut backend.runtime.partial_reasoning),
            Self::Acp(_) => String::new(),
        }
    }

    pub fn partial_response_mut(&mut self) -> &mut String {
        match self {
            Self::Native(backend) => &mut backend.runtime.partial_response,
            Self::Acp(backend) => &mut backend.partial_response,
        }
    }
}

impl From<NativeRuntimeEvent> for AgentBackendEvent {
    fn from(value: NativeRuntimeEvent) -> Self {
        match value {
            NativeRuntimeEvent::ReasoningChunk { content } => Self::ReasoningChunk { content },
            NativeRuntimeEvent::MessageChunk { content } => Self::MessageChunk { content },
            NativeRuntimeEvent::Completed {
                model,
                input_tokens,
                output_tokens,
                finish_reason,
            } => Self::Completed {
                model,
                input_tokens,
                output_tokens,
                finish_reason,
                detail: None,
            },
            NativeRuntimeEvent::ToolCalls {
                tool_calls,
                assistant_message_index,
                finish_reason,
            } => Self::ToolActivity {
                tool_calls,
                assistant_message_index,
                finish_reason,
            },
            NativeRuntimeEvent::Failed(message) => Self::Failed(message),
            NativeRuntimeEvent::Ignored => Self::Ignored,
        }
    }
}

impl From<NativeContinuation> for AgentBackendDecision {
    fn from(value: NativeContinuation) -> Self {
        match value {
            NativeContinuation::RequestModel { allow_tools } => Self::Continue { allow_tools },
            NativeContinuation::WaitForApproval => Self::WaitForPermission,
            NativeContinuation::WaitForHumanReview => Self::WaitForHumanReview,
            NativeContinuation::StopEmptyProject => Self::StopEmptyProject,
            NativeContinuation::StopAfterFailure => Self::StopAfterFailure,
            NativeContinuation::Cancelled => Self::Cancelled,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use teshi_engine::llm::LlmEvent;

    fn native() -> AgentBackendRuntime {
        AgentBackendRuntime::new(AgentBackendKind::Native, 1)
    }

    #[test]
    fn plain_completion_is_backend_event() {
        let mut backend = native();
        let (tx, rx) = mpsc::channel();
        backend.attach_model_event_receiver_for_tests(rx);
        backend.start().unwrap();
        tx.send(LlmEvent::Done {
            full_text: "answer".into(),
            reasoning_content: None,
            model: "mock".into(),
            input_tokens: Some(2),
            output_tokens: Some(1),
            finish_reason: None,
        })
        .unwrap();
        assert!(matches!(
            backend.try_next_event().unwrap(),
            Some(AgentBackendEvent::Completed {
                input_tokens: Some(2),
                output_tokens: Some(1),
                ..
            })
        ));
        assert_eq!(backend.messages()[0].content, "answer");
    }

    #[test]
    fn completion_and_stream_order_are_backend_events() {
        let mut backend = native();
        let (tx, rx) = mpsc::channel();
        backend.attach_model_event_receiver_for_tests(rx);
        backend.start().unwrap();
        for content in ["A", "B"] {
            tx.send(LlmEvent::Chunk {
                content: content.into(),
            })
            .unwrap();
        }
        tx.send(LlmEvent::Done {
            full_text: "AB".into(),
            reasoning_content: None,
            model: "mock".into(),
            input_tokens: None,
            output_tokens: None,
            finish_reason: None,
        })
        .unwrap();
        assert!(
            matches!(backend.try_next_event().unwrap(), Some(AgentBackendEvent::MessageChunk { content }) if content == "A")
        );
        assert!(
            matches!(backend.try_next_event().unwrap(), Some(AgentBackendEvent::MessageChunk { content }) if content == "B")
        );
        assert!(matches!(
            backend.try_next_event().unwrap(),
            Some(AgentBackendEvent::Completed { .. })
        ));
        assert_eq!(backend.messages()[0].content, "AB");
        assert_eq!(backend.status(), AgentBackendStatus::Completed);
    }

    #[test]
    fn tool_host_result_precedes_continuation_and_review_stops_it() {
        let mut backend = native();
        let (tx, rx) = mpsc::channel();
        backend.attach_model_event_receiver_for_tests(rx);
        backend.start().unwrap();
        tx.send(LlmEvent::ToolCallRequest {
            tool_calls: vec![ToolCall {
                id: "one".into(),
                name: "propose_test_points".into(),
                arguments: "{}".into(),
                execution_duration_ms: None,
            }],
            reasoning_content: None,
            input_tokens: None,
            output_tokens: None,
            finish_reason: None,
        })
        .unwrap();
        let Some(AgentBackendEvent::ToolActivity {
            tool_calls,
            assistant_message_index,
            ..
        }) = backend.try_next_event().unwrap()
        else {
            panic!("expected host tool activity")
        };
        let mut called = false;
        backend.execute_tool_batch(assistant_message_index, &tool_calls, |_| {
            called = true;
            AgentToolOutcome {
                result: Ok("proposal saved".into()),
                pending_permission: false,
                observation_message: None,
            }
        });
        assert!(called);
        assert_eq!(backend.messages()[0].role, crate::AiRole::Assistant);
        assert_eq!(backend.messages()[1].role, crate::AiRole::Tool);
        assert_eq!(backend.messages()[1].content, "proposal saved");
        assert_eq!(
            backend.after_tools(GenerationStage::ReviewingTestPoints, false, false, true),
            AgentBackendDecision::Continue { allow_tools: true }
        );
        assert_eq!(backend.status(), AgentBackendStatus::Running);
        assert!(backend.try_next_event().unwrap().is_none());
    }

    #[test]
    fn cancellation_discards_old_events_and_next_turn_works() {
        let mut backend = native();
        let (old_tx, old_rx) = mpsc::channel();
        backend.attach_model_event_receiver_for_tests(old_rx);
        backend.start().unwrap();
        backend.cancel();
        assert!(
            old_tx
                .send(LlmEvent::Chunk {
                    content: "stale".into(),
                })
                .is_err()
        );
        assert!(backend.try_next_event().unwrap().is_none());
        let (tx, rx) = mpsc::channel();
        backend.attach_model_event_receiver_for_tests(rx);
        backend.start().unwrap();
        tx.send(LlmEvent::Done {
            full_text: "fresh".into(),
            reasoning_content: None,
            model: "mock".into(),
            input_tokens: None,
            output_tokens: None,
            finish_reason: None,
        })
        .unwrap();
        assert!(matches!(
            backend.try_next_event().unwrap(),
            Some(AgentBackendEvent::Completed { .. })
        ));
        assert_eq!(backend.messages()[0].content, "fresh");
    }

    #[test]
    fn native_loop_limit_still_requests_one_final_response() {
        let mut backend = AgentBackendRuntime::new(AgentBackendKind::Native, 0);
        backend.start().unwrap();
        assert_eq!(
            backend.after_tools(GenerationStage::Idle, false, false, true),
            AgentBackendDecision::Continue { allow_tools: false }
        );
        assert_eq!(
            backend.after_tools(GenerationStage::Idle, false, false, true),
            AgentBackendDecision::StopAfterFailure
        );
    }

    #[test]
    fn acp_selection_requires_configuration() {
        let mut backend = AgentBackendRuntime::new(AgentBackendKind::Acp, 1);
        assert_eq!(backend.kind(), AgentBackendKind::Acp);
        assert_eq!(backend.status(), AgentBackendStatus::Unavailable);
        assert!(
            backend
                .start()
                .unwrap_err()
                .to_string()
                .contains("not configured")
        );
        assert!(
            backend
                .submit_turn(None, vec![], None)
                .unwrap_err()
                .to_string()
                .contains("no active turn")
        );
    }
}
