//! Personal assistant commands. Only event reads are retried after a disconnect.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use clap::{Args, Subcommand};
use reqwest::blocking::Client;
use serde_json::{Value, json};
use teshi_agent_daemon::{
    AgentDaemonManifest, agent_daemon_dir, ensure_agent_daemon, load_manifest,
};

#[derive(Debug, Args)]
pub struct Target {
    /// Address a specific session by ID or project alias
    #[arg(long, conflicts_with = "coordinator")]
    session: Option<String>,
    /// Use the default coordinator
    #[arg(long)]
    coordinator: bool,
}

#[derive(Debug, Subcommand)]
pub enum AgentCommand {
    /// List active sessions and outstanding approvals
    Status {
        /// Print a compact JSON object
        #[arg(long)]
        json: bool,
    },
    /// Read a conversation, including its current partial reply
    History {
        #[command(flatten)]
        target: Target,
        #[arg(long)]
        json: bool,
    },
    /// Send a prompt. Steer cancels the current turn before sending the correction
    Send {
        #[command(flatten)]
        target: Target,
        #[arg(long)]
        text: String,
        /// Attach a local image. May be repeated
        #[arg(long, value_name = "PATH")]
        image: Vec<PathBuf>,
        #[arg(long, default_value = "queue", value_parser = ["queue", "steer"])]
        mode: String,
    },
    /// Answer a pending approval by its short numeric ID
    Approve {
        #[arg(value_parser = approval_id)]
        id: u64,
        /// Reject this response if the daemon restarted after the request
        #[arg(long)]
        epoch: Option<String>,
        #[arg(long, required_unless_present = "deny", conflicts_with = "deny")]
        allow: bool,
        #[arg(long)]
        deny: bool,
    },
    /// Cancel a specific session, or the sole active task
    Stop {
        #[arg(long)]
        session: Option<String>,
    },
    /// Cancel any active turn and immediately send the front queued prompt
    Now {
        #[arg(long)]
        session: Option<String>,
    },
    /// Follow completion, failure, progress and approval notifications
    Events {
        #[arg(long, default_value = "digest", value_parser = ["digest"])]
        mode: String,
        #[arg(long, default_value_t = 0)]
        since_seq: u64,
        /// Daemon epoch corresponding to --since-seq
        #[arg(long)]
        epoch: Option<String>,
        /// Print one JSON object per line
        #[arg(long)]
        jsonl: bool,
        /// Read one batch and exit
        #[arg(long)]
        once: bool,
    },
    /// Issue a scoped IM credential. The destination must not exist
    Channel {
        #[arg(long, value_name = "FILE")]
        output: PathBuf,
        /// Permit remote file change approvals
        #[arg(long)]
        allow_approvals: bool,
        /// Permit remote command approvals
        #[arg(long)]
        allow_commands: bool,
        /// Include assistant output summaries in remote notifications
        #[arg(long)]
        include_summaries: bool,
        /// Permit remote read-only access to sanitized conversation history
        #[arg(long)]
        allow_history: bool,
        /// Permit remote commands to open registered project sessions automatically
        #[arg(long)]
        allow_open_project: bool,
        /// Permit remote image attachments
        #[arg(long)]
        allow_images: bool,
        /// Permit remote session lifecycle management (settle, rename, close)
        #[arg(long)]
        allow_session_manage: bool,
    },
}

fn approval_id(raw: &str) -> Result<u64, String> {
    raw.strip_prefix('#')
        .unwrap_or(raw)
        .parse::<u64>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| "expected a positive approval ID (e.g. 12)".to_string())
}

struct Api {
    client: Client,
    manifest: AgentDaemonManifest,
}

impl Api {
    fn connect() -> Result<Self> {
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(30))
            .build()?;
        let manifest = ensure_agent_daemon(&agent_daemon_dir()?)?.manifest;
        Ok(Self { client, manifest })
    }

    fn post(&self, request: &Value) -> Result<Value> {
        let url = format!("http://127.0.0.1:{}/api/v1/agent", self.manifest.port);
        let response = self
            .client
            .post(url)
            .bearer_auth(&self.manifest.token)
            .json(request)
            .send()
            .context("contact personal assistant")?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            bail!("agent endpoint not found. Check the running daemon version and session ID");
        }
        let reply: Value = response
            .json()
            .with_context(|| format!("invalid agent reply ({status})"))?;
        if !status.is_success() {
            let error = reply["error"].as_str().unwrap_or("agent request failed");
            if let Some(id) = reply["operation_id"].as_str() {
                bail!("{status}: {error} [diagnostics {id}]");
            }
            bail!("{status}: {error}");
        }
        Ok(reply)
    }

    fn follow(
        mut self,
        mut since: u64,
        mut epoch: Option<String>,
        jsonl: bool,
        once: bool,
    ) -> Result<()> {
        let mut disconnected = false;
        loop {
            let reply = self.post(&json!({"op":"events","since":since,"epoch":epoch}));
            let batch = match reply {
                Ok(batch) => batch,
                Err(error)
                    if !once
                        && error.downcast_ref::<reqwest::Error>().is_some_and(|e| {
                            e.is_connect() || e.is_timeout() || e.is_body() || e.is_request()
                        }) =>
                {
                    if !disconnected {
                        eprintln!("Agent daemon disconnected. Waiting for it to return…");
                        disconnected = true;
                    }
                    std::thread::sleep(Duration::from_secs(1));
                    if let Some(manifest) = load_manifest(&agent_daemon_dir()?) {
                        self.manifest = manifest;
                    }
                    continue;
                }
                Err(error) => return Err(error),
            };
            disconnected = false;
            if batch["gap"] == true {
                eprintln!(
                    "Event history has a gap. Check 'teshi agent status' and 'teshi agent history'."
                );
            }
            let events = batch["events"]
                .as_array()
                .context("missing digest events")?;
            {
                let mut out = io::stdout().lock();
                for event in events {
                    if jsonl {
                        let mut event = event.clone();
                        event["epoch"] = batch["epoch"].clone();
                        writeln!(out, "{event}")?;
                    } else {
                        writeln!(
                            out,
                            "[{}] {}",
                            event["kind"].as_str().unwrap_or("event"),
                            event["text"].as_str().unwrap_or_default()
                        )?;
                    }
                }
                out.flush()?;
            }
            if once {
                return Ok(());
            }
            since = batch["seq"]
                .as_u64()
                .context("missing digest sequence number")?;
            epoch = Some(
                batch["epoch"]
                    .as_str()
                    .context("missing daemon epoch")?
                    .to_owned(),
            );
            std::thread::sleep(Duration::from_millis(750));
        }
    }
}

fn send_request(target: Target, text: String, image: Vec<PathBuf>, mode: String) -> Result<Value> {
    ensure!(!text.trim().is_empty() || !image.is_empty(), "empty prompt");
    ensure!(image.len() <= 4, "at most 4 images per turn");
    let images = image
        .iter()
        .map(|path| {
            let prepared = crate::chat_images::prepare_for_agent(path)?;
            Ok(json!({
                "media_type": prepared.media_type,
                "data_base64": STANDARD.encode(prepared.data)
            }))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({"op":"send", "session":target.session, "text":text, "images":images, "mode":mode}))
}

pub fn run(command: AgentCommand) -> Result<()> {
    let mut compact = true;
    let request = match command {
        AgentCommand::Status { json } => {
            compact = json;
            json!({"op":"status"})
        }
        AgentCommand::History { target, json } => {
            compact = json;
            json!({"op":"history","session":target.session})
        }
        AgentCommand::Send {
            target,
            text,
            image,
            mode,
        } => {
            use teshi_core::diagnostics::{Entry, Operation};
            let op = Operation::new(Entry::Cli, false);
            op.record(
                "cli",
                "received",
                "ok",
                json!({"attachment_count":image.len()}),
            );
            let payload = send_request(target, text, image, mode);
            op.record(
                "cli",
                "prepare",
                if payload.is_ok() { "ok" } else { "failed" },
                Value::Null,
            );
            let mut payload = payload
                .with_context(|| format!("prepare send [diagnostics {}]", op.operation_id))?;
            payload["operation_id"] = json!(op.operation_id);
            payload
        }
        AgentCommand::Approve {
            id, allow, epoch, ..
        } => {
            json!({"op":"approve","id":id,"allow":allow,"epoch":epoch})
        }
        AgentCommand::Stop { session } => json!({"op":"stop","session":session}),
        AgentCommand::Now { session } => json!({"op":"send_queued_now","session":session}),
        AgentCommand::Events {
            since_seq,
            epoch,
            jsonl,
            once,
            ..
        } => return Api::connect()?.follow(since_seq, epoch, jsonl, once),
        AgentCommand::Channel {
            output,
            allow_approvals,
            allow_commands,
            include_summaries,
            allow_history,
            allow_open_project,
            allow_images,
            allow_session_manage,
        } => {
            let mut file = private_output(&output)?;
            let reply = Api::connect()?.post(&json!({
                "op": "channel",
                "allow": allow_approvals,
                "allow_commands": allow_commands,
                "include_summaries": include_summaries,
                "allow_history": allow_history,
                "allow_open_projects": allow_open_project,
                "allow_images": allow_images,
                "allow_session_manage": allow_session_manage,
            }))?;
            let port = reply["port"].as_u64().context("missing channel port")?;
            let token = reply["token"].as_str().context("missing channel token")?;
            serde_json::to_writer(&mut file, &json!({"port":port,"token":token}))?;
            file.as_file().sync_all()?;
            file.persist_noclobber(&output)
                .context("save channel credential")?;
            return Ok(());
        }
    };
    let reply = Api::connect()?.post(&request)?;
    if compact {
        println!("{reply}");
    } else {
        println!("{reply:#}");
    }
    Ok(())
}

fn private_output(output: &Path) -> Result<tempfile::NamedTempFile> {
    ensure!(
        !output.try_exists()?,
        "refusing to overwrite {}",
        output.display()
    );
    let dir = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    // Create the private file *before* requesting a channel token.
    #[cfg(not(windows))]
    let file = tempfile::NamedTempFile::new_in(dir);
    #[cfg(windows)]
    let file = tempfile::Builder::new().make_in(dir, create_owner_only);
    file.context("prepare channel credential")
}

#[cfg(windows)]
fn create_owner_only(path: &Path) -> io::Result<std::fs::File> {
    use std::os::windows::{ffi::OsStrExt, io::FromRawHandle};
    use std::ptr::null_mut;
    use windows_sys::Win32::{
        Foundation::{GENERIC_WRITE, INVALID_HANDLE_VALUE, LocalFree},
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            },
            SECURITY_ATTRIBUTES,
        },
        Storage::FileSystem::{
            CREATE_NEW, CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_DELETE, FILE_SHARE_WRITE,
        },
    };
    let path: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    // Protected DACL, with full access granted to the owner only.
    let sddl = windows_sys::w!("D:P(A;;FA;;;OW)");
    let mut attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: null_mut(),
        bInheritHandle: 0,
    };
    // SAFETY: both UTF-16 strings remain NUL-terminated and alive during the calls.
    // The descriptor is released after CreateFileW. File takes ownership of a valid handle.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl,
            SDDL_REVISION_1,
            &mut attributes.lpSecurityDescriptor,
            null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let handle = CreateFileW(
            path.as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_DELETE | FILE_SHARE_WRITE,
            &attributes,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        );
        let result = if handle == INVALID_HANDLE_VALUE {
            Err(io::Error::last_os_error())
        } else {
            Ok(std::fs::File::from_raw_handle(handle))
        };
        LocalFree(attributes.lpSecurityDescriptor);
        result
    }
}

/// Open the personal assistant on the user daemon without starting a project daemon.
///
/// # Errors
/// Returns an error if the Web bundle, daemon or default browser is unavailable.
pub fn launch_agent_web(dist: Option<PathBuf>, no_open: bool) -> Result<()> {
    let dist = assistant_dist(dist)?;
    let api = Api::connect()?;
    let reply = api.post(&json!({"op":"web", "dist":dist}))?;
    let url = reply["url"].as_str().context("missing assistant URL")?;
    let prefix = format!("http://127.0.0.1:{}/assistant/#ticket=", api.manifest.port);
    ensure!(
        url.strip_prefix(&prefix)
            .is_some_and(|ticket| !ticket.is_empty()
                && ticket
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))),
        "invalid assistant launch URL"
    );
    if no_open {
        println!("{url}");
    } else {
        webbrowser::open(url).context("open browser for personal assistant")?;
    }
    Ok(())
}

fn assistant_dist(dist: Option<PathBuf>) -> Result<PathBuf> {
    // Never choose executable Web content from an arbitrary project's working directory.
    let path = if let Some(path) = dist {
        path
    } else {
        let exe = std::env::current_exe()?;
        let bin = exe.parent().context("cannot resolve teshi installation")?;
        let adjacent = bin.join("teshi-web/dist");
        if adjacent.join("index.html").is_file() {
            adjacent
        } else {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/teshi-web/dist")
        }
    };
    ensure!(
        path.join("index.html").is_file(),
        "GPUI WASM dist not found. Build it with scripts/build-teshi-web.sh or pass --dist PATH"
    );
    path.canonicalize()
        .context("resolve assistant Web distribution")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{Cli, Command};
    use clap::Parser;

    fn parse(args: &[&str]) -> Result<AgentCommand, clap::Error> {
        let cli = Cli::try_parse_from(["teshi", "agent"].into_iter().chain(args.iter().copied()))?;
        let Some(Command::Agent { action }) = cli.command else {
            panic!("unexpected subcommand")
        };
        Ok(action)
    }

    #[test]
    fn send_defaults_to_coordinator_and_preserves_explicit_target() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("example.png");
        image::RgbImage::new(2, 2).save(&file).unwrap();
        let AgentCommand::Send {
            target,
            text,
            image,
            mode,
        } = parse(&[
            "send",
            "--text",
            "check this",
            "--image",
            file.to_str().unwrap(),
        ])
        .unwrap()
        else {
            panic!()
        };
        let payload = send_request(target, text, image, mode).unwrap();
        assert_eq!(payload["mode"], "queue");
        assert!(payload["session"].is_null());
        assert_eq!(payload["images"][0]["media_type"], "image/png");
        assert_eq!(
            STANDARD
                .decode(payload["images"][0]["data_base64"].as_str().unwrap())
                .unwrap(),
            std::fs::read(&file).unwrap()
        );
        let AgentCommand::Send {
            target,
            text,
            image,
            mode,
        } = parse(&[
            "send",
            "--text",
            "stop",
            "--session",
            "payments",
            "--mode",
            "steer",
        ])
        .unwrap()
        else {
            panic!()
        };
        let payload = send_request(target, text, image, mode).unwrap();
        assert_eq!(payload["session"], "payments");
        assert_eq!(payload["mode"], "steer");
        assert!(parse(&["send", "--text", "x", "--coordinator", "--session", "a"]).is_err());
        assert!(parse(&["send", "--text", "x", "--mode", "unknown"]).is_err());
    }

    #[test]
    fn approval_requires_one_explicit_choice() {
        assert!(matches!(
            parse(&["approve", "#12", "--allow", "--epoch", "checked"]),
            Ok(AgentCommand::Approve {
                id: 12,
                allow: true,
                epoch: Some(epoch),
                ..
            }) if epoch == "checked"
        ));
        assert!(matches!(
            parse(&["approve", "2", "--deny"]),
            Ok(AgentCommand::Approve {
                id: 2,
                allow: false,
                ..
            })
        ));
        assert!(parse(&["approve", "12"]).is_err());
        assert!(parse(&["approve", "12", "--allow", "--deny"]).is_err());
        assert!(parse(&["approve", "0", "--allow"]).is_err());
    }

    #[test]
    fn event_cursor_supports_epoch_and_single_batch() {
        assert!(
            matches!(parse(&["events","--mode","digest","--since-seq","42","--epoch","abc","--jsonl","--once"]),
            Ok(AgentCommand::Events { since_seq:42, epoch:Some(e), jsonl:true, once:true, .. }) if e=="abc")
        );
        assert!(parse(&["events", "--mode", "full"]).is_err());
        assert!(parse(&["status", "--json"]).is_ok());
        assert!(parse(&["history", "--session", "payments"]).is_ok());
        assert!(parse(&["stop"]).is_ok());
        assert!(parse(&["now"]).is_ok());
        assert!(matches!(
            parse(&["now", "--session", "payments"]),
            Ok(AgentCommand::Now { session: Some(s) }) if s == "payments"
        ));
    }

    #[test]
    fn channel_defaults_to_restricted_access_and_never_replaces_existing_credentials() {
        assert!(matches!(
            parse(&["channel", "--output", "credentials"]),
            Ok(AgentCommand::Channel {
                allow_approvals: false,
                allow_commands: false,
                include_summaries: false,
                allow_history: false,
                allow_open_project: false,
                allow_images: false,
                allow_session_manage: false,
                ..
            })
        ));
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("remote.json");
        let mut file = private_output(&output).unwrap();
        file.write_all(b"test-channel").unwrap();
        file.persist_noclobber(&output).unwrap();
        assert!(private_output(&output).is_err());
        assert_eq!(std::fs::read(&output).unwrap(), b"test-channel");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&output).unwrap().permissions().mode() & 0o077,
                0
            );
        }
    }
}
