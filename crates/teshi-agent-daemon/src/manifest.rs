//! User-level agent daemon manifest, exclusive startup lock, and lifecycle helpers.

use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use teshi_core::version::BuildIdentity;
use teshi_engine::{read_locked, with_exclusive_lock, write_atomic};
use teshi_update::processes::{self, ProcessIdentity};

use crate::protocol::{AGENT_DAEMON_PROTOCOL_VERSION, DaemonHealthResponse, DaemonStatusResponse};

/// Environment variable overriding the user-level agent daemon state directory.
pub const AGENT_DAEMON_DIR_ENV: &str = "TESHI_AGENT_DAEMON_DIR";

/// Environment variable forcing in-process standalone mode instead of connecting to the daemon.
pub const STANDALONE_ENV: &str = "TESHI_STANDALONE";

/// Persisted discovery record written atomically by the user-level agent daemon.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentDaemonManifest {
    /// OS process identifier of the running daemon.
    pub pid: u32,
    /// Bound loopback TCP port.
    pub port: u16,
    /// UTC timestamp when the daemon started.
    pub started: DateTime<Utc>,
    /// OS process creation identity used to reject PID reuse.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_start: Option<String>,
    /// Secret loopback bearer token required for all HTTP and WebSocket calls.
    pub token: String,
    /// Wire protocol version spoken by this daemon.
    pub protocol_version: u32,
    /// Build identity of the running daemon binary.
    pub build_identity: BuildIdentity,
}

impl AgentDaemonManifest {
    /// Construct a manifest for a locally bound in-process server (useful in tests).
    pub fn for_local(port: u16, token: String) -> Self {
        Self {
            pid: std::process::id(),
            port,
            started: Utc::now(),
            process_start: None,
            token,
            protocol_version: AGENT_DAEMON_PROTOCOL_VERSION,
            build_identity: teshi_core::version::build_identity(),
        }
    }
}

/// Result of ensuring the user-level daemon is running and reachable.
#[derive(Debug, Clone)]
pub struct ConnectedEndpoint {
    /// Validated manifest of the live daemon.
    pub manifest: AgentDaemonManifest,
    /// Live health response from `/api/v1/health`.
    pub health: DaemonHealthResponse,
    /// Whether this call freshly spawned the daemon (`false` if already running).
    pub spawned: bool,
}

impl ConnectedEndpoint {
    /// Returns `true` when the daemon binary differs from this client's build identity
    /// while remaining wire-protocol compatible.
    pub fn build_differs(&self) -> bool {
        let local = teshi_core::version::build_identity();
        self.health.build_identity != local
    }
}

/// Resolve the user-level agent daemon state directory (`<app_data>/teshi/agent-daemon`).
///
/// Honors `TESHI_AGENT_DAEMON_DIR` when set to a non-empty path.
///
/// # Errors
/// Returns an error if the OS application data directory cannot be resolved.
pub fn agent_daemon_dir() -> Result<PathBuf> {
    if let Ok(override_dir) = std::env::var(AGENT_DAEMON_DIR_ENV) {
        let trimmed = override_dir.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed));
        }
    }
    Ok(teshi_engine::app_data_dir()?.join("agent-daemon"))
}

/// Returns `true` when standalone mode is forced by environment variable.
pub fn is_standalone_env() -> bool {
    std::env::var(STANDALONE_ENV).ok().is_some_and(|val| {
        matches!(
            val.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes"
        )
    })
}

/// Path to `daemon.json` inside `state_dir`.
pub fn manifest_path(state_dir: &Path) -> PathBuf {
    state_dir.join("daemon.json")
}

/// Path to the startup coordination lock file inside `state_dir`.
pub fn startup_lock_path(state_dir: &Path) -> PathBuf {
    state_dir.join("startup.lock")
}

/// Path to `daemon.log` inside `state_dir`.
pub fn log_path(state_dir: &Path) -> PathBuf {
    state_dir.join("daemon.log")
}

/// Generate a cryptographically random 256-bit bearer token encoded as lowercase hex.
///
/// # Errors
/// Returns an error if OS entropy generation fails.
pub fn generate_token() -> Result<String> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).map_err(|err| anyhow::anyhow!("generate daemon token: {err}"))?;
    let mut out = String::with_capacity(64);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    Ok(out)
}

/// Load `daemon.json` from `state_dir` if present and valid JSON.
pub fn load_manifest(state_dir: &Path) -> Option<AgentDaemonManifest> {
    let path = manifest_path(state_dir);
    if !path.exists() {
        return None;
    }
    read_locked(&path).ok()
}

/// Persist `manifest` atomically to `state_dir/daemon.json` with owner-only permissions.
///
/// # Errors
/// Returns directory creation, permission, serialization, or write errors.
pub fn save_manifest(state_dir: &Path, manifest: &AgentDaemonManifest) -> Result<()> {
    ensure_private_dir(state_dir)?;
    let path = manifest_path(state_dir);
    write_atomic(&path, manifest)?;
    restrict_file_permissions(&path)?;
    Ok(())
}

/// Remove `state_dir/daemon.json` only if it still matches `expected`.
///
/// # Errors
/// Returns lock, read, or deletion errors.
pub fn remove_manifest_if_matches(state_dir: &Path, expected: &AgentDaemonManifest) -> Result<()> {
    let path = manifest_path(state_dir);
    with_exclusive_lock(&path, || {
        let data = match fs::read(&path) {
            Ok(data) => data,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let actual: AgentDaemonManifest = match serde_json::from_slice(&data) {
            Ok(m) => m,
            Err(_) => return Ok(()),
        };
        if actual.pid == expected.pid
            && actual.port == expected.port
            && actual.started == expected.started
            && actual.process_start == expected.process_start
            && actual.token == expected.token
        {
            fs::remove_file(&path)?;
        }
        Ok(())
    })
}

/// Ensure `dir` exists with owner-only permissions where supported.
///
/// # Errors
/// Returns filesystem creation or permission errors.
pub fn ensure_private_dir(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
            .with_context(|| format!("chmod 0700 {}", dir.display()))?;
    }
    Ok(())
}

fn restrict_file_permissions(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .with_context(|| format!("chmod 0600 {}", path.display()))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn blocking_loopback_client(timeout: Duration) -> Result<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(timeout)
        .build()
        .context("build loopback HTTP client")
}

fn probe_health_http(manifest: &AgentDaemonManifest) -> Option<DaemonHealthResponse> {
    if manifest.port == 0 {
        return None;
    }
    let client = blocking_loopback_client(Duration::from_millis(800)).ok()?;
    let url = format!("http://127.0.0.1:{}/api/v1/health", manifest.port);
    let response = client.get(&url).bearer_auth(&manifest.token).send().ok()?;
    if !response.status().is_success() {
        return None;
    }
    let health: DaemonHealthResponse = response.json().ok()?;
    if health.pid != manifest.pid {
        return None;
    }
    Some(health)
}

/// Liveness of a `daemon.json` record, distinguishing a stuck live process from a stale file.
#[derive(Debug)]
enum ManifestState {
    /// Authenticated `/health` succeeded for this manifest.
    Healthy(DaemonHealthResponse),
    /// The OS process still matches, but `/health` did not respond in time.
    AliveUnreachable,
    /// The recorded process is gone (or the PID was reused); the manifest is stale.
    Dead,
}

fn process_is_pid_reuse(manifest: &AgentDaemonManifest) -> bool {
    match processes::inspect(manifest.pid) {
        Ok(Some(process)) => manifest
            .process_start
            .as_ref()
            .is_some_and(|expected| expected != &process.started),
        _ => false,
    }
}

fn process_matches_manifest(manifest: &AgentDaemonManifest) -> bool {
    match processes::inspect(manifest.pid) {
        Ok(Some(process)) => match &manifest.process_start {
            Some(expected) => expected == &process.started,
            None => true,
        },
        _ => false,
    }
}

fn classify_manifest(manifest: &AgentDaemonManifest) -> ManifestState {
    if manifest.port == 0 || process_is_pid_reuse(manifest) {
        return ManifestState::Dead;
    }
    // Token-authenticated health is conclusive even when `/proc/<pid>/exe` is
    // unresolvable after a binary overwrite (`inspect` returns `None`).
    if let Some(health) = probe_health_http(manifest) {
        return ManifestState::Healthy(health);
    }
    if process_matches_manifest(manifest) {
        ManifestState::AliveUnreachable
    } else {
        ManifestState::Dead
    }
}

/// Verify that `manifest` points to a live daemon responding to `GET /api/v1/health`.
///
/// A matching OS process that is not answering HTTP is **not** treated as healthy;
/// callers that need to avoid spawning a second daemon should use
/// [`daemon_process_alive`] instead of interpreting `None` as "safe to replace".
pub fn probe_manifest_health(manifest: &AgentDaemonManifest) -> Option<DaemonHealthResponse> {
    match classify_manifest(manifest) {
        ManifestState::Healthy(health) => Some(health),
        ManifestState::AliveUnreachable | ManifestState::Dead => None,
    }
}

/// Returns `true` when `state_dir/daemon.json` names a still-running daemon process
/// or a daemon that answers `/health` with the recorded bearer token.
///
/// Used to refuse a silent standalone fallback while another Teshi process still
/// owns `sessions/*.json`. Health timeouts do **not** count as "no daemon".
pub fn daemon_process_alive(state_dir: &Path) -> bool {
    load_manifest(state_dir)
        .is_some_and(|manifest| !matches!(classify_manifest(&manifest), ManifestState::Dead))
}

/// Query `/api/v1/status` from the live user-level agent daemon.
///
/// # Errors
/// Returns an error if the daemon is not running or unreachable.
pub fn query_daemon_status(state_dir: &Path) -> Result<DaemonStatusResponse> {
    let manifest =
        load_manifest(state_dir).context("agent daemon is not running (no daemon.json found)")?;
    match classify_manifest(&manifest) {
        ManifestState::Healthy(_) => {}
        ManifestState::AliveUnreachable => {
            bail!(
                "agent daemon (pid {}) is running but not responding; run `teshi daemon restart`",
                manifest.pid
            );
        }
        ManifestState::Dead => {
            let _ = remove_manifest_if_matches(state_dir, &manifest);
            bail!("agent daemon is not running (stale manifest removed)");
        }
    }
    let client = blocking_loopback_client(Duration::from_secs(3))?;
    let url = format!("http://127.0.0.1:{}/api/v1/status", manifest.port);
    let response = client
        .get(&url)
        .bearer_auth(&manifest.token)
        .send()
        .context("query agent daemon status")?;
    if !response.status().is_success() {
        bail!("agent daemon status failed with HTTP {}", response.status());
    }
    response
        .json::<DaemonStatusResponse>()
        .context("decode agent daemon status")
}

/// Spawn the user-level agent daemon as a detached background process using the current executable.
///
/// On Unix, calls `setsid()` so closing the parent terminal or sending `SIGHUP`/`SIGINT`
/// does not kill the daemon. On Windows, launches a detached hidden process via PowerShell
/// `Start-Process` to avoid console inheritance and self-spawn deadlocks.
///
/// # Errors
/// Returns executable resolution or spawn errors.
pub fn spawn_agent_daemon_background(state_dir: &Path, port: u16) -> Result<()> {
    let exe = std::env::current_exe().context("resolve current executable")?;
    spawn_agent_daemon_with_exe(&exe, state_dir, port)
}

/// Spawn the user-level agent daemon using an explicit executable path.
///
/// # Errors
/// Returns process spawn errors.
pub fn spawn_agent_daemon_with_exe(exe: &Path, state_dir: &Path, port: u16) -> Result<()> {
    ensure_private_dir(state_dir)?;
    let args = [
        "--agent-daemon-internal".to_string(),
        "--state-dir".to_string(),
        state_dir.to_string_lossy().to_string(),
        "--port".to_string(),
        port.to_string(),
    ];

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let arg_str = args
            .iter()
            .map(|a| {
                if a.contains(' ') {
                    format!("\"{}\"", a.replace('"', "\\\""))
                } else {
                    a.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        let exe_escaped = exe.to_string_lossy().replace('\'', "''");
        let ps_cmd = format!(
            "Start-Process -FilePath '{}' -ArgumentList '{}' -WindowStyle Hidden",
            exe_escaped,
            arg_str.replace('\'', "''"),
        );
        std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps_cmd])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .context("spawn user agent daemon via powershell")?;
    }

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let mut cmd = std::process::Command::new(exe);
        cmd.args(&args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        // SAFETY: `setsid()` is async-signal-safe and detaches the child into
        // its own session so terminal hangup / Ctrl+C never terminates the daemon.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        cmd.spawn().context("spawn user agent daemon process")?;
    }

    Ok(())
}

/// Ensure the user-level agent daemon is running for `state_dir`, spawning it if needed.
///
/// Uses an exclusive startup lock (`startup.lock`) with double-checked manifest inspection
/// so concurrent `teshi` launches coordinate and share a single daemon instance.
///
/// # Errors
/// Returns spawn, timeout, lock, or protocol incompatibility errors.
pub fn ensure_agent_daemon(state_dir: &Path) -> Result<ConnectedEndpoint> {
    ensure_agent_daemon_with_exe(state_dir, None, Duration::from_secs(15))
}

/// Variant of [`ensure_agent_daemon`] allowing an explicit executable path and startup timeout.
///
/// # Errors
/// Returns spawn, timeout, lock, or protocol incompatibility errors.
pub fn ensure_agent_daemon_with_exe(
    state_dir: &Path,
    exe_override: Option<&Path>,
    timeout: Duration,
) -> Result<ConnectedEndpoint> {
    // Fast path: reuse a live daemon. A matching process that is merely slow to
    // answer `/health` must not be replaced — that would create a second writer.
    if let Some(endpoint) = try_connect_existing(state_dir, timeout)? {
        return Ok(endpoint);
    }

    // Slow path: acquire exclusive startup lock to avoid concurrent spawn races.
    ensure_private_dir(state_dir)?;
    let lock_file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(startup_lock_path(state_dir))
        .context("open daemon startup lock file")?;
    let mut lock = fd_lock::RwLock::new(lock_file);
    let _guard = lock
        .write()
        .context("acquire exclusive daemon startup lock")?;

    // Re-check under the lock in case another process just started the daemon.
    if let Some(endpoint) = try_connect_existing(state_dir, timeout)? {
        return Ok(endpoint);
    }

    if let Some(manifest) = load_manifest(state_dir) {
        // `try_connect_existing` only returns `Ok(None)` when the process is gone.
        let _ = remove_manifest_if_matches(state_dir, &manifest);
    }

    match exe_override {
        Some(exe) => spawn_agent_daemon_with_exe(exe, state_dir, 0)?,
        None => spawn_agent_daemon_background(state_dir, 0)?,
    }

    wait_for_spawned_daemon(state_dir, timeout)
}

fn try_connect_existing(state_dir: &Path, timeout: Duration) -> Result<Option<ConnectedEndpoint>> {
    let Some(manifest) = load_manifest(state_dir) else {
        return Ok(None);
    };
    match classify_manifest(&manifest) {
        ManifestState::Healthy(health) => {
            validate_protocol_compatibility(&health)?;
            Ok(Some(ConnectedEndpoint {
                manifest,
                health,
                spawned: false,
            }))
        }
        ManifestState::AliveUnreachable => {
            wait_for_existing_daemon(state_dir, &manifest, timeout).map(Some)
        }
        ManifestState::Dead => Ok(None),
    }
}

fn wait_for_existing_daemon(
    state_dir: &Path,
    original: &AgentDaemonManifest,
    timeout: Duration,
) -> Result<ConnectedEndpoint> {
    let deadline = Instant::now() + timeout;
    loop {
        match load_manifest(state_dir) {
            Some(manifest) => match classify_manifest(&manifest) {
                ManifestState::Healthy(health) => {
                    validate_protocol_compatibility(&health)?;
                    return Ok(ConnectedEndpoint {
                        manifest,
                        health,
                        spawned: false,
                    });
                }
                ManifestState::Dead => {
                    bail!(
                        "agent daemon (pid {}) exited while waiting for health; run `teshi daemon restart`",
                        original.pid
                    );
                }
                ManifestState::AliveUnreachable => {}
            },
            None => {
                bail!(
                    "agent daemon (pid {}) disappeared while waiting for health; run `teshi daemon restart`",
                    original.pid
                );
            }
        }
        if Instant::now() >= deadline {
            bail!(
                "agent daemon (pid {}) is running but not responding; run `teshi daemon restart`",
                original.pid
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn wait_for_spawned_daemon(state_dir: &Path, timeout: Duration) -> Result<ConnectedEndpoint> {
    let deadline = Instant::now() + timeout;
    // A fresh daemon often publishes its manifest within a few milliseconds.
    // Back off to the usual cadence while a larger store is being restored.
    let mut interval = Duration::from_millis(5);
    loop {
        if let Some(manifest) = load_manifest(state_dir)
            && let Some(health) = probe_manifest_health(&manifest)
        {
            validate_protocol_compatibility(&health)?;
            return Ok(ConnectedEndpoint {
                manifest,
                health,
                spawned: true,
            });
        }
        if Instant::now() >= deadline {
            bail!(
                "user agent daemon failed to start within {}s (check {})",
                timeout.as_secs(),
                log_path(state_dir).display()
            );
        }
        std::thread::sleep(interval);
        interval = (interval * 2).min(Duration::from_millis(100));
    }
}

fn validate_protocol_compatibility(health: &DaemonHealthResponse) -> Result<()> {
    if health.protocol_version != AGENT_DAEMON_PROTOCOL_VERSION {
        bail!(
            "running agent daemon uses protocol v{}, but this client requires v{}; run `teshi daemon restart`",
            health.protocol_version,
            AGENT_DAEMON_PROTOCOL_VERSION
        );
    }
    Ok(())
}

/// Stop the verified user-level agent daemon cleanly, or force-terminate when `force` is `true`.
///
/// # Errors
/// Returns errors if the daemon is not running, fails identity verification, or refuses to exit.
pub fn stop_agent_daemon(state_dir: &Path, force: bool) -> Result<Option<AgentDaemonManifest>> {
    let Some(manifest) = load_manifest(state_dir) else {
        return Ok(None);
    };
    let wait_budget = if force {
        Duration::from_secs(3)
    } else {
        Duration::from_secs(10)
    };
    let Some(process) = processes::inspect(manifest.pid)? else {
        // On Linux, overwriting the installed binary makes `/proc/<pid>/exe` unresolvable
        // (`(deleted)`), so `inspect()` returns `None` even while the old daemon is alive.
        // Verify via the authenticated health endpoint before treating the manifest as stale.
        if probe_health_http(&manifest).is_none() {
            remove_manifest_if_matches(state_dir, &manifest)?;
            return Ok(None);
        }
        request_graceful_shutdown(&manifest)?;
        let deadline = Instant::now() + wait_budget;
        while Instant::now() < deadline {
            if probe_health_http(&manifest).is_none() {
                remove_manifest_if_matches(state_dir, &manifest)?;
                return Ok(Some(manifest));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        bail!(
            "agent daemon (pid {}) did not exit within {}s",
            manifest.pid,
            wait_budget.as_secs()
        );
    };
    if let Some(expected) = &manifest.process_start {
        anyhow::ensure!(
            expected == &process.started,
            "agent daemon PID was reused; refusing shutdown and retaining manifest"
        );
    }
    let executable = fs::canonicalize(std::env::current_exe()?)?;
    if !processes::same_image(&process.executable, &executable) {
        // Allow stopping an older/different-path Teshi daemon when authenticated via its
        // 256-bit bearer token and matching PID.
        anyhow::ensure!(
            probe_health_http(&manifest).is_some(),
            "agent daemon executable does not belong to this Teshi installation; refusing shutdown"
        );
    }

    let graceful = request_graceful_shutdown(&manifest);
    if !processes::is_running(&process)?
        || (graceful.is_ok() && processes::wait_for_exit(&process, wait_budget)?)
    {
        remove_manifest_if_matches(state_dir, &manifest)?;
        return Ok(Some(manifest));
    }

    if !force {
        graceful?;
        bail!(
            "agent daemon (pid {}) did not exit within {}s; retry with `teshi daemon stop --force`",
            manifest.pid,
            wait_budget.as_secs()
        );
    }

    anyhow::ensure!(
        manifest.process_start.as_deref() == Some(process.started.as_str()),
        "missing matching process creation identity in daemon manifest; refusing unsafe force close"
    );
    processes::terminate(&process)?;
    let _ = processes::wait_for_exit(&process, Duration::from_secs(3));
    remove_manifest_if_matches(state_dir, &manifest)?;
    Ok(Some(manifest))
}

fn request_graceful_shutdown(manifest: &AgentDaemonManifest) -> Result<()> {
    let client = blocking_loopback_client(Duration::from_secs(3))?;
    let url = format!("http://127.0.0.1:{}/api/v1/shutdown", manifest.port);
    let response = client
        .post(&url)
        .bearer_auth(&manifest.token)
        .send()
        .context("request agent daemon graceful shutdown")?;
    if !response.status().is_success() {
        bail!(
            "agent daemon rejected shutdown with HTTP {}",
            response.status()
        );
    }
    Ok(())
}

/// Inspect the live OS process identity for the current process.
pub fn current_process_identity() -> Result<Option<ProcessIdentity>> {
    Ok(processes::inspect(std::process::id())?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_round_trip_and_matching_removal() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = AgentDaemonManifest {
            pid: std::process::id(),
            port: 43210,
            started: Utc::now(),
            process_start: Some("start-1".into()),
            token: generate_token().unwrap(),
            protocol_version: AGENT_DAEMON_PROTOCOL_VERSION,
            build_identity: teshi_core::version::build_identity(),
        };
        assert_eq!(manifest.token.len(), 64);
        save_manifest(dir.path(), &manifest).unwrap();
        assert_eq!(load_manifest(dir.path()), Some(manifest.clone()));

        let different = AgentDaemonManifest {
            port: 43211,
            ..manifest.clone()
        };
        remove_manifest_if_matches(dir.path(), &different).unwrap();
        assert!(
            load_manifest(dir.path()).is_some(),
            "non-matching manifest must not be removed"
        );

        remove_manifest_if_matches(dir.path(), &manifest).unwrap();
        assert!(load_manifest(dir.path()).is_none());
    }

    #[test]
    fn token_generation_is_unique_and_hex() {
        let a = generate_token().unwrap();
        let b = generate_token().unwrap();
        assert_ne!(a, b);
        assert_eq!(a.len(), 64);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn ensure_does_not_replace_a_live_process_when_health_fails() {
        let dir = tempfile::tempdir().unwrap();
        let process_start = current_process_identity()
            .ok()
            .flatten()
            .map(|identity| identity.started);
        let manifest = AgentDaemonManifest {
            pid: std::process::id(),
            port: 1,
            started: Utc::now(),
            process_start,
            token: generate_token().unwrap(),
            protocol_version: AGENT_DAEMON_PROTOCOL_VERSION,
            build_identity: teshi_core::version::build_identity(),
        };
        save_manifest(dir.path(), &manifest).unwrap();
        assert!(daemon_process_alive(dir.path()));

        let error = ensure_agent_daemon_with_exe(
            dir.path(),
            Some(std::path::Path::new("/nonexistent-teshi-agent-daemon")),
            Duration::from_millis(350),
        )
        .expect_err("a live process must not be replaced when health fails");
        let message = error.to_string();
        assert!(
            message.contains("teshi daemon restart"),
            "expected restart guidance, got: {message}"
        );
        assert_eq!(
            load_manifest(dir.path()).as_ref().map(|m| m.pid),
            Some(manifest.pid)
        );
    }

    #[test]
    fn ensure_removes_stale_manifest_for_a_dead_pid() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = AgentDaemonManifest {
            pid: u32::MAX,
            port: 1,
            started: Utc::now(),
            process_start: Some("not-a-real-process-start".into()),
            token: generate_token().unwrap(),
            protocol_version: AGENT_DAEMON_PROTOCOL_VERSION,
            build_identity: teshi_core::version::build_identity(),
        };
        save_manifest(dir.path(), &manifest).unwrap();
        assert!(!daemon_process_alive(dir.path()));

        let error = ensure_agent_daemon_with_exe(
            dir.path(),
            Some(std::path::Path::new("/nonexistent-teshi-agent-daemon")),
            Duration::from_millis(200),
        )
        .expect_err("spawn of a missing executable must fail");
        assert!(
            load_manifest(dir.path()).is_none(),
            "stale dead-pid manifest must be removed before spawn; error was: {error}"
        );
    }
}
