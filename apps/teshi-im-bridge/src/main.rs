//! Poll a direct-message adapter and deliver remote-scoped Teshi digests.
mod adapter;

use anyhow::{Context, Result, bail, ensure};
use clap::Parser;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::runtime::Runtime;

#[derive(Parser)]
#[command(version, about)]
struct Options {
    /// JSON configuration containing two adapter commands and one trusted direct chat.
    #[arg(long)]
    config: PathBuf,
    /// Run a single poll cycle. The first poll only establishes cursors.
    #[arg(long)]
    once: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    channel: PathBuf,
    state: PathBuf,
    owner: String,
    thread: String,
    pull: Vec<String>,
    send: Vec<String>,
    #[serde(default = "default_interval")]
    poll_seconds: u64,
}

fn default_interval() -> u64 {
    3
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Channel {
    port: u16,
    token: String,
}

#[derive(Serialize, Deserialize)]
struct State {
    account: String,
    cursor: String,
    processed: BTreeSet<String>,
    epoch: String,
    seq: u64,
    session: Option<String>,
    // Never alias a stale mobile approval number to a new daemon decision.
    approval_ids: BTreeMap<u64, u64>,
    last_mobile_id: u64,
    pending: Option<Reply>,
}

#[derive(Serialize, Deserialize)]
struct Reply {
    id: String,
    text: String,
}

#[derive(Deserialize)]
struct Page {
    epoch: String,
    seq: u64,
    gap: bool,
    events: Vec<Event>,
}

#[derive(Deserialize)]
struct Event {
    seq: u64,
    kind: String,
    text: String,
    id: Option<u64>,
}

#[derive(Deserialize)]
struct Status {
    epoch: String,
    seq: u64,
    #[serde(default)]
    projects: Vec<String>,
    sessions: Vec<Session>,
    approvals: Vec<Approval>,
}

#[derive(Deserialize)]
struct Session {
    id: String,
    alias: Option<String>,
    status: String,
    queued_count: usize,
    #[serde(default)]
    settled: bool,
    #[serde(default)]
    tool_status: Option<String>,
    #[serde(default)]
    task_elapsed_ms: u64,
    #[serde(default)]
    last_error: Option<String>,
    #[serde(default)]
    approval_mode: Option<String>,
    #[serde(default)]
    has_project: Option<bool>,
    #[serde(default)]
    diagnostic_operation_id: Option<Value>,
}

#[derive(Deserialize)]
struct ApprovalOption {
    id: String,
    label: String,
    #[serde(default)]
    #[allow(dead_code)]
    kind: Option<String>,
}

#[derive(Deserialize)]
struct Approval {
    id: u64,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    alias: Option<String>,
    description: String,
    #[serde(default)]
    options: Vec<ApprovalOption>,
}

fn is_active_status(status: &str) -> bool {
    matches!(
        status,
        "connecting"
            | "running"
            | "waiting_for_permission"
            | "waiting_for_file_approval"
            | "waiting_for_host_tool"
    )
}

fn format_elapsed(ms: u64) -> Option<String> {
    let secs = ms / 1000;
    if secs == 0 {
        return None;
    }
    if secs < 60 {
        Some(format!("{secs}s"))
    } else if secs < 3600 {
        Some(format!("{}m{}s", secs / 60, secs % 60))
    } else {
        Some(format!("{}h{}m", secs / 3600, (secs % 3600) / 60))
    }
}

fn help_text() -> String {
    [
        "Commands:",
        "/status — sessions, approvals, projects",
        "/use <alias|auto> — pin session or coordinator",
        "/ok <#> [option_id] | /no <#> [option_id] — respond to approval",
        "/history [alias|limit] — recent sanitized history",
        "/queue [alias] — show queued prompts",
        "/pop [alias] — remove last queued prompt",
        "/clear [alias] — clear queued prompts",
        "/now [alias] — run front queued prompt now",
        "/steer <text> — interrupt and send immediately",
        "/stop [alias] — cancel active turn",
        "/settle [alias] — archive session",
        "/unsettle <alias> — restore archived session",
        "/rename [@alias] <title> — rename session",
        "/close [alias] — close idle session",
        "/help — show this list",
    ]
    .join("\n")
}

struct Bridge {
    config: Config,
    http: Client,
    runtime: Runtime,
}

fn fingerprint(parts: &[&str]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part.as_bytes());
    }
    format!("{:x}", hash.finalize())
}

// The daemon's channel policy is authoritative. With summaries explicitly
// enabled, also drop obvious credential-bearing messages and local media links.
fn mobile_text(text: &str) -> String {
    let normalized = text.to_ascii_lowercase();
    if [
        "```",
        "teshi-image://",
        "file://",
        "data:image/",
        "private key-----",
        "authorization:",
        "bearer ",
        "password=",
        "token=",
        "api_key=",
        "api-key:",
        "sk-proj-",
        "ghp_",
    ]
    .iter()
    .any(|marker| normalized.contains(marker))
    {
        return "Details withheld. Review this update in Teshi.".to_owned();
    }
    let mut chars = text.chars().filter(|c| !c.is_control() || *c == '\n');
    let mut message: String = chars.by_ref().take(1200).collect();
    if chars.next().is_some() {
        message.push('…');
    }
    message
}

fn save(path: &Path, state: &State) -> Result<()> {
    let parent = path.parent().context("missing state parent")?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer(&mut temp, state)?;
    temp.flush()?;
    temp.as_file().sync_all()?;
    temp.persist(path)?;
    #[cfg(unix)]
    fs::File::open(parent)?.sync_all()?;
    Ok(())
}

impl State {
    fn mobile_id(&mut self, id: u64) -> Result<u64> {
        if let Some(&number) = self.approval_ids.get(&id) {
            return Ok(number);
        }
        self.last_mobile_id = self
            .last_mobile_id
            .checked_add(1)
            .context("approval counter exhausted")?
            .max(id);
        self.approval_ids.insert(id, self.last_mobile_id);
        Ok(self.last_mobile_id)
    }

    fn format_status(&mut self, status: Status) -> Result<String> {
        ensure!(
            status.epoch == self.epoch,
            "daemon changed during status request"
        );
        let active_sessions: Vec<&Session> =
            status.sessions.iter().filter(|s| !s.settled).collect();
        let settled_count = status.sessions.len().saturating_sub(active_sessions.len());
        let mut lines = vec![format!(
            "{} sessions, {} approvals",
            active_sessions.len(),
            status.approvals.len()
        )];
        self.approval_ids
            .retain(|id, _| status.approvals.iter().any(|a| a.id == *id));
        for approval in status.approvals {
            let number = self.mobile_id(approval.id)?;
            let mut tags = Vec::new();
            if let Some(alias) = approval.alias.as_deref().filter(|s| !s.is_empty()) {
                tags.push(alias);
            }
            if let Some(kind) = approval.kind.as_deref().filter(|s| !s.is_empty()) {
                tags.push(kind);
            }
            if tags.is_empty() {
                lines.push(format!("#{number} {}", approval.description));
            } else {
                lines.push(format!(
                    "#{number} [{}] {}",
                    tags.join("/"),
                    approval.description
                ));
            }
            if !approval.options.is_empty() {
                let opts = approval
                    .options
                    .iter()
                    .map(|o| format!("{} ({})", o.id, o.label))
                    .collect::<Vec<_>>()
                    .join(", ");
                lines.push(format!("  options: {opts}"));
            }
        }
        for session in active_sessions {
            let alias = session.alias.as_deref().unwrap_or("Session");
            let mut parts = vec![alias.to_owned(), session.status.clone()];
            if is_active_status(&session.status)
                && let Some(elapsed) = format_elapsed(session.task_elapsed_ms)
            {
                parts.push(elapsed);
            }
            parts.push(format!("{} queued", session.queued_count));
            let mut line = parts.join(" · ");
            if let Some(tool) = session.tool_status.as_deref().filter(|s| !s.is_empty()) {
                line.push_str(&format!(" · {tool}"));
            }
            if session.status == "error"
                && let Some(err) = session.last_error.as_deref().filter(|s| !s.is_empty())
            {
                line.push_str(&format!(" · {err}"));
            }
            if session.status == "error"
                && let Some(op_id) = session
                    .diagnostic_operation_id
                    .as_ref()
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
            {
                line.push_str(&format!(" (diag {op_id})"));
            }
            if session.has_project == Some(false) {
                line.push_str(" [no project]");
            }
            if let Some(mode) = session.approval_mode.as_deref()
                && !mode.is_empty()
                && !mode.eq_ignore_ascii_case("manual")
            {
                line.push_str(&format!(" [{mode}]"));
            }
            lines.push(line);
        }
        if settled_count > 0 {
            lines.push(format!("{settled_count} settled hidden"));
        }
        if !status.projects.is_empty() {
            lines.push(format!("Projects: {}", status.projects.join(", ")));
        }
        Ok(lines.join("\n"))
    }

    fn command(&self, text: &str) -> Result<Value> {
        let text = text.trim();
        ensure!(
            !text.is_empty() && text.len() <= 16_384,
            "invalid message length"
        );
        let (name, arg) = text
            .split_once(char::is_whitespace)
            .map_or((text, ""), |(k, v)| (k, v.trim()));
        let mut request = match name {
            "/help" if arg.is_empty() => json!({"op":"help"}),
            "/status" if arg.is_empty() => json!({"op":"status"}),
            "/use" if !arg.is_empty() => json!({"op":"use","alias":arg}),
            "/history" => {
                let mut req = json!({"op":"history"});
                if !arg.is_empty() {
                    if let Ok(limit) = arg.parse::<usize>() {
                        req["limit"] = json!(limit.clamp(1, 30));
                    } else {
                        req["session"] = json!(arg);
                    }
                }
                req
            }
            "/queue" => json!({"op":"queue"}),
            "/pop" => json!({"op":"pop_queue"}),
            "/clear" => json!({"op":"clear_queue"}),
            "/settle" => json!({"op":"set_settled","settled":true}),
            "/unsettle" if !arg.is_empty() => json!({"op":"set_settled","settled":false}),
            "/close" => json!({"op":"close_session"}),
            "/rename" if !arg.is_empty() => {
                if let Some(mention) = arg.strip_prefix('@') {
                    let (alias, title) = mention
                        .split_once(char::is_whitespace)
                        .map_or((mention, ""), |(a, t)| (a, t.trim()));
                    ensure!(!alias.is_empty(), "missing session alias");
                    json!({"op":"rename_session","session":alias,"title":title})
                } else {
                    json!({"op":"rename_session","title":arg})
                }
            }
            "/ok" | "/no" => {
                let (num_raw, opt_raw) = arg
                    .split_once(char::is_whitespace)
                    .map_or((arg, ""), |(n, o)| (n, o.trim()));
                let number: u64 = num_raw.trim_start_matches('#').parse()?;
                let (&id, _) = self
                    .approval_ids
                    .iter()
                    .find(|(_, mobile)| **mobile == number)
                    .context("unknown approval")?;
                let mut req = json!({"op":"approve","allow":name=="/ok","id":id});
                if !opt_raw.is_empty() {
                    req["option_id"] = json!(opt_raw);
                }
                req
            }
            "/stop" => json!({"op":"stop"}),
            "/now" => json!({"op":"send_queued_now"}),
            "/steer" if !arg.is_empty() => json!({"op":"send","mode":"steer","text":arg}),
            _ if text.starts_with('/') => bail!("unknown command"),
            _ => json!({"op":"send","mode":"queue","text":text}),
        };
        if matches!(
            request["op"].as_str(),
            Some(
                "send"
                    | "stop"
                    | "send_queued_now"
                    | "queue"
                    | "pop_queue"
                    | "clear_queue"
                    | "set_settled"
                    | "close_session"
            )
        ) {
            if matches!(
                name,
                "/stop"
                    | "/now"
                    | "/queue"
                    | "/pop"
                    | "/clear"
                    | "/settle"
                    | "/unsettle"
                    | "/close"
            ) && !arg.is_empty()
            {
                request["session"] = json!(arg);
            } else if let Some(session) = &self.session {
                request["session"] = json!(session);
            }
        } else if matches!(request["op"].as_str(), Some("history" | "rename_session"))
            && request.get("session").is_none()
            && let Some(session) = &self.session
        {
            request["session"] = json!(session);
        }
        Ok(request)
    }
}

impl Bridge {
    fn call(&self, body: &Value) -> Result<Value> {
        // Read a freshly issued channel file after a restart. Refuse full
        // daemon manifests and never follow redirects or system proxies.
        let channel: Channel = serde_json::from_slice(&fs::read(&self.config.channel)?)?;
        ensure!(
            channel.port != 0 && !channel.token.is_empty(),
            "invalid channel"
        );
        let response = self
            .http
            .post(format!("http://127.0.0.1:{}/api/v1/agent", channel.port))
            .bearer_auth(channel.token)
            .json(body)
            .send()?
            .error_for_status()?;
        Ok(response.json()?)
    }

    fn status(&self) -> Result<Status> {
        Ok(serde_json::from_value(self.call(&json!({"op":"status"}))?)?)
    }

    fn pull(&self, cursor: Option<&str>) -> Result<adapter::Batch> {
        let out = self.runtime.block_on(adapter::invoke(
            &self.config.pull,
            &json!({
                "thread":self.config.thread, "cursor":cursor
            }),
        ))?;
        let batch: adapter::Batch =
            serde_json::from_slice(&out).context("invalid pull response")?;
        ensure!(
            !batch.cursor.is_empty() && batch.cursor.len() <= 4096,
            "invalid IM cursor"
        );
        ensure!(
            cursor.is_some() || batch.messages.is_empty(),
            "initial pull must only return the current high-water cursor"
        );
        Ok(batch)
    }

    fn deliver(&self, id: &str, text: &str) -> Result<()> {
        let message = mobile_text(text);
        ensure!(!message.trim().is_empty(), "empty IM reply");
        self.runtime.block_on(adapter::invoke(
            &self.config.send,
            &json!({
                "recipient":self.config.owner, "thread":self.config.thread,
                "delivery_id":id, "text":message
            }),
        ))?;
        Ok(())
    }

    fn flush(&self, state: &mut State) -> Result<()> {
        if let Some(reply) = &state.pending {
            self.deliver(&reply.id, &reply.text)?;
            state.pending = None;
            save(&self.config.state, state)?;
        }
        Ok(())
    }

    fn dispatch(&self, state: &mut State, mut request: Value, key: &str) -> Result<String> {
        let action = request["op"].as_str().context("missing op")?.to_owned();
        if action == "help" {
            return Ok(help_text());
        }
        if action == "status" {
            return state.format_status(self.status()?);
        }
        if action == "queue" {
            let result = self.call(&request)?;
            return Ok(format_queue_reply(&result));
        }
        if action == "history" {
            let result = self.call(&request)?;
            return Ok(format_history_reply(&result, 1200));
        }
        if action == "use" {
            let alias = request["alias"].as_str().context("missing alias")?;
            if alias == "auto" {
                state.session = None;
                return Ok("Coordinator selected.".into());
            }
            let status = self.status()?;
            ensure!(
                status.epoch == state.epoch,
                "daemon changed during project selection"
            );
            let mut matches = status.sessions.into_iter().filter(|s| {
                !s.settled
                    && s.alias
                        .as_deref()
                        .is_some_and(|a| a.eq_ignore_ascii_case(alias))
            });
            let Some(session) = matches.next().filter(|_| matches.next().is_none()) else {
                return Ok("Project missing or ambiguous. Check /status.".into());
            };
            // Keep the selected session fixed even if a project alias moves.
            state.session = Some(session.id);
            return Ok(format!("Selected {alias}."));
        }
        request["request_id"] = json!(key);
        request["epoch"] = json!(state.epoch);
        let result = self.call(&request)?;
        if action == "approve" {
            if let Some(id) = request["id"].as_u64() {
                state.approval_ids.remove(&id);
            }
            return Ok("Decision recorded.".into());
        }
        if action == "stop" {
            return Ok("Stop requested.".into());
        }
        Ok(result["text"]
            .as_str()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or("Request accepted.")
            .to_owned())
    }

    fn inbound(&self, state: &mut State) -> Result<()> {
        let batch = self.pull(Some(&state.cursor))?;
        for msg in batch.messages {
            if msg.direction != "inbound"
                || msg.sender != self.config.owner
                || msg.thread != self.config.thread
            {
                continue;
            }
            ensure!(!msg.message_id.trim().is_empty(), "missing message ID");
            let key = fingerprint(&[&state.account, &msg.message_id]);
            if !state.processed.insert(key.clone()) {
                continue;
            }
            // Reserve before any side effect. A crash in the unknown outcome
            // window must never replay a command or an approval.
            state.pending = Some(Reply {
                id: key.clone(),
                text: "Delivery uncertain. Check /status before sending another request.".into(),
            });
            save(&self.config.state, state)?;
            let response = match state.command(&msg.text) {
                Err(_) => "Invalid command or expired approval. Check /status.".to_owned(),
                Ok(request) => match self.dispatch(state, request, &key) {
                    Ok(reply) => reply,
                    Err(error) => {
                        eprintln!("Command failed: {error}");
                        "Request denied or uncertain. Check /status.".into()
                    }
                },
            };
            state.pending = Some(Reply {
                id: key,
                text: mobile_text(&response),
            });
            save(&self.config.state, state)?;
            self.flush(state)?;
        }
        if state.cursor != batch.cursor {
            state.cursor = batch.cursor;
            save(&self.config.state, state)?;
        }
        Ok(())
    }

    fn outbound(&self, state: &mut State) -> Result<()> {
        let page: Page = serde_json::from_value(self.call(&json!({
            "op":"events","since":state.seq,"epoch":state.epoch
        }))?)?;
        let restarted = state.epoch != page.epoch;
        if restarted || page.gap {
            let key = fingerprint(&["gap", &state.account, &page.epoch, &state.seq.to_string()]);
            self.deliver(
                &key,
                "Daemon restarted or event history expired. Some notifications may be missing. Check /status.",
            )?;
            if restarted {
                state.epoch = page.epoch;
                state.seq = 0;
                state.session = None;
                state.approval_ids.clear();
                save(&self.config.state, state)?;
            }
        }
        ensure!(page.seq >= state.seq, "daemon sequence regressed");
        for event in page.events {
            if event.seq <= state.seq {
                continue;
            }
            ensure!(event.seq <= page.seq, "invalid event cursor");
            let delivery = fingerprint(&[
                "event",
                &state.account,
                &state.epoch,
                &event.seq.to_string(),
            ]);
            let message = if event.kind.to_ascii_lowercase().contains("approval") {
                if let Some(id) = event.id {
                    let number = state.mobile_id(id)?;
                    let detail = strip_daemon_approval_id(event.text.trim());
                    if detail.is_empty() || detail == "review" {
                        format!(
                            "Approval #{number} requested. Review /status, then /ok {number} or /no {number}."
                        )
                    } else {
                        format!("Approval #{number}: {detail}\nReply /ok {number} or /no {number}.")
                    }
                } else {
                    "Approval requested. Review /status.".into()
                }
            } else if event.text.trim().is_empty() {
                event.kind
            } else {
                event.text
            };
            self.deliver(&delivery, &message)?;
            state.seq = event.seq;
            save(&self.config.state, state)?;
        }
        if state.seq != page.seq {
            state.seq = page.seq;
            save(&self.config.state, state)?;
        }
        Ok(())
    }

    fn tick(&self) -> Result<()> {
        let account = fingerprint(&[&self.config.owner, &self.config.thread]);
        // Reload after each poll so failed disk writes cannot advance in-memory cursors.
        let mut state: State = match fs::read(&self.config.state) {
            Ok(bytes) => serde_json::from_slice(&bytes).context("invalid bridge state")?,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                let status = self.status()?;
                let batch = self.pull(None)?;
                return save(
                    &self.config.state,
                    &State {
                        account,
                        cursor: batch.cursor,
                        processed: BTreeSet::new(),
                        epoch: status.epoch,
                        seq: status.seq,
                        session: None,
                        approval_ids: BTreeMap::new(),
                        last_mobile_id: 0,
                        pending: None,
                    },
                );
            }
            Err(e) => return Err(e.into()),
        };
        ensure!(
            state.account == account,
            "state belongs to another IM account or thread"
        );
        self.flush(&mut state)?;
        self.outbound(&mut state)?;
        self.inbound(&mut state)
    }
}

/// Strips any daemon-local `#<digits> ` prefix (either at the start or right
/// after a leading `[alias] `) so mobile notifications show only the bridge's
/// monotonic mobile approval number.
fn strip_daemon_approval_id(detail: &str) -> String {
    fn strip_hash(s: &str) -> &str {
        if let Some(rest) = s.strip_prefix('#') {
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            if digits > 0 {
                return rest[digits..].trim_start();
            }
        }
        s
    }
    if let Some(end) = detail
        .strip_prefix('[')
        .and_then(|rest| rest.find(']').map(|idx| idx + 1))
    {
        let alias = &detail[..=end];
        let body = strip_hash(detail[end + 1..].trim_start());
        if body.is_empty() {
            alias.to_owned()
        } else {
            format!("{alias} {body}")
        }
    } else {
        strip_hash(detail).to_owned()
    }
}

fn format_queue_reply(result: &Value) -> String {
    let queues = result["queues"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if queues.is_empty() {
        return "Queue is empty.".into();
    }
    let mut lines = Vec::new();
    for q in queues {
        let alias = q["alias"].as_str().unwrap_or("Session");
        let count = q["count"].as_u64().unwrap_or(0);
        let items = q["items"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        if count == 0 && items.is_empty() {
            lines.push(format!("{alias}: queue is empty."));
            continue;
        }
        lines.push(format!("{alias} ({count} queued):"));
        for (idx, item) in items.iter().enumerate() {
            lines.push(format!(
                "{}. {}",
                idx + 1,
                item.as_str().unwrap_or_default()
            ));
        }
    }
    lines.join("\n")
}

/// Formats `/history` output within `max_chars`, keeping the newest messages
/// and any live `[partial]` response instead of truncating them off the tail.
fn format_history_reply(result: &Value, max_chars: usize) -> String {
    let mut lines = Vec::new();
    if let Some(messages) = result["messages"].as_array() {
        for m in messages {
            let role = m["role"].as_str().unwrap_or("assistant");
            let content = m["content"].as_str().unwrap_or_default();
            if !content.is_empty() {
                lines.push(format!("[{role}] {content}"));
            }
        }
    }
    if let Some(partial) = result["partial_response"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
    {
        lines.push(format!("[partial] {partial}"));
    }
    if lines.is_empty() {
        return "No recent history.".into();
    }
    let total_chars: usize =
        lines.iter().map(|l| l.chars().count()).sum::<usize>() + lines.len().saturating_sub(1);
    if total_chars <= max_chars {
        return lines.join("\n");
    }
    // Budget from newest to oldest so the latest turn and `[partial]` survive.
    let mut kept = Vec::new();
    let mut used = 0_usize;
    let header_reserve = 32_usize;
    let budget = max_chars.saturating_sub(header_reserve);
    for line in lines.iter().rev() {
        let len = line.chars().count();
        let sep = usize::from(!kept.is_empty());
        if used + sep + len <= budget {
            kept.push(line.clone());
            used += sep + len;
        } else if kept.is_empty() {
            let trimmed: String = line.chars().take(budget.saturating_sub(1)).collect();
            kept.push(format!("{trimmed}…"));
            break;
        } else {
            break;
        }
    }
    let omitted = lines.len().saturating_sub(kept.len());
    kept.reverse();
    if omitted > 0 {
        kept.insert(0, format!("({omitted} earlier omitted)"));
    }
    kept.join("\n")
}

fn main() -> Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--update-identity") {
        println!(
            "{}",
            serde_json::to_string(&teshi_core::version::build_identity())?
        );
        return Ok(());
    }
    let options = Options::parse();
    let config: Config = serde_json::from_slice(&fs::read(&options.config)?)?;
    ensure!(
        !config.owner.trim().is_empty() && !config.thread.trim().is_empty(),
        "missing trusted direct chat"
    );
    ensure!(
        (1..=3600).contains(&config.poll_seconds),
        "poll_seconds must be 1 through 3600"
    );
    ensure!(
        config.state.is_absolute()
            && config.channel.is_absolute()
            && config.state != config.channel,
        "state and channel must be distinct absolute paths"
    );
    adapter::validate(&config.pull)?;
    adapter::validate(&config.send)?;
    let lock_path = config.state.with_added_extension("lock");
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)?;
    let mut lock = fd_lock::RwLock::new(file);
    let _guard = lock.try_write().context("another bridge owns this state")?;
    let bridge = Bridge {
        config,
        http: Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(15))
            .build()?,
        runtime: tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?,
    };
    loop {
        let result = bridge.tick();
        if options.once {
            return result;
        }
        if let Err(error) = result {
            eprintln!("Bridge poll failed: {error:#}");
        }
        std::thread::sleep(Duration::from_secs(bridge.config.poll_seconds));
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mobile_output_guard_is_utf8_safe_and_drops_local_links_and_keys() {
        for text in [
            "Authorization: Bearer secret",
            "teshi-image://a.png",
            "```sh",
            "api_key=secret",
        ] {
            assert!(mobile_text(text).contains("withheld"));
        }
        assert_eq!(mobile_text("line\nmore\0"), "line\nmore");
        let large = mobile_text(&"🧪".repeat(1201));
        assert_eq!(large.chars().count(), 1201);
        assert!(large.ends_with('…'));
    }

    #[test]
    fn channel_rejects_full_daemon_manifest() {
        assert!(
            serde_json::from_value::<Channel>(json!({"port": 31000, "token": "full", "pid": 123}))
                .is_err()
        );
    }

    #[test]
    fn format_status_surfaces_rich_states_errors_projects_and_approval_meta() {
        let mut state = State {
            account: "acc".into(),
            cursor: "c".into(),
            processed: BTreeSet::new(),
            epoch: "E".into(),
            seq: 1,
            session: None,
            approval_ids: BTreeMap::new(),
            last_mobile_id: 0,
            pending: None,
        };
        let status: Status = serde_json::from_value(json!({
            "epoch": "E",
            "seq": 1,
            "projects": ["pay", "web"],
            "sessions": [
                {
                    "id": "s1",
                    "alias": "pay",
                    "status": "waiting_for_permission",
                    "queued_count": 2,
                    "settled": false,
                    "tool_status": "Waiting for permission...",
                    "task_elapsed_ms": 65_000,
                    "approval_mode": "Manual",
                    "has_project": true
                },
                {
                    "id": "s2",
                    "alias": "web",
                    "status": "error",
                    "queued_count": 0,
                    "settled": false,
                    "last_error": "connection reset",
                    "approval_mode": "Auto",
                    "has_project": false,
                    "diagnostic_operation_id": "diag-123"
                },
                {
                    "id": "s3",
                    "alias": "old",
                    "status": "idle",
                    "queued_count": 0,
                    "settled": true
                }
            ],
            "approvals": [
                {
                    "id": 7,
                    "kind": "file_change",
                    "alias": "pay",
                    "description": "文件修改 · src/lib.rs"
                },
                {
                    "id": 8,
                    "kind": "permission",
                    "alias": "pay",
                    "description": "ACP 授权 · Allow once / Allow always / Reject",
                    "options": [
                        {"id": "allow_once", "label": "Allow once", "kind": "allow_once"},
                        {"id": "allow_always", "label": "Allow always", "kind": "allow_always"},
                        {"id": "reject_once", "label": "Reject", "kind": "reject_once"}
                    ]
                }
            ]
        }))
        .unwrap();
        let text = state.format_status(status).unwrap();
        assert!(text.contains("2 sessions, 2 approvals"));
        assert!(text.contains("#7 [pay/file_change] 文件修改 · src/lib.rs"));
        assert!(text.contains(
            "options: allow_once (Allow once), allow_always (Allow always), reject_once (Reject)"
        ));
        assert!(text.contains(
            "pay · waiting_for_permission · 1m5s · 2 queued · Waiting for permission..."
        ));
        assert!(
            !text.contains("[Manual]"),
            "standard Manual approval mode must not clutter /status: {text}"
        );
        assert!(text.contains(
            "web · error · 0 queued · connection reset (diag diag-123) [no project] [Auto]"
        ));
        assert!(text.contains("1 settled hidden"));
        assert!(text.contains("Projects: pay, web"));
    }

    #[test]
    fn format_history_prioritizes_newest_messages_and_partial() {
        let messages: Vec<Value> = (1..=10)
            .map(|i| json!({"role": "assistant", "content": format!("turn-{i} {}", "x".repeat(200))}))
            .collect();
        let reply = format_history_reply(
            &json!({"messages": messages, "partial_response": "latest streaming chunk"}),
            1200,
        );
        assert!(reply.chars().count() <= 1200, "{reply}");
        assert!(reply.contains("earlier omitted"), "{reply}");
        assert!(reply.contains("turn-10"), "{reply}");
        assert!(
            reply.contains("[partial] latest streaming chunk"),
            "{reply}"
        );
        assert!(!reply.contains("turn-1 "), "{reply}");
    }

    #[test]
    fn format_queue_handles_empty_targeted_session_and_approval_id_stripping() {
        let empty =
            format_queue_reply(&json!({"queues": [{"alias": "pay", "count": 0, "items": []}]}));
        assert_eq!(empty, "pay: queue is empty.");
        assert_eq!(
            strip_daemon_approval_id("[pay] #1 File edit · src/lib.rs"),
            "[pay] File edit · src/lib.rs"
        );
        assert_eq!(
            strip_daemon_approval_id("#42 Command approval"),
            "Command approval"
        );
    }

    #[test]
    fn mobile_commands_route_queue_history_and_help() {
        let mut approval_ids = BTreeMap::new();
        approval_ids.insert(8, 12);
        let state = State {
            account: "acc".into(),
            cursor: "c".into(),
            processed: BTreeSet::new(),
            epoch: "E".into(),
            seq: 1,
            session: Some("s1".into()),
            approval_ids,
            last_mobile_id: 12,
            pending: None,
        };
        assert_eq!(state.command("/help").unwrap(), json!({"op": "help"}));
        assert_eq!(
            state.command("/queue").unwrap(),
            json!({"op": "queue", "session": "s1"})
        );
        assert_eq!(
            state.command("/queue pay").unwrap(),
            json!({"op": "queue", "session": "pay"})
        );
        assert_eq!(
            state.command("/pop pay").unwrap(),
            json!({"op": "pop_queue", "session": "pay"})
        );
        assert_eq!(
            state.command("/clear").unwrap(),
            json!({"op": "clear_queue", "session": "s1"})
        );
        assert_eq!(
            state.command("/history 5").unwrap(),
            json!({"op": "history", "limit": 5, "session": "s1"})
        );
        assert_eq!(
            state.command("/history web").unwrap(),
            json!({"op": "history", "session": "web"})
        );
        assert_eq!(
            state.command("/settle").unwrap(),
            json!({"op": "set_settled", "settled": true, "session": "s1"})
        );
        assert_eq!(
            state.command("/unsettle pay").unwrap(),
            json!({"op": "set_settled", "settled": false, "session": "pay"})
        );
        assert_eq!(
            state.command("/rename Fix payment").unwrap(),
            json!({"op": "rename_session", "title": "Fix payment", "session": "s1"})
        );
        assert_eq!(
            state.command("/rename @pay Fix payment").unwrap(),
            json!({"op": "rename_session", "session": "pay", "title": "Fix payment"})
        );
        assert_eq!(
            state.command("/close pay").unwrap(),
            json!({"op": "close_session", "session": "pay"})
        );
        assert_eq!(
            state.command("/ok 12 allow_always").unwrap(),
            json!({"op": "approve", "allow": true, "id": 8, "option_id": "allow_always"})
        );
        assert_eq!(
            state.command("/no #12 reject_once").unwrap(),
            json!({"op": "approve", "allow": false, "id": 8, "option_id": "reject_once"})
        );
    }
}
