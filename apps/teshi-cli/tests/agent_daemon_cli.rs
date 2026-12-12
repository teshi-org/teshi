//! End-to-end CLI tests for the persistent user-level global agent daemon.

#![cfg(any(windows, target_os = "linux"))]

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use teshi_agent_daemon::{
    AGENT_DAEMON_DIR_ENV, DaemonStatusResponse, ensure_agent_daemon_with_exe, manifest_path,
};

fn teshi_bin() -> &'static str {
    env!("CARGO_BIN_EXE_teshi")
}

fn run_cli(daemon_dir: &Path, session_dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new(teshi_bin())
        .args(args)
        .env(AGENT_DAEMON_DIR_ENV, daemon_dir)
        .env("TESHI_SESSION_DIR", session_dir)
        .env("HTTP_PROXY", "http://127.0.0.1:1")
        .env("ALL_PROXY", "http://127.0.0.1:1")
        .stdin(Stdio::null())
        .output()
        .expect("run teshi CLI")
}

struct DaemonGuard {
    daemon_dir: std::path::PathBuf,
    session_dir: std::path::PathBuf,
}

impl Drop for DaemonGuard {
    fn drop(&mut self) {
        let _ = run_cli(
            &self.daemon_dir,
            &self.session_dir,
            &["daemon", "stop", "--force"],
        );
    }
}

#[test]
fn test_user_daemon_cli_start_status_restart_logs_stop() {
    let tmp = tempfile::tempdir().unwrap();
    let daemon_dir = tmp.path().join("agent-daemon");
    let session_dir = tmp.path().join("sessions");
    let _guard = DaemonGuard {
        daemon_dir: daemon_dir.clone(),
        session_dir: session_dir.clone(),
    };

    // 1. Start user-level global daemon.
    let start = run_cli(&daemon_dir, &session_dir, &["daemon", "start"]);
    assert!(
        start.status.success(),
        "daemon start failed: {}",
        String::from_utf8_lossy(&start.stderr)
    );
    assert!(manifest_path(&daemon_dir).exists());

    // 2. Second start is idempotent and keeps the same PID.
    let status1 = run_cli(&daemon_dir, &session_dir, &["daemon", "status", "--json"]);
    assert!(
        status1.status.success(),
        "daemon status failed: {}",
        String::from_utf8_lossy(&status1.stderr)
    );
    let parsed1: DaemonStatusResponse = serde_json::from_slice(&status1.stdout).unwrap();
    assert!(parsed1.port > 0);

    let start2 = run_cli(&daemon_dir, &session_dir, &["daemon", "start"]);
    assert!(start2.status.success());
    let status2 = run_cli(&daemon_dir, &session_dir, &["daemon", "status", "--json"]);
    let parsed2: DaemonStatusResponse = serde_json::from_slice(&status2.stdout).unwrap();
    assert_eq!(parsed1.pid, parsed2.pid);

    // 3. Restart replaces the process cleanly.
    let restart = run_cli(&daemon_dir, &session_dir, &["daemon", "restart"]);
    assert!(
        restart.status.success(),
        "daemon restart failed: {}",
        String::from_utf8_lossy(&restart.stderr)
    );
    let status3 = run_cli(&daemon_dir, &session_dir, &["daemon", "status", "--json"]);
    let parsed3: DaemonStatusResponse = serde_json::from_slice(&status3.stdout).unwrap();
    assert_ne!(parsed1.pid, parsed3.pid);

    // 4. Logs command succeeds.
    let logs = run_cli(
        &daemon_dir,
        &session_dir,
        &["daemon", "logs", "--tail", "20"],
    );
    assert!(logs.status.success());

    // 5. Stop terminates daemon and removes daemon.json.
    let stop = run_cli(&daemon_dir, &session_dir, &["daemon", "stop"]);
    assert!(
        stop.status.success(),
        "daemon stop failed: {}",
        String::from_utf8_lossy(&stop.stderr)
    );
    assert!(!manifest_path(&daemon_dir).exists());
}

#[test]
fn test_concurrent_ensure_agent_daemon_spawns_single_instance() {
    let tmp = tempfile::tempdir().unwrap();
    let daemon_dir = tmp.path().join("agent-daemon");
    let session_dir = tmp.path().join("sessions");
    let _guard = DaemonGuard {
        daemon_dir: daemon_dir.clone(),
        session_dir: session_dir.clone(),
    };

    let exe = Path::new(teshi_bin()).to_path_buf();
    let d1 = daemon_dir.clone();
    let e1 = exe.clone();
    let t1 = std::thread::spawn(move || {
        ensure_agent_daemon_with_exe(&d1, Some(&e1), Duration::from_secs(15)).unwrap()
    });
    let d2 = daemon_dir.clone();
    let e2 = exe;
    let t2 = std::thread::spawn(move || {
        ensure_agent_daemon_with_exe(&d2, Some(&e2), Duration::from_secs(15)).unwrap()
    });

    let r1 = t1.join().unwrap();
    let r2 = t2.join().unwrap();
    assert_eq!(r1.manifest.pid, r2.manifest.pid);
    assert_eq!(r1.manifest.port, r2.manifest.port);
    assert!(
        r1.spawned ^ r2.spawned,
        "exactly one caller should have spawned"
    );
}
