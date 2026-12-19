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
    sessions: Vec<Session>,
    approvals: Vec<Approval>,
}

#[derive(Deserialize)]
struct Session {
    id: String,
    alias: Option<String>,
    status: String,
    queued_count: usize,
}

#[derive(Deserialize)]
struct Approval {
    id: u64,
    description: String,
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
        let mut lines = vec![format!(
            "{} sessions, {} approvals",
            status.sessions.len(),
            status.approvals.len()
        )];
        self.approval_ids
            .retain(|id, _| status.approvals.iter().any(|a| a.id == *id));
        for approval in status.approvals {
            let number = self.mobile_id(approval.id)?;
            lines.push(format!("#{number} {}", approval.description));
        }
        for session in status.sessions {
            let alias = session.alias.as_deref().unwrap_or("Session");
            lines.push(format!(
                "{alias} · {} · {} queued",
                session.status, session.queued_count
            ));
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
            "/status" if arg.is_empty() => json!({"op":"status"}),
            "/use" if !arg.is_empty() => json!({"op":"use","alias":arg}),
            "/ok" | "/no" => {
                let number: u64 = arg.trim_start_matches('#').parse()?;
                let (&id, _) = self
                    .approval_ids
                    .iter()
                    .find(|(_, mobile)| **mobile == number)
                    .context("unknown approval")?;
                json!({"op":"approve","allow":name=="/ok","id":id})
            }
            "/stop" => json!({"op":"stop"}),
            "/steer" if !arg.is_empty() => json!({"op":"send","mode":"steer","text":arg}),
            _ if text.starts_with('/') => bail!("unknown command"),
            _ => json!({"op":"send","mode":"queue","text":text}),
        };
        if matches!(request["op"].as_str(), Some("send" | "stop")) {
            if name == "/stop" && !arg.is_empty() {
                request["session"] = json!(arg);
            } else if let Some(session) = &self.session {
                request["session"] = json!(session);
            }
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
        if action == "status" {
            return state.format_status(self.status()?);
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
            let mut matches = status
                .sessions
                .into_iter()
                .filter(|s| s.alias.as_deref() == Some(alias));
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
                    format!(
                        "Approval #{number} requested. Review /status, then /ok {number} or /no {number}."
                    )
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

fn main() -> Result<()> {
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
}
