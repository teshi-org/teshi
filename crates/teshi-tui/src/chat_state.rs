//! Conversation-local presentation state and bounded streaming-rate samples.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use crate::app::{AiChatMessage, AiRole};
use teshi_core::llm::ToolCall;

/// Transient controls stay with their conversation, including unsent queued drafts.
#[derive(Debug, Default)]
pub(crate) struct ChatState {
    /// Changes invalidate cached layouts without touching durable message contents.
    pub revision: u64,
    /// Monotonic counter bumped only when `messages` itself changes (not on
    /// pure streaming `partial_response` deltas), allowing the historical chat
    /// projection prefix to be reused in O(1) across streaming tokens.
    pub messages_revision: u64,
    /// Per-turn overrides of the default collapsed completed-process view.
    pub turns: HashMap<usize, bool>,
    /// Reasoning messages explicitly opened by the user.
    pub thoughts: HashSet<usize>,
    /// Individual external tool groups opened inside an expanded turn.
    pub groups: HashSet<usize>,
    /// Messages waiting for a successful completion, in submission order.
    pub queue: VecDeque<String>,
    /// Only a normal completion permits automatically submitting the next draft.
    pub queue_ready: bool,
    /// Most recent visible output or tool update, used by the inline wait indicator.
    pub last_activity: Option<Instant>,
    /// Bounded recent estimates for live reasoning output; provider billing usage remains separate.
    pub reasoning_rate: OutputRate,
    /// Bounded recent estimates for live reply output; provider billing usage remains separate.
    pub reply_rate: OutputRate,
    /// Sent-prompt recall position; `None` while the live draft is shown.
    pub recall: Option<Recall>,
}

/// A composer draft kept aside as the composer showed it, its labels live.
///
/// Whatever takes the composer away for a while (Up/Down recall, Ctrl+R
/// search) hands this back instead of plain text, so a folded paste comes back
/// folded and its labels still stand for something.
#[derive(Debug, Clone)]
pub(crate) struct DraftSnapshot {
    pub text: String,
    pub images: crate::chat_images::DraftImages,
    pub pastes: crate::chat_pastes::DraftPastes,
}

/// Up/Down position in [`sent_prompts`], plus the draft to return to.
#[derive(Debug, Clone)]
pub(crate) struct Recall {
    /// Index into the list returned by [`sent_prompts`].
    pub index: usize,
    /// The interrupted draft as the composer showed it, labels included.
    pub draft: DraftSnapshot,
}

/// Prompts sent in this conversation, oldest first, for composer recall.
///
/// Compaction digests carry a source and are skipped; consecutive repeats
/// collapse so holding Up never stalls on one prompt.
pub(crate) fn sent_prompts(messages: &[AiChatMessage]) -> Vec<&str> {
    let mut prompts: Vec<&str> = Vec::new();
    for message in messages
        .iter()
        .filter(|m| m.role == AiRole::User && m.source.is_none())
    {
        let text = message.content.as_str();
        if !text.trim().is_empty() && prompts.last() != Some(&text) {
            prompts.push(text);
        }
    }
    prompts
}

impl ChatState {
    /// Reset both live stream rate estimators at phase or turn boundaries.
    pub fn clear_rates(&mut self) {
        self.reasoning_rate.clear();
        self.reply_rate.clear();
    }
}

/// Rolling lookback window for live token-rate estimation.
const RATE_WINDOW: Duration = Duration::from_secs(5);
/// Hide a stale speed while the stream is silent (e.g. during a tool call).
const RATE_IDLE_TIMEOUT: Duration = Duration::from_secs(3);
/// Require a measurable span before reporting speed so initial bursts do not spike.
const RATE_MIN_SPAN: Duration = Duration::from_secs(1);
/// Integer quarter-token units per token (ASCII = 1 unit, non-ASCII = 4 units).
const TOKEN_UNITS_PER_TOKEN: u64 = 4;

fn count_token_units(text: &str) -> u64 {
    text.chars()
        .map(|c| {
            if c.is_ascii() {
                1
            } else {
                TOKEN_UNITS_PER_TOKEN
            }
        })
        .sum()
}

/// Estimate token count for a text slice without provider usage metadata.
pub(crate) fn estimate_tokens(text: &str) -> usize {
    (count_token_units(text) / TOKEN_UNITS_PER_TOKEN) as usize
}

/// Format a token count with compact human-friendly units (`42`, `1.2k`, `1.5m`).
pub(crate) fn format_token_count(n: usize) -> String {
    if n >= 999_950_000 {
        format!("{:.1}b", n as f64 / 1_000_000_000.0)
    } else if n >= 999_950 {
        format!("{:.1}m", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

/// A rolling estimate based on visible text, never reported as provider usage.
#[derive(Debug, Default)]
pub(crate) struct OutputRate {
    units: u64,
    samples: VecDeque<(Instant, u64)>,
}

impl OutputRate {
    /// Record a text delta with a bounded sample count, coalescing bursts.
    pub fn record(&mut self, text: &str, now: Instant) {
        if text.is_empty() {
            return;
        }
        self.units = self.units.saturating_add(count_token_units(text));
        if let Some((time, cumulative)) = self.samples.back_mut()
            && now.saturating_duration_since(*time) < Duration::from_millis(100)
        {
            *cumulative = self.units;
        } else {
            self.samples.push_back((now, self.units));
        }
        while self
            .samples
            .front()
            .is_some_and(|(time, _)| now.saturating_duration_since(*time) > RATE_WINDOW)
        {
            self.samples.pop_front();
        }
    }

    /// Cumulative estimated token count since the last [`Self::clear`].
    pub fn tokens(&self) -> usize {
        (self.units / TOKEN_UNITS_PER_TOKEN) as usize
    }

    /// Estimated tokens per second over the recent window, or `None` while
    /// ramping up (`< 1s`) or stalled (`> 3s` idle).
    pub fn speed(&self, now: Instant) -> Option<usize> {
        let (last_at, last_units) = self.samples.back().copied()?;
        if now.saturating_duration_since(last_at) > RATE_IDLE_TIMEOUT {
            return None;
        }
        let (first_at, first_units) = self
            .samples
            .iter()
            .copied()
            .find(|(time, _)| now.saturating_duration_since(*time) <= RATE_WINDOW)?;
        let span = last_at.saturating_duration_since(first_at);
        if span < RATE_MIN_SPAN {
            return None;
        }
        let delta_tokens =
            last_units.saturating_sub(first_units) as f64 / TOKEN_UNITS_PER_TOKEN as f64;
        let rate = (delta_tokens / span.as_secs_f64()).round() as usize;
        Some(rate.max(1))
    }

    /// A new turn or tool execution starts a fresh measurement window.
    pub fn clear(&mut self) {
        self.units = 0;
        self.samples.clear();
    }
}

/// Where transcript rendering resumes after a non-live turn's process folds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TurnFoldResume {
    /// Jump to the finalized assistant answer at `index` (hiding embedded reasoning).
    Answer(usize),
    /// No finalized answer exists (interrupted, failed, or crash-restored turn):
    /// jump past the end of the turn (`turn.end`).
    End(usize),
}

/// One user turn and the final answer that stays visible when its process folds.
pub(crate) struct Turn {
    pub start: usize,
    pub end: usize,
    pub answer: Option<usize>,
}

impl Turn {
    /// Return the final answer if it has a process or embedded reasoning to fold.
    pub(crate) fn foldable_answer(&self, messages: &[AiChatMessage]) -> Option<usize> {
        self.answer.filter(|&answer| {
            answer > self.start + 1
                || messages[answer]
                    .reasoning_content
                    .as_ref()
                    .is_some_and(|reasoning| !reasoning.is_empty())
        })
    }

    /// Return where rendering resumes when this non-live turn's process folds.
    pub(crate) fn fold_resume(&self, messages: &[AiChatMessage]) -> Option<TurnFoldResume> {
        if let Some(answer) = self.foldable_answer(messages) {
            Some(TurnFoldResume::Answer(answer))
        } else if self.answer.is_none()
            && self.end > self.start + 1
            && messages[self.start + 1..self.end].iter().any(|msg| {
                !msg.content.trim().is_empty()
                    || msg
                        .reasoning_content
                        .as_deref()
                        .is_some_and(|r| !r.trim().is_empty())
                    || msg.tool_calls.as_ref().is_some_and(|tc| !tc.is_empty())
                    || msg.activity.is_some()
                    || msg.source.as_deref() == Some("acp_activity")
            })
        {
            Some(TurnFoldResume::End(self.end))
        } else {
            None
        }
    }
}

/// Derive boundaries from durable user messages; incomplete turns have no foldable answer.
pub(crate) fn turns(messages: &[AiChatMessage]) -> Vec<Turn> {
    let starts: Vec<_> = messages
        .iter()
        .enumerate()
        .filter_map(|(i, m)| (m.role == AiRole::User).then_some(i))
        .collect();
    starts
        .iter()
        .enumerate()
        .map(|(n, &start)| {
            let end = starts.get(n + 1).copied().unwrap_or(messages.len());
            let answer = end.checked_sub(1).filter(|&i| i > start).filter(|&i| {
                let m = &messages[i];
                m.role == AiRole::Assistant
                    && m.source.is_none()
                    && !m.content.is_empty()
                    && m.tool_calls.as_ref().is_none_or(|calls| calls.is_empty())
            });
            Turn { start, end, answer }
        })
        .collect()
}

fn scalar(text: &str) -> String {
    text.chars()
        .take(512)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn argument<'a>(args: &'a serde_json::Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|key| {
        args.get(key)
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
    })
}

/// A stable tool category from a native name or an explicitly advertised ACP kind.
pub(crate) fn category(name: &str) -> &'static str {
    match name {
        "read"
        | "read_file"
        | "read_files"
        | "list_directory"
        | "list_files"
        | "list_features"
        | "read_feature"
        | "get_requirements"
        | "get_project_info"
        | "get_workspace_info"
        | "get_feature_content"
        | "list_requirement_documents"
        | "read_requirement_document" => "reads",
        "search" | "search_files" | "grep" | "glob" | "search_features" => "searches",
        "edit"
        | "write_file"
        | "edit_file"
        | "apply_patch"
        | "create_feature"
        | "update_feature"
        | "submit_requirements"
        | "insert_scenario"
        | "update_step"
        | "create_feature_file"
        | "delete_scenario"
        | "rename_scenario"
        | "reorder_steps" => "edits",
        "execute" | "execute_command" | "run_command" | "shell" | "bash" | "pwsh"
        | "run_scenarios" | "run_tests" => "commands",
        "fetch" | "web_fetch" | "web_search" => "web calls",
        _ => "other calls",
    }
}

fn describe(name: &str, args: &serde_json::Value, path: Option<&str>) -> Option<String> {
    let path = path.or_else(|| {
        argument(
            args,
            &[
                "path",
                "file_path",
                "file",
                "feature_path",
                "file_name",
                "directory",
            ],
        )
    });
    let subject = match category(name) {
        "reads" => format!("Read {}", scalar(path?)),
        "edits" => format!("Edited {}", scalar(path?)),
        "searches" => {
            let pattern = scalar(argument(args, &["pattern", "query", "text"])?);
            match path {
                Some(p) => format!("Searched for {pattern} in {}", scalar(p)),
                None => format!("Searched for {pattern}"),
            }
        }
        "commands" => format!(
            "Ran {}",
            scalar(argument(args, &["command", "cmd", "script"])?)
        ),
        // External web URLs may contain credentials: leave their agent-supplied title alone.
        _ => return None,
    };
    Some(subject)
}

/// Explain a native call from its arguments, falling back to its actual tool name.
pub(crate) fn native_summary(call: &ToolCall) -> String {
    let args = serde_json::from_str(&call.arguments).unwrap_or(serde_json::Value::Null);
    let path = argument(&args, &["file_path", "file_name", "path", "feature_path"]).map(scalar);
    let scenario = argument(&args, &["scenario_name", "old_name"]).map(scalar);
    let specific = match call.name.as_str() {
        "get_project_info" => Some("Read project overview".into()),
        "list_requirement_documents" => Some("Listed requirement documents".into()),
        "read_requirement_document" => Some(format!(
            "Read requirement {}",
            scalar(argument(&args, &["document_id", "id"]).unwrap_or("document"))
        )),
        "create_feature_file" => path.as_ref().map(|p| format!("Created {p}")),
        "insert_scenario" | "delete_scenario" | "rename_scenario" | "reorder_steps"
        | "update_step" => scenario.map(|scenario| {
            let verb = match call.name.as_str() {
                "insert_scenario" => "Added scenario",
                "delete_scenario" => "Deleted scenario",
                "rename_scenario" => "Renamed scenario",
                "reorder_steps" => "Reordered steps in",
                _ => "Updated step in",
            };
            let location = path.as_ref().map(|p| format!(" ({p})")).unwrap_or_default();
            format!("{verb} {scenario}{location}")
        }),
        "run_tests" => Some(
            path.map(|p| format!("Ran tests in {p}"))
                .unwrap_or_else(|| "Ran project tests".into()),
        ),
        "search_features" => Some(format!(
            "Searched features{}",
            argument(&args, &["scenario_name", "step_content", "tag", "pattern"])
                .map(|p| format!(": {}", scalar(p)))
                .unwrap_or_default()
        )),
        "get_workspace_info" => Some("Inspected workspace".into()),
        "submit_requirements" => Some("Submitted requirement draft".into()),
        "propose_test_points" => Some("Proposed test points".into()),
        "generate_plan" => Some("Prepared feature generation plan".into()),
        "validate_feature" => Some(
            path.map(|p| format!("Validated {p}"))
                .unwrap_or_else(|| "Validated generated feature".into()),
        ),
        "observe_page" => Some("Observed browser page".into()),
        "browser_snapshot" => Some("Read browser snapshot".into()),
        "browser_click" => Some("Clicked browser element".into()),
        "browser_type" => Some("Entered browser text".into()),
        "browser_assert" => Some("Checked browser expectation".into()),
        "browser_go_back" => Some("Navigated browser back".into()),
        _ => None,
    };
    specific
        .or_else(|| describe(&call.name, &args, None))
        .unwrap_or_else(|| format!("Called {}", scalar(&call.name)))
}

/// Explain an external tool only when the agent provided structured facts.
pub(crate) fn external_summary(message: &AiChatMessage) -> String {
    let details = message.activity.as_ref();
    details
        .and_then(|d| {
            describe(
                d.kind.as_deref().unwrap_or(""),
                d.input.as_ref().unwrap_or(&serde_json::Value::Null),
                d.locations.first().map(String::as_str),
            )
        })
        .unwrap_or_else(|| scalar(&message.content))
}

/// Summarize process calls and reserve visible space for unsuccessful outcomes.
pub(crate) fn process_summary(messages: &[AiChatMessage]) -> String {
    let failed_calls: HashSet<&str> = messages
        .iter()
        .filter(|m| m.role == AiRole::Tool && m.content.starts_with("Error:"))
        .filter_map(|m| m.tool_call_id.as_deref())
        .collect();
    let mut counts = [0usize; 6];
    let mut failed = 0;
    let mut interrupted = 0;
    for message in messages {
        if message.source.as_deref() == Some("acp_activity") {
            let kind = message
                .activity
                .as_ref()
                .and_then(|d| d.kind.as_deref())
                .unwrap_or("");
            counts[category_index(category(kind))] += 1;
            match message.reasoning_content.as_deref() {
                Some("failed") => failed += 1,
                Some("cancelled" | "canceled") => interrupted += 1,
                _ => {}
            }
        } else if let Some(calls) = &message.tool_calls {
            for call in calls {
                counts[category_index(category(&call.name))] += 1;
                if failed_calls.contains(call.id.as_str()) {
                    failed += 1;
                }
            }
        }
    }
    let total: usize = counts.iter().sum();
    let detail = counts
        .iter()
        .zip([
            ("read", "reads"),
            ("search", "searches"),
            ("edit", "edits"),
            ("command", "commands"),
            ("web call", "web calls"),
            ("other call", "other calls"),
        ])
        .filter(|(n, _)| **n > 0)
        .map(|(n, (one, many))| format!("{n} {}", if *n == 1 { one } else { many }))
        .collect::<Vec<_>>()
        .join(" · ");
    let mut label = if total == 0 {
        "Activity".into()
    } else {
        format!(
            "{total} tool {}: {detail}",
            if total == 1 { "call" } else { "calls" }
        )
    };
    if failed > 0 {
        label.push_str(&format!(" · {failed} failed"));
    }
    if interrupted > 0 {
        label.push_str(&format!(" · {interrupted} interrupted"));
    }
    label
}

fn category_index(name: &str) -> usize {
    match name {
        "reads" => 0,
        "searches" => 1,
        "edits" => 2,
        "commands" => 3,
        "web calls" => 4,
        _ => 5,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_summaries_use_real_teshi_tool_arguments_and_keep_unknown_tools_honest() {
        for (name, args, expected) in [
            (
                "get_feature_content",
                r#"{"file_path":"features/login.feature"}"#,
                "Read features/login.feature",
            ),
            (
                "insert_scenario",
                r#"{"file_path":"login.feature","scenario_name":"Account locked"}"#,
                "Added scenario Account locked (login.feature)",
            ),
            (
                "run_tests",
                r#"{"feature_path":"login.feature"}"#,
                "Ran tests in login.feature",
            ),
            (
                "read_requirement_document",
                r#"{"document_id":"doc-55"}"#,
                "Read requirement doc-55",
            ),
            ("unknown_tool", "{}", "Called unknown_tool"),
        ] {
            let call = ToolCall {
                id: "call".into(),
                name: name.into(),
                arguments: args.into(),
                execution_duration_ms: None,
            };
            assert_eq!(native_summary(&call), expected);
        }
    }

    #[test]
    fn rate_is_bounded_and_unicode_aware() {
        let mut rate = OutputRate::default();
        let start = Instant::now();
        rate.record("abcd中文", start);
        assert_eq!(rate.tokens(), 3);
        assert_eq!(rate.speed(start), None);
        for n in 1..1000 {
            rate.record("a", start + Duration::from_millis(n * 10));
        }
        assert!(rate.samples.len() <= 51);
        let end = start + Duration::from_millis(999 * 10);
        assert!(rate.speed(end).is_some());
        assert_eq!(rate.speed(end + Duration::from_secs(4)), None);
        rate.clear();
        assert!(rate.samples.is_empty());
        assert_eq!(rate.tokens(), 0);
        assert_eq!(rate.speed(end), None);
    }

    #[test]
    fn format_token_count_uses_compact_units() {
        assert_eq!(format_token_count(0), "0");
        assert_eq!(format_token_count(42), "42");
        assert_eq!(format_token_count(999), "999");
        assert_eq!(format_token_count(1_000), "1.0k");
        assert_eq!(format_token_count(1_250), "1.2k");
        assert_eq!(format_token_count(999_950), "1.0m");
    }

    #[test]
    fn turn_fold_resume_covers_completed_incomplete_and_single_reply_turns() {
        let msg = |role: AiRole, content: &str, source: Option<&str>| AiChatMessage {
            role,
            content: content.into(),
            tool_calls: None,
            tool_call_id: None,
            reasoning_content: None,
            source: source.map(str::to_owned),
            activity: None,
            timestamp_ms: None,
        };

        // 1. Simple one-step reply has no process to fold.
        let simple = vec![
            msg(AiRole::User, "Hi", None),
            msg(AiRole::Assistant, "Hello", None),
        ];
        assert_eq!(turns(&simple)[0].fold_resume(&simple), None);

        // 2. Completed turn with intermediate activity folds to its final answer.
        let completed = vec![
            msg(AiRole::User, "Hi", None),
            msg(AiRole::Assistant, "Read", Some("acp_activity")),
            msg(AiRole::Assistant, "Done", None),
        ];
        assert_eq!(
            turns(&completed)[0].fold_resume(&completed),
            Some(TurnFoldResume::Answer(2))
        );

        // 3. Incomplete/interrupted turn with process messages folds to turn.end.
        let interrupted = vec![
            msg(AiRole::User, "Hi", None),
            msg(AiRole::Assistant, "Read", Some("acp_activity")),
            msg(AiRole::Assistant, "Partial", Some("agent_progress")),
        ];
        assert_eq!(
            turns(&interrupted)[0].fold_resume(&interrupted),
            Some(TurnFoldResume::End(3))
        );

        // 4. Bare user turn with no process messages yet is not foldable.
        let bare = vec![msg(AiRole::User, "Hi", None)];
        assert_eq!(turns(&bare)[0].fold_resume(&bare), None);

        // 5. Final answer with embedded reasoning folds to Answer(1).
        let mut embedded_reasoning = msg(AiRole::Assistant, "Hello", None);
        embedded_reasoning.reasoning_content = Some("step-by-step".into());
        let with_reasoning = vec![msg(AiRole::User, "Hi", None), embedded_reasoning];
        assert_eq!(
            turns(&with_reasoning)[0].fold_resume(&with_reasoning),
            Some(TurnFoldResume::Answer(1))
        );

        // 6. Native tool-call crash (ending at tool_calls, Tool result, or empty reply) folds to End.
        let mut tool_carrier = msg(AiRole::Assistant, "", None);
        tool_carrier.tool_calls = Some(vec![ToolCall {
            id: "call_1".into(),
            name: "read_file".into(),
            arguments: r#"{"path":"README.md"}"#.into(),
            execution_duration_ms: None,
        }]);
        let mid_tool_call = vec![msg(AiRole::User, "Hi", None), tool_carrier.clone()];
        assert_eq!(
            turns(&mid_tool_call)[0].fold_resume(&mid_tool_call),
            Some(TurnFoldResume::End(2))
        );

        let mut tool_result = msg(AiRole::Tool, "README body", None);
        tool_result.tool_call_id = Some("call_1".into());
        let after_tool_result = vec![msg(AiRole::User, "Hi", None), tool_carrier, tool_result];
        assert_eq!(
            turns(&after_tool_result)[0].fold_resume(&after_tool_result),
            Some(TurnFoldResume::End(3))
        );

        let empty_reply = vec![
            msg(AiRole::User, "Hi", None),
            msg(AiRole::Assistant, "", None),
        ];
        assert_eq!(
            turns(&empty_reply)[0].fold_resume(&empty_reply),
            None,
            "an empty failed reply has nothing to fold and must not show an empty Activity toggle"
        );
    }
}
