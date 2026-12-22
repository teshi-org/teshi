//! Opt-in live ACP interjection tests against a locally installed ACP agent.
//!
//! Run with any local ACP stdio agent binary (for example, a locally hosted
//! model agent):
//!
//! ```sh
//! TESHI_LIVE_ACP_PROGRAM=<local-acp-agent> \
//! TESHI_LIVE_ACP_ARGS_JSON='["acp"]' \
//! cargo test --locked -p teshi-agent-daemon --test live_acp_interjection -- --ignored --nocapture
//! ```
//!
//! Optional environment variables:
//! - `TESHI_LIVE_ACP_ARGS_JSON`: JSON array of CLI arguments (default `["acp"]`)
//! - `TESHI_LIVE_ACP_TIMEOUT_SECS`: per-turn timeout in seconds (default `120`)

use std::sync::Mutex;
use std::time::{Duration, Instant};

use teshi_agent::approval::ApprovalMode;
use teshi_agent::backend::AgentBackendKind;
use teshi_agent_daemon::{
    AGENT_DAEMON_PROTOCOL_VERSION, AgentDaemonManifest, ClientNotification, DaemonClient,
    DaemonCommand, DaemonEvent, SessionSnapshot, generate_token, serve_with_listener,
};
use tokio_util::sync::CancellationToken;

static LIVE_LOCK: Mutex<()> = Mutex::new(());

struct LiveConfig {
    program: String,
    args_json: String,
    turn_timeout: Duration,
}

impl LiveConfig {
    fn from_env() -> Self {
        let program = std::env::var("TESHI_LIVE_ACP_PROGRAM").unwrap_or_else(|_| {
            panic!(
                "Set TESHI_LIVE_ACP_PROGRAM=<local-acp-agent> (and optionally \
                 TESHI_LIVE_ACP_ARGS_JSON='[\"acp\"]') to run live ACP interjection tests."
            )
        });
        let args_json =
            std::env::var("TESHI_LIVE_ACP_ARGS_JSON").unwrap_or_else(|_| r#"["acp"]"#.to_owned());
        let timeout_secs = std::env::var("TESHI_LIVE_ACP_TIMEOUT_SECS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(120);
        Self {
            program,
            args_json,
            turn_timeout: Duration::from_secs(timeout_secs),
        }
    }
}

struct EnvGuard {
    _sessions: tempfile::TempDir,
}

impl EnvGuard {
    fn activate(cfg: &LiveConfig) -> Self {
        let sessions = tempfile::tempdir().unwrap();
        // SAFETY: serialized via LIVE_LOCK across all tests in this binary.
        unsafe {
            std::env::set_var("TESHI_SESSION_DIR", sessions.path());
            std::env::set_var("TESHI_NO_CHAT_TITLES", "1");
            std::env::set_var("TESHI_ACP_PERMISSION_POLICY", "manual");
            std::env::set_var("TESHI_ACP_PROGRAM", &cfg.program);
            std::env::set_var("TESHI_ACP_ARGS_JSON", &cfg.args_json);
        }
        Self {
            _sessions: sessions,
        }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        // SAFETY: serialized via LIVE_LOCK.
        unsafe {
            std::env::remove_var("TESHI_SESSION_DIR");
            std::env::remove_var("TESHI_NO_CHAT_TITLES");
            std::env::remove_var("TESHI_ACP_PROGRAM");
            std::env::remove_var("TESHI_ACP_ARGS_JSON");
            std::env::remove_var("TESHI_ACP_PERMISSION_POLICY");
        }
    }
}

struct TestServer {
    manifest: AgentDaemonManifest,
    shutdown: CancellationToken,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl TestServer {
    fn start() -> Self {
        let std_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = std_listener.local_addr().unwrap().port();
        std_listener.set_nonblocking(true).unwrap();
        let token = generate_token().unwrap();
        let shutdown = CancellationToken::new();
        let server_shutdown = shutdown.clone();
        let server_token = token.clone();
        let thread = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(std_listener).unwrap();
                let _ = serve_with_listener(listener, server_token, Some(server_shutdown)).await;
            });
        });
        let manifest = AgentDaemonManifest {
            pid: std::process::id(),
            port,
            started: chrono::Utc::now(),
            process_start: None,
            token,
            protocol_version: AGENT_DAEMON_PROTOCOL_VERSION,
            build_identity: teshi_core::version::build_identity(),
        };
        Self {
            manifest,
            shutdown,
            thread: Some(thread),
        }
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.shutdown.cancel();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn wait_for_snapshot(client: &DaemonClient) -> Vec<SessionSnapshot> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(ClientNotification::Snapshot { sessions, .. }) =
            client.recv_timeout(Duration::from_millis(200))
        {
            return sessions;
        }
        assert!(Instant::now() < deadline, "timed out waiting for Snapshot");
    }
}

fn wait_for_ack(
    client: &DaemonClient,
    req_id: u64,
    captured: &mut Vec<DaemonEvent>,
) -> serde_json::Value {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match client.recv_timeout(Duration::from_millis(100)) {
            Some(ClientNotification::Ack { req_id: id, result }) if id == req_id => return result,
            Some(ClientNotification::Error {
                req_id: Some(id),
                message,
                ..
            }) if id == req_id => panic!("daemon command {req_id} failed: {message}"),
            Some(ClientNotification::Event(seq_evt)) => captured.push(seq_evt.event),
            _ => {}
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for Ack({req_id})"
        );
    }
}

fn wait_for_event(
    client: &DaemonClient,
    timeout: Duration,
    predicate: impl Fn(&DaemonEvent) -> bool,
) -> DaemonEvent {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(ClientNotification::Event(seq_evt)) =
            client.recv_timeout(Duration::from_millis(100))
        {
            if let DaemonEvent::TurnFailed {
                session_id, error, ..
            } = &seq_evt.event
            {
                panic!("live ACP turn failed on {session_id}: {error}");
            }
            if predicate(&seq_evt.event) {
                return seq_evt.event;
            }
        }
        assert!(
            Instant::now() < deadline,
            "timed out after {}s waiting for expected DaemonEvent",
            timeout.as_secs()
        );
    }
}

/// Wait until the live ACP turn has emitted visible assistant text so that
/// mid-turn cancellation exercises real partial response preservation.
fn wait_for_live_stream(client: &DaemonClient, session_id: &str, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    let mut text_chars = 0usize;
    while Instant::now() < deadline {
        if let Some(ClientNotification::Event(seq_evt)) =
            client.recv_timeout(Duration::from_millis(100))
        {
            match seq_evt.event {
                DaemonEvent::StreamDelta {
                    session_id: sid,
                    is_reasoning: false,
                    delta,
                } if sid == session_id => {
                    text_chars += delta.trim().len();
                    if text_chars >= 6 {
                        return;
                    }
                }
                DaemonEvent::TurnFailed {
                    session_id: sid,
                    error,
                } if sid == session_id => {
                    panic!("live ACP turn failed before streaming on {sid}: {error}");
                }
                DaemonEvent::TurnCompleted {
                    session_id: sid, ..
                } if sid == session_id => {
                    panic!("long prompt finished before interruption could trigger");
                }
                _ => {}
            }
        }
    }
    panic!(
        "timed out after {}s waiting for live answer stream on {session_id}",
        timeout.as_secs()
    );
}

#[test]
#[ignore = "requires a local ACP agent via TESHI_LIVE_ACP_PROGRAM"]
fn live_acp_ws_immediate_send_preserves_partial_and_queue_order() {
    let _lock = LIVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let cfg = LiveConfig::from_env();
    let _env = EnvGuard::activate(&cfg);
    let project = tempfile::tempdir().unwrap();

    let server = TestServer::start();
    let client =
        DaemonClient::connect(server.manifest.clone(), Some(project.path().to_path_buf())).unwrap();
    let _ = wait_for_snapshot(&client);

    client.send_command(DaemonCommand::CreateSession {
        session_id: Some("live-ws-1".into()),
        project_root: Some(project.path().to_path_buf()),
        member_dir: None,
        workspace_id: None,
        unassigned_dir: false,
        backend_kind: AgentBackendKind::Acp,
        backend_selected: true,
        acp_agent_id: None,
        profile_id: None,
    });
    let _ = wait_for_event(
        &client,
        Duration::from_secs(10),
        |e| matches!(e, DaemonEvent::SessionCreated { session } if session.id == "live-ws-1"),
    );

    let mut captured = Vec::new();
    let send_req = client.send_command(DaemonCommand::SendPrompt {
        session_id: "live-ws-1".into(),
        display_text: "Do not use any tools. Write every integer from 1 to 250, one number per line, and nothing else.".into(),
        system_prompt: None,
        messages: Vec::new(),
        tools: Vec::new(),
        project_root: Some(project.path().to_path_buf()),
        approval_mode: ApprovalMode::Manual,
        inject_prompt_sections: false,
        interrupt: false,
    });
    let _ = wait_for_ack(&client, send_req, &mut captured);
    wait_for_live_stream(&client, "live-ws-1", cfg.turn_timeout);

    // Park a queued prompt that must run AFTER the immediate prompt completes.
    let q_req = client.send_command(DaemonCommand::QueuePrompt {
        session_id: "live-ws-1".into(),
        text: "Do not use any tools. Reply with exactly: LIVE-QUEUED-OK".into(),
        resume_if_idle: false,
    });
    let _ = wait_for_ack(&client, q_req, &mut captured);

    // Trigger immediate send while turn 1 is streaming.
    captured.clear();
    let imm_req = client.send_command(DaemonCommand::SendPrompt {
        session_id: "live-ws-1".into(),
        display_text:
            "Stop counting immediately. Do not use any tools. Reply with exactly: LIVE-IMMEDIATE-OK"
                .into(),
        system_prompt: None,
        messages: Vec::new(),
        tools: Vec::new(),
        project_root: Some(project.path().to_path_buf()),
        approval_mode: ApprovalMode::Manual,
        inject_prompt_sections: false,
        interrupt: true,
    });
    let ack = wait_for_ack(&client, imm_req, &mut captured);
    assert_eq!(ack["queued"], serde_json::json!(false));
    assert_eq!(ack["interrupted"], serde_json::json!(true));

    let mut saw_partial_preserved = false;
    let mut completions = 0usize;
    let mut streamed_text = String::new();
    let mut pending: std::collections::VecDeque<DaemonEvent> = captured.into();
    let deadline = Instant::now() + cfg.turn_timeout * 2;
    while completions < 2 && Instant::now() < deadline {
        let next = if let Some(ev) = pending.pop_front() {
            Some(ev)
        } else if let Some(ClientNotification::Event(seq_evt)) =
            client.recv_timeout(Duration::from_millis(100))
        {
            Some(seq_evt.event)
        } else {
            None
        };
        let Some(event) = next else {
            continue;
        };
        match event {
            DaemonEvent::MessageAppended {
                session_id,
                message,
                ..
            } if session_id == "live-ws-1" => {
                if message.source.as_deref() == Some("agent_progress")
                    && (!message.content.is_empty()
                        || message
                            .reasoning_content
                            .as_deref()
                            .is_some_and(|r| !r.is_empty()))
                {
                    saw_partial_preserved = true;
                }
            }
            DaemonEvent::StreamDelta {
                session_id,
                is_reasoning: false,
                delta,
            } if session_id == "live-ws-1" => {
                streamed_text.push_str(&delta);
            }
            DaemonEvent::TurnCompleted { session_id, .. } if session_id == "live-ws-1" => {
                completions += 1;
            }
            DaemonEvent::TurnFailed { session_id, error } if session_id == "live-ws-1" => {
                panic!("live ACP turn failed after immediate send: {error}");
            }
            _ => {}
        }
    }

    assert!(
        saw_partial_preserved,
        "partial assistant output must be preserved on mid-turn immediate send"
    );
    assert_eq!(
        completions, 2,
        "expected immediate turn and parked queued turn to complete; streamed={streamed_text:?}"
    );
    let imm_pos = streamed_text
        .find("LIVE-IMMEDIATE-OK")
        .unwrap_or_else(|| panic!("missing LIVE-IMMEDIATE-OK in output: {streamed_text:?}"));
    let queued_pos = streamed_text
        .find("LIVE-QUEUED-OK")
        .unwrap_or_else(|| panic!("missing LIVE-QUEUED-OK in output: {streamed_text:?}"));
    assert!(
        imm_pos < queued_pos,
        "immediate send must complete ahead of queued follow-up: {streamed_text:?}"
    );
}

#[test]
#[ignore = "requires a local ACP agent via TESHI_LIVE_ACP_PROGRAM"]
fn live_acp_remote_channel_steer_and_send_queued_now() {
    let _lock = LIVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let cfg = LiveConfig::from_env();
    let _env = EnvGuard::activate(&cfg);
    let project = tempfile::tempdir().unwrap();

    let server = TestServer::start();
    let client =
        DaemonClient::connect(server.manifest.clone(), Some(project.path().to_path_buf())).unwrap();
    let _ = wait_for_snapshot(&client);

    client.send_command(DaemonCommand::CreateSession {
        session_id: Some("live-remote-1".into()),
        project_root: Some(project.path().to_path_buf()),
        member_dir: None,
        workspace_id: None,
        unassigned_dir: false,
        backend_kind: AgentBackendKind::Acp,
        backend_selected: true,
        acp_agent_id: None,
        profile_id: None,
    });
    let _ = wait_for_event(
        &client,
        Duration::from_secs(10),
        |e| matches!(e, DaemonEvent::SessionCreated { session } if session.id == "live-remote-1"),
    );

    let http = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let api_url = format!("http://127.0.0.1:{}/api/v1/agent", server.manifest.port);
    let channel: serde_json::Value = http
        .post(&api_url)
        .bearer_auth(&server.manifest.token)
        .json(&serde_json::json!({"op": "channel", "include_summaries": true}))
        .send()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .unwrap();
    let remote_token = channel["token"].as_str().unwrap().to_owned();
    let remote_call = |body: serde_json::Value| -> serde_json::Value {
        let resp = http
            .post(&api_url)
            .bearer_auth(&remote_token)
            .json(&body)
            .send()
            .unwrap();
        let status = resp.status();
        let json: serde_json::Value = resp.json().unwrap();
        assert!(status.is_success(), "{status} {json}");
        json
    };
    let history = || -> serde_json::Value {
        http.post(&api_url)
            .bearer_auth(&server.manifest.token)
            .json(&serde_json::json!({"op": "history", "session": "live-remote-1"}))
            .send()
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .unwrap()
    };

    // Part A: remote /steer interrupts a live turn, preserves partial output,
    // stores clean user text, and completes with LIVE-STEER-OK.
    let first = remote_call(serde_json::json!({
        "op": "send",
        "session": "live-remote-1",
        "mode": "queue",
        "text": "Do not use any tools. Write every integer from 1 to 250, one number per line, and nothing else.",
        "request_id": "live-req-1"
    }));
    assert_eq!(first["queued"], serde_json::json!(false));
    wait_for_live_stream(&client, "live-remote-1", cfg.turn_timeout);

    let steer_prompt =
        "Stop counting immediately. Do not use any tools. Reply with exactly: LIVE-STEER-OK";
    let steer = remote_call(serde_json::json!({
        "op": "send",
        "session": "live-remote-1",
        "mode": "steer",
        "text": steer_prompt,
        "request_id": "live-req-2"
    }));
    assert_eq!(steer["queued"], serde_json::json!(false));
    assert_eq!(steer["interrupted"], serde_json::json!(true));

    let _ = wait_for_event(
        &client,
        cfg.turn_timeout,
        |e| matches!(e, DaemonEvent::TurnCompleted { session_id, .. } if session_id == "live-remote-1"),
    );
    let hist = history();
    let messages = hist["messages"].as_array().unwrap();
    assert!(
        messages
            .iter()
            .any(|m| m["role"] == "user" && m["content"] == steer_prompt),
        "remote steer must store clean user text without synthetic wrapper: {messages:?}"
    );
    assert!(
        messages.iter().any(|m| {
            m["role"] == "assistant"
                && m["content"]
                    .as_str()
                    .is_some_and(|c| c.contains("LIVE-STEER-OK"))
        }),
        "missing LIVE-STEER-OK in assistant reply: {messages:?}"
    );

    // Part B: remote /now (send_queued_now) interrupts a second live turn on
    // the SAME ACP session and immediately runs the queued follow-up.
    let second = remote_call(serde_json::json!({
        "op": "send",
        "session": "live-remote-1",
        "mode": "queue",
        "text": "Do not use any tools. Write every integer from 300 to 550, one number per line, and nothing else.",
        "request_id": "live-req-3"
    }));
    assert_eq!(second["queued"], serde_json::json!(false));
    wait_for_live_stream(&client, "live-remote-1", cfg.turn_timeout);

    let queued = remote_call(serde_json::json!({
        "op": "send",
        "session": "live-remote-1",
        "mode": "queue",
        "text": "Stop counting immediately. Do not use any tools. Reply with exactly: LIVE-NOW-OK",
        "request_id": "live-req-4"
    }));
    assert_eq!(queued["queued"], serde_json::json!(true));

    let now = remote_call(serde_json::json!({
        "op": "send_queued_now",
        "session": "live-remote-1",
        "request_id": "live-req-5"
    }));
    assert_eq!(now["sent"], serde_json::json!(true));
    assert_eq!(now["interrupted"], serde_json::json!(true));

    let _ = wait_for_event(
        &client,
        cfg.turn_timeout,
        |e| matches!(e, DaemonEvent::TurnCompleted { session_id, .. } if session_id == "live-remote-1"),
    );
    let hist = history();
    let messages = hist["messages"].as_array().unwrap();
    assert!(
        messages.iter().any(|m| {
            m["role"] == "assistant"
                && m["content"]
                    .as_str()
                    .is_some_and(|c| c.contains("LIVE-NOW-OK"))
        }),
        "missing LIVE-NOW-OK in assistant reply: {messages:?}"
    );
}
