//! Opt-in live end-to-end test driving the real `teshi-im-bridge` executable
//! against an isolated `teshi` agent daemon backed by a local ACP agent.
//!
//! Run with:
//!
//! ```sh
//! cargo build --locked --bin teshi --bin teshi-im-bridge
//! TESHI_LIVE_ACP_PROGRAM=<local-acp-agent> \
//! TESHI_LIVE_ACP_ARGS_JSON='["acp"]' \
//! cargo test --locked -p teshi-cli --test live_acp_im_bridge -- --ignored --nocapture
//! ```

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

struct LiveFixture {
    dir: tempfile::TempDir,
    program: String,
    args_json: String,
    turn_timeout: Duration,
    bridge_bin: PathBuf,
}

impl LiveFixture {
    fn new() -> Self {
        let program = std::env::var("TESHI_LIVE_ACP_PROGRAM").unwrap_or_else(|_| {
            panic!(
                "Set TESHI_LIVE_ACP_PROGRAM=<local-acp-agent> (and optionally \
                 TESHI_LIVE_ACP_ARGS_JSON='[\"acp\"]') to run live IM bridge tests."
            )
        });
        let args_json =
            std::env::var("TESHI_LIVE_ACP_ARGS_JSON").unwrap_or_else(|_| r#"["acp"]"#.to_owned());
        let timeout_secs = std::env::var("TESHI_LIVE_ACP_TIMEOUT_SECS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(120);
        let teshi_bin = PathBuf::from(env!("CARGO_BIN_EXE_teshi"));
        let bridge_bin = std::env::var("TESHI_IM_BRIDGE_BIN")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                let exe = if cfg!(windows) {
                    "teshi-im-bridge.exe"
                } else {
                    "teshi-im-bridge"
                };
                teshi_bin.parent().unwrap().join(exe)
            });
        assert!(
            bridge_bin.is_file(),
            "missing teshi-im-bridge executable at {} (build it with `cargo build --locked --bin teshi-im-bridge` or set TESHI_IM_BRIDGE_BIN)",
            bridge_bin.display()
        );
        Self {
            dir: tempfile::tempdir().unwrap(),
            program,
            args_json,
            turn_timeout: Duration::from_secs(timeout_secs),
            bridge_bin,
        }
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn teshi(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_teshi"));
        let root = self.root();
        cmd.current_dir(root)
            .env("TESHI_AGENT_DAEMON_DIR", root.join("daemon"))
            .env("TESHI_SESSION_DIR", root.join("sessions"))
            .env("TESHI_APP_DATA_DIR", root.join("app"))
            .env("TESHI_WORKSPACES_DIR", root.join("workspaces"))
            .env("TESHI_NO_CHAT_TITLES", "1")
            .env("TESHI_ACP_PROGRAM", &self.program)
            .env("TESHI_ACP_ARGS_JSON", &self.args_json)
            .env("TESHI_ACP_PERMISSION_POLICY", "manual");
        cmd
    }

    fn run_teshi(&self, args: &[&str]) -> String {
        let out = self.teshi().args(args).output().unwrap();
        assert!(
            out.status.success(),
            "teshi {args:?} failed:\nstdout={}\nstderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }
}

impl Drop for LiveFixture {
    fn drop(&mut self) {
        let _ = self.teshi().args(["daemon", "stop"]).output();
    }
}

fn wait_until(
    timeout: Duration,
    label: &str,
    mut cond: impl FnMut() -> bool,
    mut diag: impl FnMut() -> String,
) {
    let deadline = Instant::now() + timeout;
    while !cond() {
        assert!(
            Instant::now() < deadline,
            "timed out after {}s waiting for {label}:\n{}",
            timeout.as_secs(),
            diag()
        );
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[test]
#[ignore = "requires a local ACP agent via TESHI_LIVE_ACP_PROGRAM"]
fn live_acp_im_bridge_steer_and_now_round_trip() {
    let f = LiveFixture::new();
    let root = f.root();

    // Register one local project so the coordinator opens a real ACP session.
    let project_dir = root.join("liveproj");
    fs::create_dir(&project_dir).unwrap();
    let memory_dir = root.join("sessions/memory");
    fs::create_dir_all(&memory_dir).unwrap();
    fs::write(
        memory_dir.join("projects.md"),
        format!("- {}\n", json!({"alias": "liveproj", "path": project_dir})),
    )
    .unwrap();

    // Start isolated daemon and open the session via `teshi agent send` with a fast seed turn.
    f.run_teshi(&["agent", "status", "--json"]);
    f.run_teshi(&[
        "agent",
        "send",
        "--text",
        "@liveproj Do not use any tools. Reply with exactly: SEED-OK",
    ]);
    let history = || -> Value {
        serde_json::from_str(&f.run_teshi(&["agent", "history", "--session", "liveproj", "--json"]))
            .unwrap()
    };
    let status =
        || -> Value { serde_json::from_str(&f.run_teshi(&["agent", "status", "--json"])).unwrap() };
    let session_status = || -> String {
        status()["sessions"]
            .as_array()
            .and_then(|arr| arr.iter().find(|s| s["alias"] == "liveproj"))
            .and_then(|s| s["status"].as_str())
            .unwrap_or("unknown")
            .to_owned()
    };
    let snapshot_diag = || -> String { format!("status={}\nhistory={}", status(), history()) };
    wait_until(
        f.turn_timeout,
        "SEED-OK",
        || {
            let st = session_status();
            assert_ne!(
                st,
                "error",
                "session errored during seed:\n{}",
                snapshot_diag()
            );
            history()["messages"].as_array().is_some_and(|msgs| {
                msgs.iter().any(|m| {
                    m["role"] == "assistant"
                        && m["content"].as_str().is_some_and(|c| c.contains("SEED-OK"))
                })
            })
        },
        snapshot_diag,
    );

    // Issue a real scoped IM channel file via `teshi agent channel`.
    let bridge_dir = root.join("im-bridge");
    fs::create_dir(&bridge_dir).unwrap();
    let channel_path = bridge_dir.join("remote.json");
    let state_path = bridge_dir.join("state.json");
    f.run_teshi(&[
        "agent",
        "channel",
        "--output",
        channel_path.to_str().unwrap(),
        "--include-summaries",
    ]);

    // Minimal loopback IM adapter script for `teshi-im-bridge`.
    let adapter_path = bridge_dir.join("adapter.py");
    fs::write(
        &adapter_path,
        r#"import json, sys
from pathlib import Path
root = Path(sys.argv[2])
payload = json.load(sys.stdin.buffer)
if sys.argv[1] == "pull":
    if payload["cursor"] is None:
        print(json.dumps({"cursor": "head", "messages": []}))
    else:
        print(json.dumps(json.loads((root / "in.json").read_text(encoding="utf-8"))))
else:
    with (root / "out.jsonl").open("a", encoding="utf-8") as fh:
        print(json.dumps(payload), file=fh)
"#,
    )
    .unwrap();

    let python = which_python();
    let config_path = bridge_dir.join("bridge.json");
    fs::write(
        &config_path,
        serde_json::to_vec_pretty(&json!({
            "owner": "owner-1",
            "thread": "direct-1",
            "channel": channel_path,
            "state": state_path,
            "pull": [python, "-I", adapter_path, "pull", bridge_dir],
            "send": [python, "-I", adapter_path, "send", bridge_dir],
            "poll_seconds": 1
        }))
        .unwrap(),
    )
    .unwrap();

    let poll = |cursor: &str, messages: Vec<Value>| {
        fs::write(
            bridge_dir.join("in.json"),
            serde_json::to_vec(&json!({"cursor": cursor, "messages": messages})).unwrap(),
        )
        .unwrap();
        let out = Command::new(&f.bridge_bin)
            .args(["--config", config_path.to_str().unwrap(), "--once"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "teshi-im-bridge failed:\nstdout={}\nstderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let msg = |id: &str, text: &str| {
        json!({
            "message_id": id,
            "sender": "owner-1",
            "thread": "direct-1",
            "direction": "inbound",
            "text": text
        })
    };

    // Initial poll establishes cursors; second poll pins `liveproj` via `/use`.
    poll("c0", vec![]);
    poll("c1", vec![msg("m1", "/use liveproj")]);

    let read_outbound = || -> Vec<Value> {
        fs::read_to_string(bridge_dir.join("out.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).expect("valid outbound JSONL"))
            .collect()
    };
    let full_diag = || -> String {
        format!(
            "status={}\nhistory={}\noutbound={:?}",
            status(),
            history(),
            read_outbound()
        )
    };

    // 1. Start a long generation turn through `teshi-im-bridge`, then `/steer` mid-turn.
    poll(
        "c2",
        vec![msg(
            "m2",
            "Do not use any tools. Write every integer from 1 to 250, one number per line, and nothing else.",
        )],
    );
    wait_until(
        f.turn_timeout,
        "m2 partial response",
        || {
            let st = session_status();
            assert_ne!(st, "error", "session errored during m2:\n{}", full_diag());
            history()["partial_response"]
                .as_str()
                .is_some_and(|p| p.trim().len() >= 6)
        },
        full_diag,
    );
    let out_before_steer = read_outbound().len();
    let steer_instruction =
        "Stop counting immediately. Do not use any tools. Reply with exactly: BRIDGE-STEER-OK";
    poll(
        "c3",
        vec![msg("m3", &format!("/steer {steer_instruction}"))],
    );
    let steer_replies: Vec<String> = read_outbound()[out_before_steer..]
        .iter()
        .filter_map(|v| v["text"].as_str().map(str::to_owned))
        .collect();
    assert!(
        steer_replies.iter().any(|t| t.contains("已发送")),
        "bridge /steer must confirm immediate send: {steer_replies:?}"
    );
    wait_until(
        f.turn_timeout,
        "BRIDGE-STEER-OK",
        || {
            let st = session_status();
            assert_ne!(
                st,
                "error",
                "session errored during steer:\n{}",
                full_diag()
            );
            history()["messages"].as_array().is_some_and(|msgs| {
                msgs.iter().any(|m| {
                    m["role"] == "assistant"
                        && m["content"]
                            .as_str()
                            .is_some_and(|c| c.contains("BRIDGE-STEER-OK"))
                })
            })
        },
        full_diag,
    );
    let msgs = history()["messages"].as_array().unwrap().clone();
    assert!(
        msgs.iter()
            .any(|m| m["role"] == "user" && m["content"] == steer_instruction),
        "bridge /steer must preserve clean user prompt: {msgs:?}"
    );

    // 2. Start another long turn, queue a follow-up, then fast-track it with `/now`.
    poll(
        "c4",
        vec![msg(
            "m4",
            "Do not use any tools. Write every integer from 300 to 550, one number per line, and nothing else.",
        )],
    );
    wait_until(
        f.turn_timeout,
        "m4 partial response",
        || {
            let st = session_status();
            assert_ne!(st, "error", "session errored during m4:\n{}", full_diag());
            history()["partial_response"]
                .as_str()
                .is_some_and(|p| p.trim().len() >= 6)
        },
        full_diag,
    );
    let out_before_queue = read_outbound().len();
    poll(
        "c5",
        vec![msg(
            "m5",
            "Stop counting immediately. Do not use any tools. Reply with exactly: BRIDGE-NOW-OK",
        )],
    );
    let queue_replies: Vec<String> = read_outbound()[out_before_queue..]
        .iter()
        .filter_map(|v| v["text"].as_str().map(str::to_owned))
        .collect();
    assert!(
        queue_replies.iter().any(|t| t.contains("已排队")),
        "m5 must be confirmed queued while m4 is active: {queue_replies:?}"
    );
    let out_before_now = read_outbound().len();
    poll("c6", vec![msg("m6", "/now")]);
    let now_replies: Vec<String> = read_outbound()[out_before_now..]
        .iter()
        .filter_map(|v| v["text"].as_str().map(str::to_owned))
        .collect();
    assert!(
        now_replies.iter().any(|t| t.contains("已发送"))
            && !now_replies.iter().any(|t| t.contains("队列为空")),
        "bridge /now must confirm fast-track send rather than empty queue: {now_replies:?}"
    );
    wait_until(
        f.turn_timeout,
        "BRIDGE-NOW-OK",
        || {
            let st = session_status();
            assert_ne!(st, "error", "session errored during /now:\n{}", full_diag());
            history()["messages"].as_array().is_some_and(|msgs| {
                msgs.iter().any(|m| {
                    m["role"] == "assistant"
                        && m["content"]
                            .as_str()
                            .is_some_and(|c| c.contains("BRIDGE-NOW-OK"))
                })
            })
        },
        full_diag,
    );

    // Final poll flushes outbound digests and verifies the bridge never returned errors.
    poll("c7", vec![]);
    let outbound = read_outbound();
    let texts: Vec<&str> = outbound.iter().filter_map(|v| v["text"].as_str()).collect();
    assert!(
        texts.iter().any(|t| t.contains("Selected liveproj.")),
        "bridge did not confirm /use: {texts:?}"
    );
    for forbidden in ["Invalid command", "Request denied", "Delivery uncertain"] {
        assert!(
            !texts.iter().any(|t| t.contains(forbidden)),
            "unexpected bridge error reply `{forbidden}`: {texts:?}"
        );
    }
}

fn which_python() -> PathBuf {
    let candidate = if cfg!(windows) { "python" } else { "python3" };
    let out = Command::new(if cfg!(windows) { "where" } else { "which" })
        .arg(candidate)
        .output()
        .expect("locate python executable");
    assert!(out.status.success(), "python executable not found in PATH");
    PathBuf::from(
        String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .trim(),
    )
}
