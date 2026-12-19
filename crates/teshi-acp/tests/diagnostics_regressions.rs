use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

use teshi_acp::{
    AcpAgentCommand, AcpClient, AcpConnectionKey, AcpConnectionPool, AcpError, AcpEvent,
    AcpPoolMode, PermissionPolicy, client::AcpClientConfig,
};
use teshi_core::diagnostics::{self, Entry, Id, Operation};
use tokio::sync::mpsc;

fn app_data_dir() -> &'static Path {
    static DIR: OnceLock<tempfile::TempDir> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        unsafe { std::env::set_var("TESHI_APP_DATA_DIR", dir.path()) };
        dir
    })
    .path()
}

fn test_config() -> AcpClientConfig {
    AcpClientConfig {
        initialize_timeout: Duration::from_secs(5),
        authentication_timeout: Duration::from_secs(5),
        request_timeout: Duration::from_secs(5),
        shutdown_timeout: Duration::from_millis(500),
        ..Default::default()
    }
}

fn python_command(script: &str, cwd: PathBuf) -> AcpAgentCommand {
    AcpAgentCommand {
        program: PathBuf::from(if cfg!(windows) { "python" } else { "python3" }),
        args: vec!["-c".into(), script.into()],
        cwd,
        env: Default::default(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_rpcs_fail_on_one_process_exit_without_panicking() {
    app_data_dir();
    let script = r#"
import json, sys
requests = 0
for raw in sys.stdin:
    msg = json.loads(raw)
    mid = msg.get("id")
    method = msg.get("method")
    if method == "initialize":
        print(json.dumps({"jsonrpc":"2.0","id":mid,"result":{"protocolVersion":1,"agentCapabilities":{"sessionCapabilities":{"list":{}}}}}), flush=True)
    elif method == "session/list":
        requests += 1
        if requests >= 2:
            print("fatal list crash failed", file=sys.stderr, flush=True)
            sys.exit(23)
"#;
    let command = python_command(script, PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    let (events_tx, _events_rx) = mpsc::channel::<AcpEvent>(16);
    let client = Arc::new(
        AcpClient::spawn(
            command,
            test_config(),
            events_tx,
            PermissionPolicy::Auto,
            None,
        )
        .await
        .unwrap(),
    );
    client.initialize_shared().await.unwrap();

    let first = Operation::with_id(Id::generate(), Entry::Cli, true);
    let second = Operation::with_id(Id::generate(), Entry::Cli, true);
    let client_a = Arc::clone(&client);
    let client_b = Arc::clone(&client);
    let task_a = tokio::spawn(first.scope(async move { client_a.list_sessions().await }));
    let task_b = tokio::spawn(second.scope(async move { client_b.list_sessions().await }));
    let (result_a, result_b) = tokio::join!(task_a, task_b);
    let result_a = result_a.expect("first RPC task must not panic");
    let result_b = result_b.expect("second RPC task must not panic");
    assert!(matches!(result_a, Err(AcpError::ProcessExited)));
    assert!(matches!(result_b, Err(AcpError::ProcessExited)));
    client.shutdown_shared().await.unwrap();

    for operation in [first, second] {
        let events = diagnostics::show(operation.operation_id).unwrap();
        let transport = events
            .iter()
            .find(|event| {
                event["operation_id"] == operation.operation_id.to_string()
                    && event["stage"] == "transport"
                    && event["outcome"] == "failed"
            })
            .unwrap_or_else(|| panic!("missing transport failure: {events:?}"));
        assert_eq!(transport["rpc_method"], "session/list");
        assert_eq!(transport["exit_code"], 23);
        assert!(transport["stderr_tail"].to_string().contains("fatal"));
    }
}

#[test]
fn shared_pool_handshake_failure_keeps_operation_context() {
    app_data_dir();
    let script = r#"
import json, sys
for raw in sys.stdin:
    msg = json.loads(raw)
    if msg.get("method") == "initialize":
        print("fatal startup failed TOKEN=shared-pool-secret", file=sys.stderr, flush=True)
        sys.exit(37)
"#;
    let command = python_command(script, PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    let key = AcpConnectionKey::from_command("shared-failure", &command, None);
    let pool = AcpConnectionPool::new();
    let operation = Operation::with_id(Id::generate(), Entry::Cli, false);
    let result = pool.block_on(operation.scope(pool.acquire_with_mode(
        key,
        command,
        test_config(),
        PermissionPolicy::Auto,
        None,
        AcpPoolMode::Shared,
    )));
    assert!(result.is_err());
    pool.block_on(async { pool.shutdown_all().await });

    let events = diagnostics::show(operation.operation_id).unwrap();
    assert!(events.iter().any(|event| {
        event["operation_id"] == operation.operation_id.to_string()
            && event["rpc_method"] == "initialize"
            && event["error_code"] == "process_exited"
    }));
    assert!(events.iter().any(|event| {
        event["operation_id"] == operation.operation_id.to_string()
            && event["exit_code"] == 37
            && event["stderr_tail"].to_string().contains("fatal")
    }));
    assert!(
        !serde_json::to_string(&events)
            .unwrap()
            .contains("shared-pool-secret")
    );
}

fn wait_for_file(path: &Path, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while !path.exists() {
        assert!(Instant::now() < deadline, "timed out waiting for {path:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn exclusive_prewarm_failure_links_handshake_diagnostics_to_adopter() {
    app_data_dir();
    let workdir = tempfile::tempdir().unwrap();
    let script = r#"
import json, pathlib, sys, time
first = pathlib.Path("first")
second = pathlib.Path("second")
release = pathlib.Path("release")
for raw in sys.stdin:
    msg = json.loads(raw)
    if msg.get("method") != "initialize":
        continue
    mid = msg.get("id")
    if not first.exists():
        first.write_text("1")
        print(json.dumps({"jsonrpc":"2.0","id":mid,"result":{"protocolVersion":1,"agentCapabilities":{}}}), flush=True)
    elif not second.exists():
        second.write_text("1")
        while not release.exists():
            time.sleep(0.02)
        print("fatal startup failed TOKEN=prewarm-secret", file=sys.stderr, flush=True)
        sys.exit(37)
    else:
        print(json.dumps({"jsonrpc":"2.0","id":mid,"result":{"protocolVersion":1,"agentCapabilities":{}}}), flush=True)
"#;
    let command = python_command(script, workdir.path().to_path_buf());
    let key = AcpConnectionKey::from_command("exclusive-prewarm-failure", &command, None);
    let pool = AcpConnectionPool::new();
    let mode = AcpPoolMode::exclusive_warm();
    let first = Operation::with_id(Id::generate(), Entry::Cli, false);
    let second = Operation::with_id(Id::generate(), Entry::Cli, false);
    let first_lease = pool
        .block_on(first.scope(pool.acquire_with_mode(
            key.clone(),
            command.clone(),
            test_config(),
            PermissionPolicy::Auto,
            None,
            mode,
        )))
        .expect("first connection initializes");

    wait_for_file(&workdir.path().join("second"), Duration::from_secs(5));

    let acquire_pool = pool.clone();
    let acquire_key = key.clone();
    let acquire_command = command.clone();
    let acquire_config = test_config();
    let adopter = std::thread::spawn(move || {
        acquire_pool.block_on(second.scope(acquire_pool.acquire_with_mode(
            acquire_key,
            acquire_command,
            acquire_config,
            PermissionPolicy::Auto,
            None,
            mode,
        )))
    });

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if diagnostics::show(second.operation_id).is_ok_and(|events| {
            events.iter().any(|event| {
                event["operation_id"] == second.operation_id.to_string()
                    && event["stage"] == "connection"
                    && event["outcome"] == "prewarm_adopted"
            })
        }) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "adopter did not claim the failed prewarm"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    fs::write(workdir.path().join("release"), "1").unwrap();

    let second_lease = adopter
        .join()
        .expect("acquire thread must not panic")
        .expect("fresh spawn succeeds after the prewarm fails");
    assert_ne!(first_lease.process_id(), second_lease.process_id());
    drop(first_lease);
    drop(second_lease);
    pool.block_on(async { pool.shutdown_all().await });

    let events = diagnostics::show(second.operation_id).unwrap();
    assert!(events.iter().any(|event| {
        event["operation_id"] == second.operation_id.to_string()
            && event["related_operation_id"].is_string()
    }));
    assert!(events.iter().any(|event| {
        event["rpc_method"] == "initialize" && event["error_code"] == "process_exited"
    }));
    assert!(events.iter().any(|event| {
        event["exit_code"] == 37 && event["stderr_tail"].to_string().contains("fatal")
    }));
    assert!(
        !serde_json::to_string(&events)
            .unwrap()
            .contains("prewarm-secret")
    );
}
