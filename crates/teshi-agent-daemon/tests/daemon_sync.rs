//! Multi-client mirror sync and detached ACP takeover tests for `teshi-agent-daemon`.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use teshi_agent::approval::ApprovalMode;
use teshi_agent::backend::AgentBackendKind;
use teshi_agent_daemon::{
    AGENT_DAEMON_PROTOCOL_VERSION, AgentDaemonManifest, ClientNotification, DaemonClient,
    DaemonCommand, DaemonEvent, SessionStatus, UiHint, generate_token, serve_with_listener,
};
use teshi_agent_runtime::session::{GlobalSidebarState, Session};
use teshi_agent_runtime::{AiChatMessage, AiRole};
use teshi_core::llm::ToolDefinition;
use tokio_util::sync::CancellationToken;

static ENV_LOCK: Mutex<()> = Mutex::new(());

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

fn wait_for_snapshot(client: &DaemonClient) -> (u64, Vec<teshi_agent_daemon::SessionSnapshot>) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(ClientNotification::Snapshot { seq, sessions, .. }) =
            client.recv_timeout(Duration::from_millis(200))
        {
            return (seq, sessions);
        }
        assert!(Instant::now() < deadline, "timed out waiting for Snapshot");
    }
}

fn wait_for_event(client: &DaemonClient, predicate: impl Fn(&DaemonEvent) -> bool) -> DaemonEvent {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(ClientNotification::Event(seq_evt)) =
            client.recv_timeout(Duration::from_millis(100))
            && predicate(&seq_evt.event)
        {
            return seq_evt.event;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for expected DaemonEvent"
        );
    }
}

#[test]
fn reopening_client_restores_sessions_in_snapshot_over_64_mib() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp_sessions = tempfile::tempdir().unwrap();
    // SAFETY: session storage overrides in this test binary are serialized by ENV_LOCK.
    unsafe {
        std::env::set_var("TESHI_SESSION_DIR", temp_sessions.path());
    }

    let content = "x".repeat(34 * 1024 * 1024);
    let session_ids = ["large-history-a", "large-history-b"];
    for id in session_ids {
        let mut session = Session::from_messages(
            vec![AiChatMessage {
                role: AiRole::Assistant,
                content: content.clone(),
                tool_calls: None,
                tool_call_id: None,
                reasoning_content: None,
                source: None,
                activity: None,
                timestamp_ms: None,
            }],
            None,
        );
        session.id = id.into();
        session.save().unwrap();
    }
    GlobalSidebarState {
        open_session_ids: session_ids.map(String::from).to_vec(),
        ..Default::default()
    }
    .save()
    .unwrap();

    let server = TestServer::start();
    for _ in 0..2 {
        let client = DaemonClient::connect(server.manifest.clone(), None).unwrap();
        let notification = client.recv_timeout(Duration::from_secs(25));
        let Some(ClientNotification::Snapshot { sessions, .. }) = notification else {
            panic!("expected large snapshot, received {notification:?}");
        };
        assert_eq!(sessions.len(), session_ids.len());
        for (session, id) in sessions.iter().zip(session_ids) {
            assert_eq!(session.id, id);
            assert_eq!(session.messages.len(), 1);
            assert!(session.messages[0].content == content);
        }
    }
}

#[test]
fn failed_restore_preserves_sidebar_and_blocks_session_creation() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for index in [
        "{broken JSON",
        r#"{"open_session_ids":["existing-session","missing-session"]}"#,
    ] {
        let temp_sessions = tempfile::tempdir().unwrap();
        // SAFETY: session storage overrides in this test binary are serialized by ENV_LOCK.
        unsafe {
            std::env::set_var("TESHI_SESSION_DIR", temp_sessions.path());
        }
        let workspaces = temp_sessions.path().join("workspaces");
        std::fs::create_dir(&workspaces).unwrap();
        let mut session = Session::from_messages(Vec::new(), None);
        session.id = "existing-session".into();
        session.save().unwrap();
        let transcript = temp_sessions.path().join("existing-session.json");
        let original = std::fs::read(&transcript).unwrap();
        let sidebar = workspaces.join("global-sidebar.json");
        std::fs::write(&sidebar, index).unwrap();
        let server = TestServer::start();
        let client = DaemonClient::connect(server.manifest.clone(), None).unwrap();
        assert!(matches!(
            client.recv_timeout(Duration::from_secs(5)),
            Some(ClientNotification::Error { req_id: None, code, .. }) if code == "restore_failed"
        ));
        let request_id = client.send_command(DaemonCommand::CreateSession {
            session_id: Some("unexpected-default".into()),
            project_root: None,
            member_dir: None,
            workspace_id: None,
            unassigned_dir: true,
            backend_kind: AgentBackendKind::Native,
            backend_selected: true,
            acp_agent_id: None,
            profile_id: None,
        });
        assert!(matches!(
            client.recv_timeout(Duration::from_secs(5)),
            Some(ClientNotification::Error { req_id: Some(id), code, .. })
                if id == request_id && code == "command_failed"
        ));
        drop(client);
        drop(server);
        assert_eq!(std::fs::read_to_string(&sidebar).unwrap(), index);
        assert_eq!(std::fs::read(&transcript).unwrap(), original);
    }
}

#[test]
fn test_two_clients_mirror_session_lifecycle_and_queue() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _temp_sessions = tempfile::tempdir().unwrap();
    // SAFETY: isolated test directory for this test binary.
    unsafe {
        std::env::set_var("TESHI_SESSION_DIR", _temp_sessions.path());
    }
    let server = TestServer::start();
    let client_a = DaemonClient::connect(server.manifest.clone(), None).unwrap();
    let client_b = DaemonClient::connect(server.manifest.clone(), None).unwrap();

    let (_seq_a, sessions_a) = wait_for_snapshot(&client_a);
    let (_seq_b, sessions_b) = wait_for_snapshot(&client_b);
    assert!(sessions_a.is_empty());
    assert!(sessions_b.is_empty());

    // Client A creates a session; Client B mirrors it immediately.
    client_a.send_command(DaemonCommand::CreateSession {
        session_id: Some("mirror-1".into()),
        project_root: None,
        member_dir: None,
        workspace_id: None,
        unassigned_dir: true,
        backend_kind: AgentBackendKind::Native,
        backend_selected: true,
        acp_agent_id: None,
        profile_id: None,
    });
    let created = wait_for_event(
        &client_b,
        |e| matches!(e, DaemonEvent::SessionCreated { session } if session.id == "mirror-1"),
    );
    assert!(matches!(created, DaemonEvent::SessionCreated { .. }));

    // Client B renames it and queues a prompt; Client A observes both updates.
    client_b.send_command(DaemonCommand::RenameSession {
        session_id: "mirror-1".into(),
        custom_title: Some("Shared Session".into()),
    });
    let renamed = wait_for_event(&client_a, |e| {
        matches!(
            e,
            DaemonEvent::SessionUpdated { session }
                if session.id == "mirror-1" && session.title == "Shared Session"
        )
    });
    assert!(matches!(renamed, DaemonEvent::SessionUpdated { .. }));

    client_b.send_command(DaemonCommand::QueuePrompt {
        session_id: "mirror-1".into(),
        text: "follow up later".into(),
        resume_if_idle: false,
    });
    let queued = wait_for_event(&client_a, |e| {
        matches!(
            e,
            DaemonEvent::QueueUpdated { session_id, queue }
                if session_id == "mirror-1" && queue == &["follow up later"]
        )
    });
    assert!(matches!(queued, DaemonEvent::QueueUpdated { .. }));

    // Popping the queued prompt mirrors back to empty on the other client.
    client_a.send_command(DaemonCommand::PopQueuedPrompt {
        session_id: "mirror-1".into(),
        expected_text: Some("follow up later".into()),
    });
    let popped = wait_for_event(&client_b, |e| {
        matches!(
            e,
            DaemonEvent::QueueUpdated { session_id, queue }
                if session_id == "mirror-1" && queue.is_empty()
        )
    });
    assert!(matches!(popped, DaemonEvent::QueueUpdated { .. }));

    // Control updates (profile, approval mode) propagate to peer clients.
    client_a.send_command(DaemonCommand::SelectProfile {
        session_id: "mirror-1".into(),
        profile_id: Some("reviewer".into()),
        host_tools: Vec::new(),
    });
    let profiled = wait_for_event(&client_b, |e| {
        matches!(
            e,
            DaemonEvent::SessionUpdated { session }
                if session.id == "mirror-1" && session.profile_id.as_deref() == Some("reviewer")
        )
    });
    assert!(matches!(profiled, DaemonEvent::SessionUpdated { .. }));
}

#[test]
fn test_acp_session_persists_across_client_detach_and_permission_takeover() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp_sessions = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../teshi-agent-runtime/tests/fixtures/fake_acp_agent.py");
    let python = if cfg!(windows) { "python" } else { "python3" };

    // SAFETY: configure isolated session store and deterministic fake ACP fixture.
    unsafe {
        std::env::set_var("TESHI_SESSION_DIR", temp_sessions.path());
        std::env::set_var("TESHI_NO_CHAT_TITLES", "1");
        std::env::set_var("TESHI_ACP_PROGRAM", python);
        std::env::set_var(
            "TESHI_ACP_ARGS_JSON",
            serde_json::to_string(&vec![
                script.to_string_lossy().to_string(),
                "permission_then_exit".to_string(),
            ])
            .unwrap(),
        );
    }

    let server = TestServer::start();
    let client_a =
        DaemonClient::connect(server.manifest.clone(), Some(project.path().to_path_buf())).unwrap();
    let _ = wait_for_snapshot(&client_a);

    client_a.send_command(DaemonCommand::CreateSession {
        session_id: Some("acp-takeover".into()),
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
        &client_a,
        |e| matches!(e, DaemonEvent::SessionCreated { session } if session.id == "acp-takeover"),
    );

    // Trigger ACP turn that asks for manual permission.
    client_a.send_command(DaemonCommand::SendPrompt {
        session_id: "acp-takeover".into(),
        display_text: "run something".into(),
        system_prompt: None,
        messages: Vec::new(),
        tools: Vec::new(),
        project_root: Some(project.path().to_path_buf()),
        approval_mode: ApprovalMode::Manual,
        inject_prompt_sections: false,
        interrupt: false,
    });

    let perm_evt = wait_for_event(
        &client_a,
        |e| matches!(e, DaemonEvent::PermissionRequested { session_id, .. } if session_id == "acp-takeover"),
    );
    let DaemonEvent::PermissionRequested { permission, .. } = perm_evt else {
        unreachable!();
    };
    assert!(permission.summary.contains("cat sample.feature"));
    let request_id = permission.request_id;
    let allow_id = permission.options[0].id.clone();

    // Closing an active session without force_interrupt must be rejected.
    let close_req = client_a.send_command(DaemonCommand::CloseSession {
        session_id: "acp-takeover".into(),
        force_interrupt: false,
    });
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut rejected = false;
    while Instant::now() < deadline {
        if let Some(ClientNotification::Error { req_id, .. }) =
            client_a.recv_timeout(Duration::from_millis(50))
            && req_id == Some(close_req)
        {
            rejected = true;
            break;
        }
    }
    assert!(
        rejected,
        "closing active session without force_interrupt should fail"
    );

    // Client A disconnects completely (simulating Ctrl+Q UI exit).
    drop(client_a);

    // Client B attaches fresh and immediately receives the parked permission prompt.
    let client_b =
        DaemonClient::connect(server.manifest.clone(), Some(project.path().to_path_buf())).unwrap();
    let (_seq, sessions) = wait_for_snapshot(&client_b);
    let resumed = sessions
        .iter()
        .find(|s| s.id == "acp-takeover")
        .expect("session must survive client disconnect");
    assert_eq!(resumed.status, SessionStatus::WaitingForPermission);
    assert_eq!(
        resumed.pending_permission.as_ref().map(|p| p.request_id),
        Some(request_id)
    );

    let http = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let url = format!("http://127.0.0.1:{}/api/v1/agent", server.manifest.port);
    let channel: serde_json::Value = http
        .post(&url)
        .bearer_auth(&server.manifest.token)
        .json(&serde_json::json!({"op": "channel", "allow_commands": true}))
        .send()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .unwrap();
    let remote_token = channel["token"].as_str().unwrap();
    let status: serde_json::Value = http
        .post(&url)
        .bearer_auth(remote_token)
        .json(&serde_json::json!({"op": "status"}))
        .send()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .unwrap();
    let response = http
        .post(&url)
        .bearer_auth(remote_token)
        .json(&serde_json::json!({
            "op": "approve",
            "id": status["approvals"][0]["id"].as_u64().unwrap(),
            "allow": false,
            "option_id": allow_id,
        }))
        .send()
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::BAD_REQUEST);

    // Client B answers the permission and watches the turn complete.
    client_b.send_command(DaemonCommand::RespondPermission {
        session_id: "acp-takeover".into(),
        request_id,
        option_id: Some(allow_id),
    });

    let completed = wait_for_event(
        &client_b,
        |e| matches!(e, DaemonEvent::TurnCompleted { session_id, .. } if session_id == "acp-takeover"),
    );
    assert!(matches!(completed, DaemonEvent::TurnCompleted { .. }));
}

#[test]
fn test_saved_auto_approval_finishes_without_a_pending_permission_event() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().to_path_buf();
    let acp_store = project.join("acp");
    let sessions = project.join("sessions");
    let agent_id = "saved-auto-test";
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../teshi-agent-runtime/tests/fixtures/fake_acp_agent.py");
    teshi_acp::profile::upsert(
        &acp_store,
        teshi_acp::AcpAgentProfile {
            id: agent_id.into(),
            name: "Saved Auto Test".into(),
            program: PathBuf::from(if cfg!(windows) { "python" } else { "python3" }),
            args: vec![
                script.to_string_lossy().into_owned(),
                "permission_then_exit".into(),
            ],
            ..Default::default()
        },
    )
    .unwrap();
    let key: String = agent_id.bytes().map(|byte| format!("{byte:02x}")).collect();
    let preference = acp_store
        .join("approval-preferences")
        .join(format!("{key}.json"));
    teshi_engine::write_atomic(&preference, &ApprovalMode::Auto).unwrap();

    // SAFETY: storage and ACP environment overrides are serialized by ENV_LOCK.
    unsafe {
        std::env::set_var("TESHI_SESSION_DIR", &sessions);
        std::env::set_var("TESHI_ACP_STORE_DIR", &acp_store);
        std::env::set_var("TESHI_NO_CHAT_TITLES", "1");
    }

    let session_id = "saved-auto";
    let server = TestServer::start();
    let client = DaemonClient::connect(server.manifest.clone(), Some(project.clone())).unwrap();
    let _ = wait_for_snapshot(&client);
    client.send_command(DaemonCommand::CreateSession {
        session_id: Some(session_id.into()),
        project_root: Some(project.clone()),
        member_dir: None,
        workspace_id: None,
        unassigned_dir: false,
        backend_kind: AgentBackendKind::Acp,
        backend_selected: true,
        acp_agent_id: Some(agent_id.into()),
        profile_id: None,
    });
    let created = wait_for_event(
        &client,
        |event| matches!(event, DaemonEvent::SessionCreated { session } if session.id == session_id),
    );
    let DaemonEvent::SessionCreated { session } = created else {
        unreachable!()
    };
    assert_eq!(session.acp_approval, Some(ApprovalMode::Auto));

    client.send_command(DaemonCommand::SendPrompt {
        session_id: session_id.into(),
        display_text: "Ask for permission".into(),
        system_prompt: None,
        messages: Vec::new(),
        tools: Vec::new(),
        project_root: Some(project.clone()),
        approval_mode: ApprovalMode::Manual,
        inject_prompt_sections: false,
        interrupt: false,
    });
    let finished = wait_for_event(&client, |event| {
        matches!(event,
            DaemonEvent::PermissionRequested { session_id: id, .. }
            | DaemonEvent::TurnCompleted { session_id: id, .. }
            | DaemonEvent::TurnFailed { session_id: id, .. }
            if id == session_id
        )
    });
    assert!(
        matches!(
            finished,
            DaemonEvent::TurnCompleted {
                completed_answer_index: Some(_),
                ..
            }
        ),
        "saved auto approval should complete the turn without requesting manual approval: {finished:?}"
    );
    drop(client);
    drop(server);

    // Changing the default for new conversations must not alter this conversation on restore.
    teshi_engine::write_atomic(&preference, &ApprovalMode::Manual).unwrap();
    let server = TestServer::start();
    let client = DaemonClient::connect(server.manifest.clone(), Some(project)).unwrap();
    let (_, restored) = wait_for_snapshot(&client);
    let session = restored
        .iter()
        .find(|session| session.id == session_id)
        .unwrap();
    assert_eq!(session.acp_approval, Some(ApprovalMode::Auto));
    drop(client);
    drop(server);
    // SAFETY: serialized by ENV_LOCK after the daemon has shut down.
    unsafe {
        std::env::remove_var("TESHI_SESSION_DIR");
        std::env::remove_var("TESHI_ACP_STORE_DIR");
        std::env::remove_var("TESHI_NO_CHAT_TITLES");
    }
}

fn write_mcp_fake_acp_script(dir: &std::path::Path) -> PathBuf {
    let script_path = dir.join("fake_mcp_acp_agent.py");
    let script = r#"
import json, os, socket, sys, time
from pathlib import Path

mode = sys.argv[1]
gate = Path(sys.argv[2]) if len(sys.argv) > 2 else None
mcp_address = None
mcp_token = None

def send(msg):
    sys.stdout.write(json.dumps(msg) + "\n")
    sys.stdout.flush()

def send_update(session_id, update):
    send({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session_id, "update": update}})

def call_mcp(name, arguments):
    host, port = mcp_address.rsplit(":", 1)
    with socket.create_connection((host, int(port)), timeout=15) as sock:
        payload = {
            "token": mcp_token,
            "request": {
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {"name": name, "arguments": arguments},
            },
        }
        sock.sendall((json.dumps(payload) + "\n").encode("utf-8"))
        buf = b""
        while not buf.endswith(b"\n"):
            chunk = sock.recv(65536)
            if not chunk:
                break
            buf += chunk
        resp = json.loads(buf.decode("utf-8"))
        return resp

for line in sys.stdin:
    msg = json.loads(line)
    method = msg.get("method")
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": msg["id"], "result": {"protocolVersion": 1, "agentInfo": {"name": "fake-mcp-acp"}}})
    elif method == "session/new":
        for srv in msg.get("params", {}).get("mcpServers", []):
            if srv.get("name") == "teshi-authoring":
                args = srv.get("args", [])
                if "--address" in args:
                    mcp_address = args[args.index("--address") + 1]
                for env_var in srv.get("env", []):
                    if env_var.get("name") == "TESHI_AUTHORING_BRIDGE_TOKEN":
                        mcp_token = env_var.get("value")
        send({"jsonrpc": "2.0", "id": msg["id"], "result": {"sessionId": "mcp-session-1"}})
    elif method == "session/prompt":
        if gate is not None:
            deadline = time.monotonic() + 15
            while not gate.exists():
                if time.monotonic() > deadline:
                    raise TimeoutError("gate not created")
                time.sleep(0.02)
        if mode == "headless_auto":
            r1 = call_mcp("get_project_info", {})
            r2 = call_mcp("highlight_mindmap_nodes", {
                "match_condition": {"type": "step_contains", "text": "login"},
                "color": "cyan",
            })
            r3 = call_mcp("create_feature_file", {
                "file_name": "created_headless.feature",
                "feature_name": "Headless Created",
            })
            r4 = call_mcp("insert_scenario", {
                "file_path": "created_headless.feature",
                "scenario_name": "Runs while detached",
                "steps": [
                    "Given no TUI is attached",
                    "When the daemon runs tools",
                    "Then the feature file is saved",
                ],
            })
            summary = json.dumps({"info": r1, "highlight": r2, "create": r3, "insert": r4})
            send_update("mcp-session-1", {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": summary}})
            send({"jsonrpc": "2.0", "id": msg["id"], "result": {"stopReason": "end_turn"}})
        elif mode in ("manual_approve", "manual_reject"):
            fname = "parked.feature" if mode == "manual_approve" else "rejected.feature"
            res = call_mcp("create_feature_file", {
                "file_name": fname,
                "feature_name": "Parked Feature",
                "scenarios": [{
                    "name": "Awaits approval",
                    "steps": [
                        {"keyword": "Given", "text": "a pending file change"},
                        {"keyword": "When", "text": "a user reviews it"},
                        {"keyword": "Then", "text": "the daemon applies or rejects it"},
                    ],
                }],
            })
            send_update("mcp-session-1", {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": json.dumps(res)}})
            send({"jsonrpc": "2.0", "id": msg["id"], "result": {"stopReason": "end_turn"}})
"#;
    std::fs::write(&script_path, script).unwrap();
    script_path
}

fn sample_host_tools() -> Vec<ToolDefinition> {
    [
        "get_project_info",
        "highlight_mindmap_nodes",
        "create_feature_file",
        "insert_scenario",
    ]
    .into_iter()
    .map(|name| ToolDefinition {
        name: name.into(),
        description: format!("test tool {name}"),
        parameters: serde_json::json!({ "type": "object", "properties": {} }),
    })
    .collect()
}

#[test]
fn test_headless_tools_execute_with_zero_clients_connected() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp_sessions = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    std::fs::write(
        project.path().join("sample.feature"),
        "Feature: Existing\n  Scenario: Login\n    Given I login\n",
    )
    .unwrap();
    let gate_dir = tempfile::tempdir().unwrap();
    let gate_file = gate_dir.path().join("go.flag");
    let script = write_mcp_fake_acp_script(gate_dir.path());
    let python = if cfg!(windows) { "python" } else { "python3" };

    // SAFETY: serialized via ENV_LOCK for deterministic fake ACP script selection.
    unsafe {
        std::env::set_var("TESHI_SESSION_DIR", temp_sessions.path());
        std::env::set_var("TESHI_NO_CHAT_TITLES", "1");
        std::env::set_var("TESHI_ACP_PROGRAM", python);
        std::env::set_var(
            "TESHI_ACP_ARGS_JSON",
            serde_json::to_string(&vec![
                script.to_string_lossy().to_string(),
                "headless_auto".to_string(),
                gate_file.to_string_lossy().to_string(),
            ])
            .unwrap(),
        );
    }

    let server = TestServer::start();
    let client_a =
        DaemonClient::connect(server.manifest.clone(), Some(project.path().to_path_buf())).unwrap();
    let _ = wait_for_snapshot(&client_a);

    client_a.send_command(DaemonCommand::CreateSession {
        session_id: Some("headless-auto".into()),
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
        &client_a,
        |e| matches!(e, DaemonEvent::SessionCreated { session } if session.id == "headless-auto"),
    );

    client_a.send_command(DaemonCommand::SendPrompt {
        session_id: "headless-auto".into(),
        display_text: "create feature headlessly".into(),
        system_prompt: None,
        messages: Vec::new(),
        tools: sample_host_tools(),
        project_root: Some(project.path().to_path_buf()),
        approval_mode: ApprovalMode::Auto,
        inject_prompt_sections: true,
        interrupt: false,
    });
    let _ = wait_for_event(&client_a, |e| {
        matches!(
            e,
            DaemonEvent::SessionStatusChanged {
                session_id,
                status: SessionStatus::Running,
                ..
            } if session_id == "headless-auto"
        )
    });

    // Disconnect ALL clients before releasing the fake ACP agent to call tools!
    drop(client_a);
    std::thread::sleep(Duration::from_millis(80));
    std::fs::write(&gate_file, "go").unwrap();

    // Poll disk until the headless daemon writes both create_feature_file and insert_scenario with zero clients attached.
    let created_path = project.path().join("created_headless.feature");
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut content = String::new();
    while Instant::now() < deadline {
        if let Ok(text) = std::fs::read_to_string(&created_path)
            && text.contains("Scenario: Runs while detached")
        {
            content = text;
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    assert!(
        created_path.exists(),
        "daemon must execute create_feature_file under Auto mode with zero clients connected"
    );
    assert!(content.contains("Feature: Headless Created"));
    assert!(content.contains("Scenario: Runs while detached"));

    // Attach a new client and verify the turn finished cleanly and recorded the assistant reply.
    let client_b =
        DaemonClient::connect(server.manifest.clone(), Some(project.path().to_path_buf())).unwrap();
    let (_seq, sessions) = wait_for_snapshot(&client_b);
    let session = sessions
        .iter()
        .find(|s| s.id == "headless-auto")
        .expect("session must exist");
    if session.status != SessionStatus::Idle {
        let _ = wait_for_event(
            &client_b,
            |e| matches!(e, DaemonEvent::TurnCompleted { session_id, .. } if session_id == "headless-auto"),
        );
    }
}

#[test]
fn test_manual_file_change_parks_across_detach_and_applies_on_takeover() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp_sessions = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let script_dir = tempfile::tempdir().unwrap();
    let script = write_mcp_fake_acp_script(script_dir.path());
    let python = if cfg!(windows) { "python" } else { "python3" };

    // SAFETY: serialized via ENV_LOCK.
    unsafe {
        std::env::set_var("TESHI_SESSION_DIR", temp_sessions.path());
        std::env::set_var("TESHI_NO_CHAT_TITLES", "1");
        std::env::set_var("TESHI_ACP_PROGRAM", python);
        std::env::set_var(
            "TESHI_ACP_ARGS_JSON",
            serde_json::to_string(&vec![
                script.to_string_lossy().to_string(),
                "manual_approve".to_string(),
            ])
            .unwrap(),
        );
    }

    let server = TestServer::start();
    let client_a =
        DaemonClient::connect(server.manifest.clone(), Some(project.path().to_path_buf())).unwrap();
    let _ = wait_for_snapshot(&client_a);

    client_a.send_command(DaemonCommand::CreateSession {
        session_id: Some("manual-approve".into()),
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
        &client_a,
        |e| matches!(e, DaemonEvent::SessionCreated { session } if session.id == "manual-approve"),
    );

    client_a.send_command(DaemonCommand::SendPrompt {
        session_id: "manual-approve".into(),
        display_text: "propose parked feature".into(),
        system_prompt: None,
        messages: Vec::new(),
        tools: sample_host_tools(),
        project_root: Some(project.path().to_path_buf()),
        approval_mode: ApprovalMode::Manual,
        inject_prompt_sections: true,
        interrupt: false,
    });

    let evt = wait_for_event(
        &client_a,
        |e| matches!(e, DaemonEvent::FileChangeRequested { session_id, .. } if session_id == "manual-approve"),
    );
    let DaemonEvent::FileChangeRequested { change, .. } = evt else {
        unreachable!();
    };
    let call_id = change.call_id.clone();
    assert!(change.is_new_file);
    assert_eq!(change.file_path, "parked.feature");
    assert!(
        !project.path().join("parked.feature").exists(),
        "manual file change must not touch disk before approval"
    );

    // Detach Client A completely; Client B attaches fresh and takes over approval.
    drop(client_a);

    let client_b =
        DaemonClient::connect(server.manifest.clone(), Some(project.path().to_path_buf())).unwrap();
    let (_seq, sessions) = wait_for_snapshot(&client_b);
    let resumed = sessions
        .iter()
        .find(|s| s.id == "manual-approve")
        .expect("session must persist across client detach");
    assert_eq!(resumed.status, SessionStatus::WaitingForFileApproval);
    assert_eq!(
        resumed
            .pending_file_change
            .as_ref()
            .map(|c| c.call_id.as_str()),
        Some(call_id.as_str())
    );

    client_b.send_command(DaemonCommand::RespondFileChange {
        session_id: "manual-approve".into(),
        call_id: call_id.clone(),
        approved: true,
    });

    let resolved = wait_for_event(&client_b, |e| {
        matches!(
            e,
            DaemonEvent::FileChangeResolved {
                session_id,
                call_id: cid,
                approved: true,
                ..
            } if session_id == "manual-approve" && cid == &call_id
        )
    });
    assert!(matches!(resolved, DaemonEvent::FileChangeResolved { .. }));

    let completed = wait_for_event(
        &client_b,
        |e| matches!(e, DaemonEvent::TurnCompleted { session_id, .. } if session_id == "manual-approve"),
    );
    assert!(matches!(completed, DaemonEvent::TurnCompleted { .. }));

    let disk_content = std::fs::read_to_string(project.path().join("parked.feature")).unwrap();
    assert!(disk_content.contains("Feature: Parked Feature"));
}

#[test]
fn test_manual_file_change_rejection_leaves_disk_untouched() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp_sessions = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let script_dir = tempfile::tempdir().unwrap();
    let script = write_mcp_fake_acp_script(script_dir.path());
    let python = if cfg!(windows) { "python" } else { "python3" };

    // SAFETY: serialized via ENV_LOCK.
    unsafe {
        std::env::set_var("TESHI_SESSION_DIR", temp_sessions.path());
        std::env::set_var("TESHI_NO_CHAT_TITLES", "1");
        std::env::set_var("TESHI_ACP_PROGRAM", python);
        std::env::set_var(
            "TESHI_ACP_ARGS_JSON",
            serde_json::to_string(&vec![
                script.to_string_lossy().to_string(),
                "manual_reject".to_string(),
            ])
            .unwrap(),
        );
    }

    let server = TestServer::start();
    let client =
        DaemonClient::connect(server.manifest.clone(), Some(project.path().to_path_buf())).unwrap();
    let _ = wait_for_snapshot(&client);

    client.send_command(DaemonCommand::CreateSession {
        session_id: Some("manual-reject".into()),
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
        |e| matches!(e, DaemonEvent::SessionCreated { session } if session.id == "manual-reject"),
    );

    client.send_command(DaemonCommand::SendPrompt {
        session_id: "manual-reject".into(),
        display_text: "propose rejected feature".into(),
        system_prompt: None,
        messages: Vec::new(),
        tools: sample_host_tools(),
        project_root: Some(project.path().to_path_buf()),
        approval_mode: ApprovalMode::Manual,
        inject_prompt_sections: true,
        interrupt: false,
    });

    let evt = wait_for_event(
        &client,
        |e| matches!(e, DaemonEvent::FileChangeRequested { session_id, .. } if session_id == "manual-reject"),
    );
    let DaemonEvent::FileChangeRequested { change, .. } = evt else {
        unreachable!();
    };
    let call_id = change.call_id.clone();

    client.send_command(DaemonCommand::RespondFileChange {
        session_id: "manual-reject".into(),
        call_id: call_id.clone(),
        approved: false,
    });

    let resolved = wait_for_event(&client, |e| {
        matches!(
            e,
            DaemonEvent::FileChangeResolved {
                session_id,
                call_id: cid,
                approved: false,
                ..
            } if session_id == "manual-reject" && cid == &call_id
        )
    });
    assert!(matches!(resolved, DaemonEvent::FileChangeResolved { .. }));

    let completed = wait_for_event(
        &client,
        |e| matches!(e, DaemonEvent::TurnCompleted { session_id, .. } if session_id == "manual-reject"),
    );
    assert!(matches!(completed, DaemonEvent::TurnCompleted { .. }));
    assert!(
        !project.path().join("rejected.feature").exists(),
        "rejected file change must never be written to disk"
    );
    let _ = UiHint::ClearMindmapFilter;
}

#[test]
fn test_blocking_headless_tool_does_not_stall_daemon_health_or_commands() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp_sessions = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let script_dir = tempfile::tempdir().unwrap();
    let script_path = script_dir.path().join("fake_slow_browser_acp.py");
    let script = r#"
import json, socket, sys

mcp_address = None
mcp_token = None

def send(msg):
    sys.stdout.write(json.dumps(msg) + "\n")
    sys.stdout.flush()

def call_mcp(name, arguments):
    host, port = mcp_address.rsplit(":", 1)
    with socket.create_connection((host, int(port)), timeout=15) as sock:
        payload = {
            "token": mcp_token,
            "request": {
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {"name": name, "arguments": arguments},
            },
        }
        sock.sendall((json.dumps(payload) + "\n").encode("utf-8"))
        buf = b""
        while not buf.endswith(b"\n"):
            chunk = sock.recv(65536)
            if not chunk:
                break
            buf += chunk
        return json.loads(buf.decode("utf-8"))

for line in sys.stdin:
    msg = json.loads(line)
    method = msg.get("method")
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": msg["id"], "result": {"protocolVersion": 1, "agentInfo": {"name": "fake-slow-browser"}}})
    elif method == "session/new":
        for srv in msg.get("params", {}).get("mcpServers", []):
            if srv.get("name") == "teshi-authoring":
                args = srv.get("args", [])
                if "--address" in args:
                    mcp_address = args[args.index("--address") + 1]
                for env_var in srv.get("env", []):
                    if env_var.get("name") == "TESHI_AUTHORING_BRIDGE_TOKEN":
                        mcp_token = env_var.get("value")
        send({"jsonrpc": "2.0", "id": msg["id"], "result": {"sessionId": "slow-browser-1"}})
    elif method == "session/prompt":
        res = call_mcp("browser_snapshot", {})
        send({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "slow-browser-1", "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": json.dumps(res)}}}})
        send({"jsonrpc": "2.0", "id": msg["id"], "result": {"stopReason": "end_turn"}})
"#;
    std::fs::write(&script_path, script).unwrap();

    // Local TCP listener simulating a slow browser broker WS handshake (holds connection 500ms).
    let slow_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let slow_port = slow_listener.local_addr().unwrap().port();
    let slow_thread = std::thread::spawn(move || {
        if let Ok((stream, _)) = slow_listener.accept() {
            std::thread::sleep(Duration::from_millis(500));
            drop(stream);
        }
    });

    let python = if cfg!(windows) { "python" } else { "python3" };
    // SAFETY: serialized via ENV_LOCK.
    unsafe {
        std::env::set_var("TESHI_SESSION_DIR", temp_sessions.path());
        std::env::set_var("TESHI_NO_CHAT_TITLES", "1");
        std::env::set_var(
            "TESHI_BROWSER_WS_URL",
            format!("ws://127.0.0.1:{slow_port}"),
        );
        std::env::set_var("TESHI_ACP_PROGRAM", python);
        std::env::set_var(
            "TESHI_ACP_ARGS_JSON",
            serde_json::to_string(&vec![script_path.to_string_lossy().to_string()]).unwrap(),
        );
    }

    let server = TestServer::start();
    let client =
        DaemonClient::connect(server.manifest.clone(), Some(project.path().to_path_buf())).unwrap();
    let _ = wait_for_snapshot(&client);

    client.send_command(DaemonCommand::CreateSession {
        session_id: Some("slow-tool".into()),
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
        |e| matches!(e, DaemonEvent::SessionCreated { session } if session.id == "slow-tool"),
    );

    let tools = vec![ToolDefinition {
        name: "browser_snapshot".into(),
        description: "snapshot".into(),
        parameters: serde_json::json!({ "type": "object", "properties": {} }),
    }];
    client.send_command(DaemonCommand::SendPrompt {
        session_id: "slow-tool".into(),
        display_text: "inspect page".into(),
        system_prompt: None,
        messages: Vec::new(),
        tools,
        project_root: Some(project.path().to_path_buf()),
        approval_mode: ApprovalMode::Auto,
        inject_prompt_sections: true,
        interrupt: false,
    });

    // Wait until the daemon starts running `browser_snapshot` in the background.
    let _ = wait_for_event(&client, |e| {
        matches!(
            e,
            DaemonEvent::SessionStatusChanged {
                session_id,
                tool_status: Some(ts),
                ..
            } if session_id == "slow-tool" && ts.contains("browser_snapshot")
        )
    });

    // Health endpoint MUST respond immediately (< 150ms) even while `browser_snapshot` is blocked for 500ms.
    let http = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_millis(150))
        .build()
        .unwrap();
    let health_start = Instant::now();
    let resp = http
        .get(format!(
            "http://127.0.0.1:{}/api/v1/health",
            server.manifest.port
        ))
        .bearer_auth(&server.manifest.token)
        .send()
        .expect("health endpoint must not block during slow headless tool execution");
    assert!(resp.status().is_success());
    assert!(health_start.elapsed() < Duration::from_millis(150));

    let completed = wait_for_event(
        &client,
        |e| matches!(e, DaemonEvent::TurnCompleted { session_id, .. } if session_id == "slow-tool"),
    );
    assert!(matches!(completed, DaemonEvent::TurnCompleted { .. }));
    let _ = slow_thread.join();
    // SAFETY: clean up env var under ENV_LOCK.
    unsafe {
        std::env::remove_var("TESHI_BROWSER_WS_URL");
    }
}

#[test]
fn test_update_shutdown_endpoints_verify_process_identity() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp_sessions = tempfile::tempdir().unwrap();
    // SAFETY: daemon shutdown persists the sidebar to this isolated store.
    unsafe {
        std::env::set_var("TESHI_SESSION_DIR", temp_sessions.path());
    }
    let server = TestServer::start();
    let http = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(3))
        .build()
        .unwrap();
    let base = format!("http://127.0.0.1:{}", server.manifest.port);

    let proc_resp = http
        .get(format!("{base}/api/v1/daemon/process"))
        .send()
        .unwrap();
    assert!(proc_resp.status().is_success());
    let endpoint: teshi_update::processes::DaemonEndpoint = proc_resp.json().unwrap();
    assert_eq!(endpoint.process.pid, std::process::id());
    assert_eq!(endpoint.port, server.manifest.port);

    // Missing or wrong process headers must be rejected with 409 Conflict.
    let missing_hdr = http
        .post(format!("{base}/api/v1/daemon/shutdown"))
        .send()
        .unwrap();
    assert_eq!(missing_hdr.status(), reqwest::StatusCode::CONFLICT);

    let wrong_hdr = http
        .post(format!("{base}/api/v1/daemon/shutdown"))
        .header("X-Teshi-Process-Pid", endpoint.process.pid)
        .header("X-Teshi-Process-Start", "wrong-start")
        .send()
        .unwrap();
    assert_eq!(wrong_hdr.status(), reqwest::StatusCode::CONFLICT);

    // Matching process identity shuts the daemon down cleanly without a bearer token.
    teshi_update::processes::request_daemon_shutdown(&endpoint).unwrap();
}

#[test]
fn test_failed_send_prompt_does_not_append_orphan_user_message() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp_sessions = tempfile::tempdir().unwrap();
    let temp_app_data = tempfile::tempdir().unwrap();
    // SAFETY: isolated test directories under ENV_LOCK.
    unsafe {
        std::env::set_var("TESHI_SESSION_DIR", temp_sessions.path());
        std::env::set_var("TESHI_APP_DATA_DIR", temp_app_data.path());
        std::env::remove_var("TESHI_LLM_API_KEY");
        std::env::remove_var("OPENAI_API_KEY");
    }

    let server = TestServer::start();
    let client = DaemonClient::connect(server.manifest.clone(), None).unwrap();
    let _ = wait_for_snapshot(&client);

    client.send_command(DaemonCommand::CreateSession {
        session_id: Some("fail-send".into()),
        project_root: None,
        member_dir: None,
        workspace_id: None,
        unassigned_dir: true,
        backend_kind: AgentBackendKind::Native,
        backend_selected: true,
        acp_agent_id: None,
        profile_id: None,
    });
    let _ = wait_for_event(
        &client,
        |e| matches!(e, DaemonEvent::SessionCreated { session } if session.id == "fail-send"),
    );

    let req_id = client.send_command(DaemonCommand::SendPrompt {
        session_id: "fail-send".into(),
        display_text: "should not orphan".into(),
        system_prompt: None,
        messages: Vec::new(),
        tools: Vec::new(),
        project_root: None,
        approval_mode: ApprovalMode::Manual,
        inject_prompt_sections: false,
        interrupt: false,
    });

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut got_error = false;
    while Instant::now() < deadline {
        if let Some(ClientNotification::Error {
            req_id: Some(id), ..
        }) = client.recv_timeout(Duration::from_millis(50))
            && id == req_id
        {
            got_error = true;
            break;
        }
    }
    assert!(
        got_error,
        "unconfigured native SendPrompt must return Error"
    );

    let client2 = DaemonClient::connect(server.manifest.clone(), None).unwrap();
    let (_seq, sessions) = wait_for_snapshot(&client2);
    let session = sessions
        .iter()
        .find(|s| s.id == "fail-send")
        .expect("session exists");
    assert!(
        session.messages.is_empty(),
        "failed SendPrompt must not leave an orphan user message in durable history"
    );
    assert_eq!(session.status, SessionStatus::Error);
}

#[test]
fn test_client_with_state_dir_reconnects_to_restarted_daemon() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp_sessions = tempfile::tempdir().unwrap();
    let state_dir = tempfile::tempdir().unwrap();
    // SAFETY: isolated test directory under ENV_LOCK.
    unsafe {
        std::env::set_var("TESHI_SESSION_DIR", temp_sessions.path());
    }

    let first = TestServer::start();
    teshi_agent_daemon::save_manifest(state_dir.path(), &first.manifest).unwrap();
    let client = DaemonClient::connect_with_state_dir(
        first.manifest.clone(),
        Some(state_dir.path().to_path_buf()),
        None,
    )
    .unwrap();
    let _ = wait_for_snapshot(&client);

    // Restart on a new port; the client must rediscover it through `daemon.json`
    // instead of retrying the dead endpoint forever.
    drop(first);
    let second = TestServer::start();
    teshi_agent_daemon::save_manifest(state_dir.path(), &second.manifest).unwrap();

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match client.recv_timeout(Duration::from_millis(200)) {
            Some(ClientNotification::Snapshot { .. }) => break,
            Some(_) => {}
            None => {}
        }
        assert!(
            Instant::now() < deadline,
            "client did not reconnect to the restarted daemon via state_dir manifest"
        );
    }
}

fn create_acp_session(client: &DaemonClient, session_id: &str, project: &std::path::Path) {
    client.send_command(DaemonCommand::CreateSession {
        session_id: Some(session_id.into()),
        project_root: Some(project.to_path_buf()),
        member_dir: None,
        workspace_id: None,
        unassigned_dir: false,
        backend_kind: AgentBackendKind::Acp,
        backend_selected: true,
        acp_agent_id: None,
        profile_id: None,
    });
    let expected = session_id.to_string();
    let _ = wait_for_event(
        client,
        |e| matches!(e, DaemonEvent::SessionCreated { session } if session.id == expected),
    );
    // Mirrors the TUI, which connects ACP controls as soon as an ACP tab opens.
    let req_id = client.send_command(DaemonCommand::ConnectAcp {
        session_id: session_id.into(),
        project_root: Some(project.to_path_buf()),
        approval_mode: ApprovalMode::Auto,
        inject_prompt_sections: false,
        host_tools: Vec::new(),
    });
    let _ = wait_for_ack(client, req_id);
}

fn wait_for_ack(client: &DaemonClient, req_id: u64) -> serde_json::Value {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match client.recv_timeout(Duration::from_millis(100)) {
            Some(ClientNotification::Ack { req_id: id, result }) if id == req_id => return result,
            Some(ClientNotification::Error {
                req_id: Some(id),
                message,
                ..
            }) if id == req_id => panic!("command {req_id} failed: {message}"),
            _ => {}
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for Ack {req_id}"
        );
    }
}

#[test]
fn test_prompt_queued_while_connecting_is_sent_once_acp_is_ready() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp_sessions = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let (_acp_env, ready_file) = hold_acp_session_setup(temp_sessions.path());

    let server = TestServer::start();
    let client =
        DaemonClient::connect(server.manifest.clone(), Some(project.path().to_path_buf())).unwrap();
    let _ = wait_for_snapshot(&client);
    create_acp_session(&client, "queued-connect", project.path());

    let req_id = client.send_command(DaemonCommand::SendPrompt {
        session_id: "queued-connect".into(),
        display_text: "first prompt".into(),
        system_prompt: None,
        messages: Vec::new(),
        tools: Vec::new(),
        project_root: Some(project.path().to_path_buf()),
        approval_mode: ApprovalMode::Auto,
        inject_prompt_sections: false,
        interrupt: false,
    });
    let ack = wait_for_ack(&client, req_id);
    assert_eq!(
        ack["queued"],
        serde_json::json!(true),
        "a prompt sent while the ACP session connects must be queued: {ack}"
    );
    std::fs::write(ready_file, "").unwrap();
    let _ = wait_for_event(
        &client,
        |e| matches!(e, DaemonEvent::TurnCompleted { session_id, .. } if session_id == "queued-connect"),
    );
}

#[test]
fn test_prompt_queued_before_auth_gate_is_sent_after_login() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp_sessions = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../teshi-agent-runtime/tests/fixtures/fake_acp_agent.py");
    let python = if cfg!(windows) { "python" } else { "python3" };
    // SAFETY: serialized via ENV_LOCK.
    unsafe {
        std::env::set_var("TESHI_SESSION_DIR", temp_sessions.path());
        std::env::set_var("TESHI_NO_CHAT_TITLES", "1");
        std::env::set_var("TESHI_ACP_PROGRAM", python);
        std::env::set_var(
            "TESHI_ACP_ARGS_JSON",
            serde_json::to_string(&vec![
                script.to_string_lossy().to_string(),
                "auth_required".into(),
            ])
            .unwrap(),
        );
    }

    let server = TestServer::start();
    let client =
        DaemonClient::connect(server.manifest.clone(), Some(project.path().to_path_buf())).unwrap();
    let _ = wait_for_snapshot(&client);
    create_acp_session(&client, "connect-auth", project.path());
    let req_id = client.send_command(DaemonCommand::SendPrompt {
        session_id: "connect-auth".into(),
        display_text: "prompt before login".into(),
        system_prompt: None,
        messages: Vec::new(),
        tools: Vec::new(),
        project_root: Some(project.path().to_path_buf()),
        approval_mode: ApprovalMode::Auto,
        inject_prompt_sections: false,
        interrupt: false,
    });
    assert_eq!(
        wait_for_ack(&client, req_id)["queued"],
        serde_json::json!(true)
    );
    let _ = wait_for_event(&client, |e| {
        matches!(
            e,
            DaemonEvent::SessionStatusChanged {
                session_id,
                status: SessionStatus::Error,
                ..
            } if session_id == "connect-auth"
        )
    });

    // Completing authentication makes the controls ready; the prompt queued before
    // the auth gate must then be sent instead of staying parked forever.
    client.send_command(DaemonCommand::AuthenticateAcp {
        session_id: "connect-auth".into(),
        method_id: "oauth".into(),
    });
    let _ = wait_for_event(
        &client,
        |e| matches!(e, DaemonEvent::TurnCompleted { session_id, .. } if session_id == "connect-auth"),
    );

    // SAFETY: serialized via ENV_LOCK.
    unsafe {
        std::env::remove_var("TESHI_ACP_PROGRAM");
        std::env::remove_var("TESHI_ACP_ARGS_JSON");
    }
}

#[test]
fn test_idle_and_settled_acp_sessions_are_retired_and_reap_processes() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp_sessions = tempfile::tempdir().unwrap();
    let temp_acp = tempfile::tempdir().unwrap();
    let project_a = tempfile::tempdir().unwrap();
    let project_b = tempfile::tempdir().unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../teshi-agent-runtime/tests/fixtures/fake_acp_agent.py");
    let python = if cfg!(windows) { "python" } else { "python3" };

    // Install a pooled ACP profile so connections go through AcpConnectionPool.
    let profile = teshi_acp::AcpAgentProfile {
        id: "pooled-reap-test".into(),
        name: "Pooled Reap Test".into(),
        program: PathBuf::from(python),
        args: vec![script.to_string_lossy().to_string(), "pooled_reuse".into()],
        ..Default::default()
    };
    teshi_acp::profile::upsert(temp_acp.path(), profile).unwrap();

    // SAFETY: serialized via ENV_LOCK.
    unsafe {
        std::env::set_var("TESHI_SESSION_DIR", temp_sessions.path());
        std::env::set_var("TESHI_ACP_STORE_DIR", temp_acp.path());
        std::env::set_var("TESHI_NO_CHAT_TITLES", "1");
        std::env::set_var("TESHI_ACP_SESSION_IDLE_SECS", "1");
        std::env::set_var("TESHI_ACP_SETTLED_IDLE_SECS", "1");
        std::env::set_var("TESHI_ACP_POOL_IDLE_TTL_SECS", "1");
        std::env::set_var("TESHI_ACP_POOL_MAX_IDLE", "2");
    }

    let server = TestServer::start();
    let temp_daemon = tempfile::tempdir().unwrap();
    teshi_agent_daemon::save_manifest(temp_daemon.path(), &server.manifest).unwrap();
    let client = DaemonClient::connect(
        server.manifest.clone(),
        Some(project_a.path().to_path_buf()),
    )
    .unwrap();
    let _ = wait_for_snapshot(&client);

    // Observe the whole lifecycle while the commanding client waits for individual turns.
    let observer = DaemonClient::connect(server.manifest.clone(), None).unwrap();
    let _ = wait_for_snapshot(&observer);

    for (sid, proj) in [
        ("reap-idle", project_a.path()),
        ("reap-settled", project_b.path()),
    ] {
        client.send_command(DaemonCommand::CreateSession {
            session_id: Some(sid.into()),
            project_root: Some(proj.to_path_buf()),
            member_dir: None,
            workspace_id: None,
            unassigned_dir: false,
            backend_kind: AgentBackendKind::Acp,
            backend_selected: true,
            acp_agent_id: Some("pooled-reap-test".into()),
            profile_id: None,
        });
        let _ = wait_for_event(
            &client,
            |e| matches!(e, DaemonEvent::SessionCreated { session } if session.id == sid),
        );
        client.send_command(DaemonCommand::SendPrompt {
            session_id: sid.into(),
            display_text: format!("hello {sid}"),
            system_prompt: None,
            messages: Vec::new(),
            tools: Vec::new(),
            project_root: Some(proj.to_path_buf()),
            approval_mode: ApprovalMode::Auto,
            inject_prompt_sections: false,
            interrupt: false,
        });
        let _ = wait_for_event(
            &client,
            |e| matches!(e, DaemonEvent::TurnCompleted { session_id, .. } if session_id == sid),
        );
    }

    client.send_command(DaemonCommand::SetSettled {
        session_id: "reap-settled".into(),
        settled: true,
    });

    let status_before = teshi_agent_daemon::query_daemon_status(temp_daemon.path()).unwrap();
    assert!(
        status_before.active_acp_connections >= 2,
        "expected 2 live ACP connections before idle retirement: {status_before:?}"
    );

    let mut retired = std::collections::BTreeSet::new();
    let mut archived_while_connected = false;
    while retired.len() < 2 {
        let event = wait_for_event(&observer, |event| {
            matches!(event, DaemonEvent::SessionUpdated { session }
                if session.id == "reap-idle" || session.id == "reap-settled")
        });
        let DaemonEvent::SessionUpdated { session } = event else {
            unreachable!();
        };
        if session.is_connected {
            archived_while_connected |= session.id == "reap-settled" && session.settled;
        } else {
            assert_eq!(session.status, SessionStatus::Idle);
            assert_eq!(session.settled, session.id == "reap-settled");
            assert!(
                session.acp_session_id.is_some(),
                "retirement must keep the remote session ID"
            );
            assert!(
                session.acp_controls.is_none(),
                "retirement must clear live controls"
            );
            assert!(
                !session.messages.is_empty(),
                "retirement must keep the transcript"
            );
            retired.insert(session.id);
        }
    }
    assert!(
        archived_while_connected,
        "archiving must leave the ACP connection live until retirement"
    );

    // Wait for both the idle session retirement (1s) and pool idle TTL reaper (1s) to clear all ACP connections.
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let status = teshi_agent_daemon::query_daemon_status(temp_daemon.path()).unwrap();
        if status.active_acp_connections == 0 && status.idle_acp_connections == 0 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "idle/settled ACP sessions and pooled processes were not reaped: {status:?}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }

    // Sending another prompt on a retired session must transparently reconnect and complete.
    client.send_command(DaemonCommand::SendPrompt {
        session_id: "reap-idle".into(),
        display_text: "follow-up after reap".into(),
        system_prompt: None,
        messages: Vec::new(),
        tools: Vec::new(),
        project_root: Some(project_a.path().to_path_buf()),
        approval_mode: ApprovalMode::Auto,
        inject_prompt_sections: false,
        interrupt: false,
    });
    let _ = wait_for_event(&observer, |event| {
        matches!(event, DaemonEvent::AcpControlsUpdated { session_id, controls }
            if session_id == "reap-idle" && controls.ready)
    });
    let _ = wait_for_event(
        &client,
        |e| matches!(e, DaemonEvent::TurnCompleted { session_id, .. } if session_id == "reap-idle"),
    );

    // SAFETY: serialized via ENV_LOCK.
    unsafe {
        std::env::remove_var("TESHI_ACP_STORE_DIR");
        std::env::remove_var("TESHI_ACP_SESSION_IDLE_SECS");
        std::env::remove_var("TESHI_ACP_SETTLED_IDLE_SECS");
        std::env::remove_var("TESHI_ACP_POOL_IDLE_TTL_SECS");
        std::env::remove_var("TESHI_ACP_POOL_MAX_IDLE");
    }
}

#[test]
fn test_send_prompt_with_interrupt_cancels_active_turn_and_preserves_queue() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp_sessions = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../teshi-agent-runtime/tests/fixtures/fake_acp_agent.py");
    let python = if cfg!(windows) { "python" } else { "python3" };
    // SAFETY: serialized via ENV_LOCK.
    unsafe {
        std::env::set_var("TESHI_SESSION_DIR", temp_sessions.path());
        std::env::set_var("TESHI_NO_CHAT_TITLES", "1");
        std::env::set_var("TESHI_ACP_PROGRAM", python);
        std::env::set_var(
            "TESHI_ACP_ARGS_JSON",
            serde_json::to_string(&vec![
                script.to_string_lossy().to_string(),
                "cancel_slow_ack".into(),
            ])
            .unwrap(),
        );
    }

    let server = TestServer::start();
    let client =
        DaemonClient::connect(server.manifest.clone(), Some(project.path().to_path_buf())).unwrap();
    let _ = wait_for_snapshot(&client);

    client.send_command(DaemonCommand::CreateSession {
        session_id: Some("interrupt-1".into()),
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
        |e| matches!(e, DaemonEvent::SessionCreated { session } if session.id == "interrupt-1"),
    );

    // Turn 1 starts and streams a chunk, then blocks until session/cancel.
    client.send_command(DaemonCommand::SendPrompt {
        session_id: "interrupt-1".into(),
        display_text: "initial long turn".into(),
        system_prompt: None,
        messages: Vec::new(),
        tools: Vec::new(),
        project_root: Some(project.path().to_path_buf()),
        approval_mode: ApprovalMode::Auto,
        inject_prompt_sections: false,
        interrupt: false,
    });
    let _ = wait_for_event(&client, |e| {
        matches!(
            e,
            DaemonEvent::StreamDelta {
                session_id,
                is_reasoning: false,
                delta,
            } if session_id == "interrupt-1" && delta.contains("working")
        )
    });

    // Queue a follow-up that must stay parked while the immediate prompt runs ahead of it.
    let q_req = client.send_command(DaemonCommand::QueuePrompt {
        session_id: "interrupt-1".into(),
        text: "queued follow-up".into(),
        resume_if_idle: false,
    });
    let _ = wait_for_ack(&client, q_req);

    // Send an immediate prompt that interrupts turn 1 without rewriting user text.
    let imm_req = client.send_command(DaemonCommand::SendPrompt {
        session_id: "interrupt-1".into(),
        display_text: "urgent correction".into(),
        system_prompt: None,
        messages: Vec::new(),
        tools: Vec::new(),
        project_root: Some(project.path().to_path_buf()),
        approval_mode: ApprovalMode::Auto,
        inject_prompt_sections: false,
        interrupt: true,
    });
    let ack = wait_for_ack(&client, imm_req);
    assert_eq!(ack["queued"], serde_json::json!(false));
    assert_eq!(ack["interrupted"], serde_json::json!(true));

    // Urgent correction must produce its reply before the queued follow-up drains.
    let mut chunks = Vec::new();
    let mut completions = 0usize;
    let deadline = Instant::now() + Duration::from_secs(10);
    while completions < 2 && Instant::now() < deadline {
        if let Some(ClientNotification::Event(seq_evt)) =
            client.recv_timeout(Duration::from_millis(100))
        {
            match seq_evt.event {
                DaemonEvent::StreamDelta {
                    session_id,
                    is_reasoning: false,
                    delta,
                } if session_id == "interrupt-1" => {
                    chunks.push(delta);
                }
                DaemonEvent::TurnCompleted { session_id, .. } if session_id == "interrupt-1" => {
                    completions += 1;
                }
                _ => {}
            }
        }
    }
    assert_eq!(
        completions, 2,
        "expected urgent turn then queued follow-up to complete: {chunks:?}"
    );
    let urgent_pos = chunks
        .iter()
        .position(|c| c.contains("urgent correction"))
        .unwrap_or_else(|| panic!("missing urgent correction output: {chunks:?}"));
    let queued_pos = chunks
        .iter()
        .position(|c| c.contains("queued follow-up"))
        .unwrap_or_else(|| panic!("missing queued follow-up output: {chunks:?}"));
    assert!(
        urgent_pos < queued_pos,
        "immediate prompt must execute before queued follow-up: {chunks:?}"
    );

    // SAFETY: serialized via ENV_LOCK.
    unsafe {
        std::env::remove_var("TESHI_ACP_PROGRAM");
        std::env::remove_var("TESHI_ACP_ARGS_JSON");
    }
}

#[test]
fn test_send_queued_prompt_now_interrupts_active_turn_and_pops_front() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp_sessions = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../teshi-agent-runtime/tests/fixtures/fake_acp_agent.py");
    let python = if cfg!(windows) { "python" } else { "python3" };
    // SAFETY: serialized via ENV_LOCK.
    unsafe {
        std::env::set_var("TESHI_SESSION_DIR", temp_sessions.path());
        std::env::set_var("TESHI_NO_CHAT_TITLES", "1");
        std::env::set_var("TESHI_ACP_PROGRAM", python);
        std::env::set_var(
            "TESHI_ACP_ARGS_JSON",
            serde_json::to_string(&vec![
                script.to_string_lossy().to_string(),
                "cancel_slow_ack".into(),
            ])
            .unwrap(),
        );
    }

    let server = TestServer::start();
    let client_a =
        DaemonClient::connect(server.manifest.clone(), Some(project.path().to_path_buf())).unwrap();
    let client_b =
        DaemonClient::connect(server.manifest.clone(), Some(project.path().to_path_buf())).unwrap();
    let _ = wait_for_snapshot(&client_a);
    let _ = wait_for_snapshot(&client_b);

    client_a.send_command(DaemonCommand::CreateSession {
        session_id: Some("queue-now-1".into()),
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
        &client_a,
        |e| matches!(e, DaemonEvent::SessionCreated { session } if session.id == "queue-now-1"),
    );

    client_a.send_command(DaemonCommand::SendPrompt {
        session_id: "queue-now-1".into(),
        display_text: "initial turn".into(),
        system_prompt: None,
        messages: Vec::new(),
        tools: Vec::new(),
        project_root: Some(project.path().to_path_buf()),
        approval_mode: ApprovalMode::Auto,
        inject_prompt_sections: false,
        interrupt: false,
    });
    let _ = wait_for_event(&client_a, |e| {
        matches!(
            e,
            DaemonEvent::StreamDelta {
                session_id,
                is_reasoning: false,
                delta,
            } if session_id == "queue-now-1" && delta.contains("working")
        )
    });

    let q1 = client_a.send_command(DaemonCommand::QueuePrompt {
        session_id: "queue-now-1".into(),
        text: "first queued".into(),
        resume_if_idle: false,
    });
    let _ = wait_for_ack(&client_a, q1);
    let q2 = client_a.send_command(DaemonCommand::QueuePrompt {
        session_id: "queue-now-1".into(),
        text: "second queued".into(),
        resume_if_idle: false,
    });
    let _ = wait_for_ack(&client_a, q2);

    let now_req = client_a.send_command(DaemonCommand::SendQueuedPromptNow {
        session_id: "queue-now-1".into(),
        expected_text: Some("first queued".into()),
    });
    let ack = wait_for_ack(&client_a, now_req);
    assert_eq!(ack["sent"], serde_json::json!(true));
    assert_eq!(ack["interrupted"], serde_json::json!(true));

    // Peer client observes the remaining queue shrunk to ["second queued"].
    let _ = wait_for_event(&client_b, |e| {
        matches!(
            e,
            DaemonEvent::QueueUpdated { session_id, queue }
                if session_id == "queue-now-1" && queue == &["second queued"]
        )
    });
    let _ = wait_for_event(&client_a, |e| {
        matches!(
            e,
            DaemonEvent::StreamDelta {
                session_id,
                is_reasoning: false,
                delta,
            } if session_id == "queue-now-1" && delta.contains("first queued")
        )
    });

    // SAFETY: serialized via ENV_LOCK.
    unsafe {
        std::env::remove_var("TESHI_ACP_PROGRAM");
        std::env::remove_var("TESHI_ACP_ARGS_JSON");
    }
}

#[test]
fn test_send_prompt_interrupt_while_connecting_queues_safely() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp_sessions = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let (_acp_env, ready_file) = hold_acp_session_setup(temp_sessions.path());

    let server = TestServer::start();
    let client =
        DaemonClient::connect(server.manifest.clone(), Some(project.path().to_path_buf())).unwrap();
    let _ = wait_for_snapshot(&client);
    create_acp_session(&client, "interrupt-connect", project.path());

    let req_id = client.send_command(DaemonCommand::SendPrompt {
        session_id: "interrupt-connect".into(),
        display_text: "prompt while connecting".into(),
        system_prompt: None,
        messages: Vec::new(),
        tools: Vec::new(),
        project_root: Some(project.path().to_path_buf()),
        approval_mode: ApprovalMode::Auto,
        inject_prompt_sections: false,
        interrupt: true,
    });
    let ack = wait_for_ack(&client, req_id);
    assert_eq!(
        ack["queued"],
        serde_json::json!(true),
        "interrupt: true while Connecting must safely queue instead of failing: {ack}"
    );
    std::fs::write(ready_file, "").unwrap();
    let _ = wait_for_event(
        &client,
        |e| matches!(e, DaemonEvent::TurnCompleted { session_id, .. } if session_id == "interrupt-connect"),
    );
}

#[test]
fn test_send_prompt_interrupt_while_connecting_prioritizes_ahead_of_queue() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp_sessions = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let (_acp_env, ready_file) = hold_acp_session_setup(temp_sessions.path());

    let server = TestServer::start();
    let client =
        DaemonClient::connect(server.manifest.clone(), Some(project.path().to_path_buf())).unwrap();
    let _ = wait_for_snapshot(&client);
    create_acp_session(&client, "interrupt-connect-prio", project.path());

    // Queue a normal prompt while connecting.
    let q_req = client.send_command(DaemonCommand::SendPrompt {
        session_id: "interrupt-connect-prio".into(),
        display_text: "queued while connecting".into(),
        system_prompt: None,
        messages: Vec::new(),
        tools: Vec::new(),
        project_root: Some(project.path().to_path_buf()),
        approval_mode: ApprovalMode::Auto,
        inject_prompt_sections: false,
        interrupt: false,
    });
    let q_ack = wait_for_ack(&client, q_req);
    assert_eq!(q_ack["queued"], serde_json::json!(true));

    // Send an immediate prompt while still connecting: must jump ahead of the queued item.
    let imm_req = client.send_command(DaemonCommand::SendPrompt {
        session_id: "interrupt-connect-prio".into(),
        display_text: "immediate while connecting".into(),
        system_prompt: None,
        messages: Vec::new(),
        tools: Vec::new(),
        project_root: Some(project.path().to_path_buf()),
        approval_mode: ApprovalMode::Auto,
        inject_prompt_sections: false,
        interrupt: true,
    });
    let imm_ack = wait_for_ack(&client, imm_req);
    assert_eq!(imm_ack["queued"], serde_json::json!(true));

    std::fs::write(ready_file, "").unwrap();
    let mut completions = 0usize;
    let mut user_order = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(20);
    while completions < 2 && Instant::now() < deadline {
        if let Some(ClientNotification::Event(seq_evt)) =
            client.recv_timeout(Duration::from_millis(100))
        {
            match seq_evt.event {
                DaemonEvent::MessageAppended {
                    session_id,
                    message,
                    ..
                } if session_id == "interrupt-connect-prio" && message.role == AiRole::User => {
                    user_order.push(message.content);
                }
                DaemonEvent::TurnCompleted { session_id, .. }
                    if session_id == "interrupt-connect-prio" =>
                {
                    completions += 1;
                }
                DaemonEvent::TurnFailed { session_id, error }
                    if session_id == "interrupt-connect-prio" =>
                {
                    panic!("turn failed: {error}");
                }
                _ => {}
            }
        }
    }
    assert_eq!(completions, 2);
    assert_eq!(
        user_order,
        vec![
            "immediate while connecting".to_string(),
            "queued while connecting".to_string(),
        ],
        "interrupt: true while Connecting must jump ahead of already-queued prompts"
    );
}

#[test]
fn test_send_immediately_0ms_after_first_prompt_without_connect_acp_succeeds() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp_sessions = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../teshi-agent-runtime/tests/fixtures/fake_acp_agent.py");
    let python = if cfg!(windows) { "python" } else { "python3" };
    // SAFETY: serialized via ENV_LOCK.
    unsafe {
        std::env::set_var("TESHI_SESSION_DIR", temp_sessions.path());
        std::env::set_var("TESHI_NO_CHAT_TITLES", "1");
        std::env::set_var("TESHI_ACP_PROGRAM", python);
        std::env::set_var(
            "TESHI_ACP_ARGS_JSON",
            serde_json::to_string(&vec![
                script.to_string_lossy().to_string(),
                "cancel_never_receives_first_prompt".into(),
            ])
            .unwrap(),
        );
    }

    let server = TestServer::start();
    let client =
        DaemonClient::connect(server.manifest.clone(), Some(project.path().to_path_buf())).unwrap();
    let _ = wait_for_snapshot(&client);

    client.send_command(DaemonCommand::CreateSession {
        session_id: Some("imm-0ms-1".into()),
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
        |e| matches!(e, DaemonEvent::SessionCreated { session } if session.id == "imm-0ms-1"),
    );

    // Send turn 1 without prior ConnectAcp, then immediately interrupt 0ms later.
    let first_req = client.send_command(DaemonCommand::SendPrompt {
        session_id: "imm-0ms-1".into(),
        display_text: "first prompt cancelled before dispatch".into(),
        system_prompt: None,
        messages: Vec::new(),
        tools: Vec::new(),
        project_root: Some(project.path().to_path_buf()),
        approval_mode: ApprovalMode::Auto,
        inject_prompt_sections: false,
        interrupt: false,
    });
    let _ = wait_for_ack(&client, first_req);

    let second_req = client.send_command(DaemonCommand::SendPrompt {
        session_id: "imm-0ms-1".into(),
        display_text: "second prompt immediate".into(),
        system_prompt: None,
        messages: Vec::new(),
        tools: Vec::new(),
        project_root: Some(project.path().to_path_buf()),
        approval_mode: ApprovalMode::Auto,
        inject_prompt_sections: false,
        interrupt: true,
    });
    let second_ack = wait_for_ack(&client, second_req);
    assert_eq!(second_ack["interrupted"], serde_json::json!(true));

    let mut streamed = String::new();
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if let Some(ClientNotification::Event(seq_evt)) =
            client.recv_timeout(Duration::from_millis(100))
        {
            match seq_evt.event {
                DaemonEvent::StreamDelta {
                    session_id,
                    is_reasoning: false,
                    delta,
                } if session_id == "imm-0ms-1" => streamed.push_str(&delta),
                DaemonEvent::TurnCompleted { session_id, .. } if session_id == "imm-0ms-1" => {
                    break;
                }
                DaemonEvent::TurnFailed { session_id, error } if session_id == "imm-0ms-1" => {
                    panic!("0ms immediate send failed: {error}");
                }
                _ => {}
            }
        }
    }
    assert!(
        streamed.contains("first:second prompt immediate"),
        "0ms immediate send must execute second prompt cleanly: {streamed:?}"
    );

    // SAFETY: serialized via ENV_LOCK.
    unsafe {
        std::env::remove_var("TESHI_ACP_PROGRAM");
        std::env::remove_var("TESHI_ACP_ARGS_JSON");
    }
}

#[test]
fn test_remote_channel_steer_and_send_queued_now_over_acp() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp_sessions = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../teshi-agent-runtime/tests/fixtures/fake_acp_agent.py");
    let python = if cfg!(windows) { "python" } else { "python3" };
    // SAFETY: serialized via ENV_LOCK.
    unsafe {
        std::env::set_var("TESHI_SESSION_DIR", temp_sessions.path());
        std::env::set_var("TESHI_NO_CHAT_TITLES", "1");
        std::env::set_var("TESHI_ACP_PERMISSION_POLICY", "manual");
        std::env::set_var("TESHI_ACP_PROGRAM", python);
        std::env::set_var(
            "TESHI_ACP_ARGS_JSON",
            serde_json::to_string(&vec![
                script.to_string_lossy().to_string(),
                "cancel_slow_ack".into(),
            ])
            .unwrap(),
        );
    }

    let server = TestServer::start();
    let client =
        DaemonClient::connect(server.manifest.clone(), Some(project.path().to_path_buf())).unwrap();
    let _ = wait_for_snapshot(&client);

    client.send_command(DaemonCommand::CreateSession {
        session_id: Some("remote-im-1".into()),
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
        |e| matches!(e, DaemonEvent::SessionCreated { session } if session.id == "remote-im-1"),
    );

    let http = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let api_url = format!("http://127.0.0.1:{}/api/v1/agent", server.manifest.port);
    let channel: serde_json::Value = http
        .post(&api_url)
        .bearer_auth(&server.manifest.token)
        .json(&serde_json::json!({"op": "channel"}))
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

    // Start an active turn via remote channel and wait for partial output.
    let first = remote_call(serde_json::json!({
        "op": "send",
        "session": "remote-im-1",
        "mode": "queue",
        "text": "initial remote turn",
        "request_id": "req-1"
    }));
    assert_eq!(first["queued"], serde_json::json!(false));
    let _ = wait_for_event(&client, |e| {
        matches!(
            e,
            DaemonEvent::StreamDelta {
                session_id,
                is_reasoning: false,
                delta,
            } if session_id == "remote-im-1" && delta.contains("working")
        )
    });

    // Queue one follow-up, then interrupt immediately with /steer (mode: "steer").
    let queued = remote_call(serde_json::json!({
        "op": "send",
        "session": "remote-im-1",
        "mode": "queue",
        "text": "parked remote follow-up",
        "request_id": "req-2"
    }));
    assert_eq!(queued["queued"], serde_json::json!(true));

    let steer = remote_call(serde_json::json!({
        "op": "send",
        "session": "remote-im-1",
        "mode": "steer",
        "text": "steer cleanly",
        "request_id": "req-3"
    }));
    assert_eq!(steer["queued"], serde_json::json!(false));
    assert_eq!(steer["interrupted"], serde_json::json!(true));

    // Verify partial output is preserved, steer prompt is clean (no wrapper), and
    // both steer and the parked follow-up complete.
    let mut saw_partial_preserved = false;
    let mut saw_clean_steer_user = false;
    let mut saw_steer_reply = false;
    let mut saw_parked_reply = false;
    let deadline = Instant::now() + Duration::from_secs(10);
    while !(saw_partial_preserved && saw_clean_steer_user && saw_steer_reply && saw_parked_reply)
        && Instant::now() < deadline
    {
        if let Some(ClientNotification::Event(seq_evt)) =
            client.recv_timeout(Duration::from_millis(100))
        {
            match seq_evt.event {
                DaemonEvent::MessageAppended {
                    session_id,
                    message,
                    ..
                } if session_id == "remote-im-1" => {
                    if message.content.contains("working") {
                        saw_partial_preserved = true;
                    }
                    if message.content == "steer cleanly" {
                        saw_clean_steer_user = true;
                    }
                }
                DaemonEvent::StreamDelta {
                    session_id,
                    is_reasoning: false,
                    delta,
                } if session_id == "remote-im-1" => {
                    if delta.contains("steer cleanly") {
                        saw_steer_reply = true;
                    }
                    if delta.contains("parked remote follow-up") {
                        saw_parked_reply = true;
                    }
                }
                _ => {}
            }
        }
    }
    assert!(saw_partial_preserved, "partial output must be preserved");
    assert!(
        saw_clean_steer_user,
        "remote steer must store clean user text without synthetic wrapper"
    );
    assert!(saw_steer_reply, "remote steer must execute immediately");
    assert!(
        saw_parked_reply,
        "queued follow-up must still run after steer completes"
    );
    let _ = wait_for_event(
        &client,
        |e| matches!(e, DaemonEvent::TurnCompleted { session_id, .. } if session_id == "remote-im-1"),
    );

    // Now test remote /now (send_queued_now) on a fresh cancellable session:
    // start an active turn, queue a prompt, and fast-track it.
    client.send_command(DaemonCommand::CreateSession {
        session_id: Some("remote-im-2".into()),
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
        |e| matches!(e, DaemonEvent::SessionCreated { session } if session.id == "remote-im-2"),
    );
    let _ = remote_call(serde_json::json!({
        "op": "send",
        "session": "remote-im-2",
        "mode": "queue",
        "text": "second remote turn",
        "request_id": "req-4"
    }));
    let _ = wait_for_event(&client, |e| {
        matches!(
            e,
            DaemonEvent::StreamDelta {
                session_id,
                is_reasoning: false,
                delta,
            } if session_id == "remote-im-2" && delta.contains("working")
        )
    });
    let q2 = remote_call(serde_json::json!({
        "op": "send",
        "session": "remote-im-2",
        "mode": "queue",
        "text": "fast-track via im now",
        "request_id": "req-5"
    }));
    assert_eq!(q2["queued"], serde_json::json!(true));

    let now = remote_call(serde_json::json!({
        "op": "send_queued_now",
        "session": "remote-im-2",
        "request_id": "req-6"
    }));
    assert_eq!(now["sent"], serde_json::json!(true));
    assert_eq!(now["interrupted"], serde_json::json!(true));

    let _ = wait_for_event(&client, |e| {
        matches!(
            e,
            DaemonEvent::StreamDelta {
                session_id,
                is_reasoning: false,
                delta,
            } if session_id == "remote-im-2" && delta.contains("fast-track via im now")
        )
    });

    // SAFETY: serialized via ENV_LOCK.
    unsafe {
        std::env::remove_var("TESHI_ACP_PROGRAM");
        std::env::remove_var("TESHI_ACP_ARGS_JSON");
        std::env::remove_var("TESHI_ACP_PERMISSION_POLICY");
    }
}

#[test]
fn test_remote_channel_steer_while_connecting_queues_safely() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp_sessions = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let (_acp_env, ready_file) = hold_acp_session_setup(temp_sessions.path());

    let server = TestServer::start();
    let client =
        DaemonClient::connect(server.manifest.clone(), Some(project.path().to_path_buf())).unwrap();
    let _ = wait_for_snapshot(&client);

    // Acquire the remote channel token before ConnectAcp so a fast handshake
    // cannot transition the session to Idle while setting up the HTTP client.
    let http = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let api_url = format!("http://127.0.0.1:{}/api/v1/agent", server.manifest.port);
    let channel: serde_json::Value = http
        .post(&api_url)
        .bearer_auth(&server.manifest.token)
        .json(&serde_json::json!({"op": "channel"}))
        .send()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .unwrap();
    let remote_token = channel["token"].as_str().unwrap().to_owned();

    client.send_command(DaemonCommand::CreateSession {
        session_id: Some("remote-connect-1".into()),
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
        |e| matches!(e, DaemonEvent::SessionCreated { session } if session.id == "remote-connect-1"),
    );
    let connect_req = client.send_command(DaemonCommand::ConnectAcp {
        session_id: "remote-connect-1".into(),
        project_root: Some(project.path().to_path_buf()),
        approval_mode: ApprovalMode::Manual,
        inject_prompt_sections: false,
        host_tools: Vec::new(),
    });
    let _ = wait_for_ack(&client, connect_req);

    let resp = http
        .post(&api_url)
        .bearer_auth(&remote_token)
        .json(&serde_json::json!({
            "op": "send",
            "session": "remote-connect-1",
            "mode": "steer",
            "text": "steer while connecting",
            "request_id": "req-connect"
        }))
        .send()
        .unwrap();
    let status = resp.status();
    let body: serde_json::Value = resp.json().unwrap();
    assert!(
        status.is_success(),
        "remote steer while connecting must queue safely: {status} {body}"
    );
    assert_eq!(body["queued"], serde_json::json!(true));
    assert_eq!(body["interrupted"], serde_json::json!(false));

    std::fs::write(ready_file, "").unwrap();
    let _ = wait_for_event(
        &client,
        |e| matches!(e, DaemonEvent::TurnCompleted { session_id, .. } if session_id == "remote-connect-1"),
    );
}

// Keep the fake agent in session/new until the test sees every queued acknowledgement.
fn hold_acp_session_setup(sessions_dir: &std::path::Path) -> (AcpEnvGuard, PathBuf) {
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../teshi-agent-runtime/tests/fixtures/fake_acp_agent.py");
    let python = if cfg!(windows) { "python" } else { "python3" };
    let ready_file = sessions_dir.join("allow-acp-session");
    let env = AcpEnvGuard::new(
        sessions_dir,
        python,
        serde_json::to_string(&[
            script.to_str().unwrap(),
            "gated_session",
            ready_file.to_str().unwrap(),
        ])
        .unwrap(),
    );
    (env, ready_file)
}

struct AcpEnvGuard;

impl AcpEnvGuard {
    fn new(sessions_dir: &std::path::Path, python: &str, args_json: String) -> Self {
        // SAFETY: callers hold ENV_LOCK across the lifetime of this guard.
        unsafe {
            std::env::set_var("TESHI_SESSION_DIR", sessions_dir);
            std::env::set_var("TESHI_NO_CHAT_TITLES", "1");
            std::env::set_var("TESHI_ACP_PERMISSION_POLICY", "manual");
            std::env::set_var("TESHI_ACP_PROGRAM", python);
            std::env::set_var("TESHI_ACP_ARGS_JSON", args_json);
        }
        Self
    }
}

impl Drop for AcpEnvGuard {
    fn drop(&mut self) {
        // SAFETY: callers hold ENV_LOCK across the lifetime of this guard.
        unsafe {
            std::env::remove_var("TESHI_ACP_PROGRAM");
            std::env::remove_var("TESHI_ACP_ARGS_JSON");
            std::env::remove_var("TESHI_ACP_PERMISSION_POLICY");
        }
    }
}

#[test]
fn test_remote_queue_pop_clear_and_policy_redaction() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp_sessions = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../teshi-agent-runtime/tests/fixtures/fake_acp_agent.py");
    let python = if cfg!(windows) { "python" } else { "python3" };
    let _acp_env = AcpEnvGuard::new(
        temp_sessions.path(),
        python,
        serde_json::to_string(&vec![
            script.to_string_lossy().to_string(),
            "cancel_slow_ack".into(),
        ])
        .unwrap(),
    );

    let server = TestServer::start();
    let client =
        DaemonClient::connect(server.manifest.clone(), Some(project.path().to_path_buf())).unwrap();
    let _ = wait_for_snapshot(&client);
    client.send_command(DaemonCommand::CreateSession {
        session_id: Some("remote-queue-1".into()),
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
        |e| matches!(e, DaemonEvent::SessionCreated { session } if session.id == "remote-queue-1"),
    );

    let http = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let api_url = format!("http://127.0.0.1:{}/api/v1/agent", server.manifest.port);

    // Issue a minimal channel (no summaries, no history) first to verify queue redaction.
    let minimal_channel: serde_json::Value = http
        .post(&api_url)
        .bearer_auth(&server.manifest.token)
        .json(&serde_json::json!({"op": "channel"}))
        .send()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .unwrap();
    let remote_token = minimal_channel["token"].as_str().unwrap().to_owned();
    let remote_call = |token: &str, body: serde_json::Value| -> serde_json::Value {
        let resp = http
            .post(&api_url)
            .bearer_auth(token)
            .json(&body)
            .send()
            .unwrap();
        let status = resp.status();
        let json: serde_json::Value = resp.json().unwrap();
        assert!(status.is_success(), "{status} {json}");
        json
    };

    // Start an active turn, then queue two prompts (one safe, one with a secret straddling 120 chars).
    let _ = remote_call(
        &remote_token,
        serde_json::json!({
            "op": "send",
            "session": "remote-queue-1",
            "mode": "queue",
            "text": "active task",
            "request_id": "q-1"
        }),
    );
    let _ = wait_for_event(&client, |e| {
        matches!(
            e,
            DaemonEvent::StreamDelta { session_id, .. } if session_id == "remote-queue-1"
        )
    });
    let _ = remote_call(
        &remote_token,
        serde_json::json!({
            "op": "send",
            "session": "remote-queue-1",
            "mode": "queue",
            "text": "safe queued task",
            "request_id": "q-2"
        }),
    );
    let secret_tail = format!("{} bearer sk-live-secret-9999", "a ".repeat(70));
    let _ = remote_call(
        &remote_token,
        serde_json::json!({
            "op": "send",
            "session": "remote-queue-1",
            "mode": "queue",
            "text": secret_tail,
            "request_id": "q-3"
        }),
    );

    // Without summaries/history enabled, remote queue must redact item previews.
    let minimal_q = remote_call(
        &remote_token,
        serde_json::json!({"op": "queue", "session": "remote-queue-1"}),
    );
    assert_eq!(minimal_q["queues"][0]["count"], serde_json::json!(2));
    assert_eq!(
        minimal_q["queues"][0]["items"],
        serde_json::json!(["已排队指令", "已排队指令"])
    );

    // With summaries enabled, safe text appears while secret straddling 120 chars stays redacted.
    let summary_channel: serde_json::Value = http
        .post(&api_url)
        .bearer_auth(&server.manifest.token)
        .json(&serde_json::json!({"op": "channel", "include_summaries": true}))
        .send()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .unwrap();
    let summary_token = summary_channel["token"].as_str().unwrap().to_owned();
    let summary_q = remote_call(
        &summary_token,
        serde_json::json!({"op": "queue", "session": "remote-queue-1"}),
    );
    assert_eq!(
        summary_q["queues"][0]["items"],
        serde_json::json!(["safe queued task", "已排队指令"])
    );

    // pop_queue must report popped: true and decrement remaining count.
    let popped = remote_call(
        &summary_token,
        serde_json::json!({"op": "pop_queue", "session": "remote-queue-1", "request_id": "q-pop"}),
    );
    assert_eq!(popped["popped"], serde_json::json!(true));
    assert_eq!(popped["remaining"], serde_json::json!(1));

    // clear_queue empties the remaining item.
    let cleared = remote_call(
        &summary_token,
        serde_json::json!({"op": "clear_queue", "session": "remote-queue-1", "request_id": "q-clear"}),
    );
    assert_eq!(cleared["cleared"], serde_json::json!(1));

    // Popping an empty queue reports popped: false.
    let popped_empty = remote_call(
        &summary_token,
        serde_json::json!({"op": "pop_queue", "session": "remote-queue-1", "request_id": "q-pop2"}),
    );
    assert_eq!(popped_empty["popped"], serde_json::json!(false));

    let _ = remote_call(
        &summary_token,
        serde_json::json!({"op": "stop", "session": "remote-queue-1", "request_id": "q-stop"}),
    );
}
