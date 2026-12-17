//! ACP Runtime detection, compatibility probing, caching, and resolution.
//!
//! Resolves whether an `AcpAgentProfile` launches via a host-installed System
//! Runtime (e.g. `agy acp`) or a Teshi-managed Registry package before a new
//! session is created.

use std::{
    collections::HashMap,
    env, fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use tokio::sync::mpsc;

use crate::{
    AcpAgentCommand, AcpClient, ClientInfo, PermissionPolicy,
    client::AcpClientConfig,
    profile::{AcpAgentProfile, RuntimeMode},
    resolve_executable,
};

const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeSource {
    System,
    Managed,
}

impl std::fmt::Display for RuntimeSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::System => f.write_str("system"),
            Self::Managed => f.write_str("managed"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompatibilityStatus {
    Compatible { version: Option<String> },
    Incompatible { reason: String },
    Unavailable { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedRuntime {
    pub source: RuntimeSource,
    pub command: AcpAgentCommand,
    pub detected_version: Option<String>,
    pub fallback_reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SystemRuntimeSpec {
    pub program: &'static str,
    pub args: &'static [&'static str],
}

pub fn builtin_system_spec(agent_id: &str) -> Option<SystemRuntimeSpec> {
    match agent_id {
        "antigravity-acp" => Some(SystemRuntimeSpec {
            program: "agy",
            args: &["acp"],
        }),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ProbeCacheKey {
    pub program: PathBuf,
    pub file_len: u64,
    pub modified_nanos: u128,
}

impl ProbeCacheKey {
    pub fn from_path(program: &Path) -> Option<Self> {
        let meta = fs::metadata(program).ok()?;
        let modified_nanos = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        Some(Self {
            program: program.to_path_buf(),
            file_len: meta.len(),
            modified_nanos,
        })
    }
}

#[derive(Debug, Default)]
pub struct ProbeCache {
    entries: Mutex<HashMap<ProbeCacheKey, CompatibilityStatus>>,
}

impl ProbeCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, key: &ProbeCacheKey) -> Option<CompatibilityStatus> {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(key)
            .cloned()
    }

    pub fn insert(&self, key: ProbeCacheKey, status: CompatibilityStatus) {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, status);
    }
}

fn global_probe_cache() -> &'static Arc<ProbeCache> {
    static CACHE: OnceLock<Arc<ProbeCache>> = OnceLock::new();
    CACHE.get_or_init(|| Arc::new(ProbeCache::new()))
}

pub trait CompatibilityProbe: Send + Sync {
    fn probe(&self, command: &AcpAgentCommand) -> CompatibilityStatus;
}

/// Probes an external ACP binary by spawning it and running `initialize`.
#[derive(Debug, Default, Clone, Copy)]
pub struct AcpInitializeProbe;

impl CompatibilityProbe for AcpInitializeProbe {
    fn probe(&self, command: &AcpAgentCommand) -> CompatibilityStatus {
        let command = command.clone();
        let handle = std::thread::spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(err) => {
                    return CompatibilityStatus::Incompatible {
                        reason: format!("failed to build probe runtime: {err}"),
                    };
                }
            };
            rt.block_on(async move { probe_async(command).await })
        });
        match handle.join() {
            Ok(status) => status,
            Err(_) => CompatibilityStatus::Incompatible {
                reason: "ACP compatibility probe thread panicked".into(),
            },
        }
    }
}

async fn probe_async(command: AcpAgentCommand) -> CompatibilityStatus {
    let (tx, _rx) = mpsc::channel(32);
    let config = AcpClientConfig {
        client_info: ClientInfo {
            name: "teshi-runtime-probe".into(),
            version: env!("CARGO_PKG_VERSION").into(),
        },
        request_timeout: PROBE_TIMEOUT,
        ..AcpClientConfig::default()
    };

    let mut client =
        match AcpClient::spawn(command, config, tx, PermissionPolicy::Manual, None).await {
            Ok(client) => client,
            Err(err) => {
                return CompatibilityStatus::Incompatible {
                    reason: format!("failed to start system ACP runtime: {err}"),
                };
            }
        };

    let init_result = client.initialize().await;

    let _ = client.shutdown().await;

    match init_result {
        Ok(info) => CompatibilityStatus::Compatible {
            version: info
                .agent_info
                .get("version")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned),
        },
        Err(err) => CompatibilityStatus::Incompatible {
            reason: format!("ACP initialize handshake failed: {err}"),
        },
    }
}

pub struct RuntimeResolver<P = AcpInitializeProbe> {
    probe: P,
    cache: Arc<ProbeCache>,
}

impl Default for RuntimeResolver<AcpInitializeProbe> {
    fn default() -> Self {
        Self {
            probe: AcpInitializeProbe,
            cache: Arc::clone(global_probe_cache()),
        }
    }
}

impl<P: CompatibilityProbe> RuntimeResolver<P> {
    pub fn new(probe: P) -> Self {
        Self {
            probe,
            cache: Arc::new(ProbeCache::new()),
        }
    }

    pub fn resolve(&self, profile: &AcpAgentProfile, cwd: PathBuf) -> Result<ResolvedRuntime> {
        match profile.runtime_mode {
            RuntimeMode::Managed => {
                let command = profile.command(cwd)?;
                Ok(ResolvedRuntime {
                    source: RuntimeSource::Managed,
                    command,
                    detected_version: profile.managed_version.clone(),
                    fallback_reason: None,
                })
            }
            RuntimeMode::System => {
                let (command, version) = self.resolve_compatible_system(profile, cwd)?;
                Ok(ResolvedRuntime {
                    source: RuntimeSource::System,
                    command,
                    detected_version: version,
                    fallback_reason: None,
                })
            }
            RuntimeMode::Auto => match self.resolve_compatible_system(profile, cwd.clone()) {
                Ok((command, version)) => Ok(ResolvedRuntime {
                    source: RuntimeSource::System,
                    command,
                    detected_version: version,
                    fallback_reason: None,
                }),
                Err(err) => {
                    let command = profile.command(cwd).with_context(|| {
                        format!(
                            "system runtime unavailable ({err}) and managed runtime failed to build"
                        )
                    })?;
                    Ok(ResolvedRuntime {
                        source: RuntimeSource::Managed,
                        command,
                        detected_version: profile.managed_version.clone(),
                        fallback_reason: Some(err.to_string()),
                    })
                }
            },
        }
    }

    fn resolve_compatible_system(
        &self,
        profile: &AcpAgentProfile,
        cwd: PathBuf,
    ) -> Result<(AcpAgentCommand, Option<String>)> {
        let command = build_system_command(profile, cwd)?;
        let cache_key = ProbeCacheKey::from_path(&command.program);
        let status = if let Some(key) = cache_key.as_ref()
            && let Some(cached) = self.cache.get(key)
        {
            cached
        } else {
            let probed = self.probe.probe(&command);
            if let Some(key) = cache_key {
                self.cache.insert(key, probed.clone());
            }
            probed
        };

        match status {
            CompatibilityStatus::Compatible { version } => Ok((command, version)),
            CompatibilityStatus::Incompatible { reason }
            | CompatibilityStatus::Unavailable { reason } => bail!("{reason}"),
        }
    }
}

pub fn build_system_command(profile: &AcpAgentProfile, cwd: PathBuf) -> Result<AcpAgentCommand> {
    let (program, args) = if let Some(configured) = &profile.system_program {
        let resolved = resolve_system_program(configured)?;
        let args = if profile.system_args.is_empty() {
            builtin_system_spec(&profile.id)
                .map(|spec| spec.args.iter().map(|s| (*s).to_owned()).collect())
                .unwrap_or_default()
        } else {
            profile.system_args.clone()
        };
        (resolved, args)
    } else if let Some(spec) = builtin_system_spec(&profile.id) {
        let resolved = resolve_builtin_program(&profile.id, spec.program)?;
        let args = if profile.system_args.is_empty() {
            spec.args.iter().map(|s| (*s).to_owned()).collect()
        } else {
            profile.system_args.clone()
        };
        (resolved, args)
    } else {
        bail!("no system runtime configured for ACP Agent {}", profile.id);
    };

    let env = profile.resolve_env()?;
    Ok(AcpAgentCommand {
        program,
        args,
        cwd,
        env,
    })
}

fn resolve_system_program(program: &Path) -> Result<PathBuf> {
    if program.components().count() > 1 || program.is_absolute() {
        if program.is_file() {
            return Ok(program.to_path_buf());
        }
        bail!(
            "configured system program {} was not found",
            program.display()
        );
    }
    let name = program
        .to_str()
        .context("system program name is not valid UTF-8")?;
    resolve_executable(None, name, env::var_os("PATH").as_deref())
        .map_err(|err| anyhow::anyhow!("system program '{name}' not found on PATH: {err}"))
}

fn resolve_builtin_program(agent_id: &str, default_name: &str) -> Result<PathBuf> {
    if let Ok(found) = resolve_executable(None, default_name, env::var_os("PATH").as_deref()) {
        return Ok(found);
    }

    #[cfg(windows)]
    if agent_id == "antigravity-acp"
        && let Some(local_app_data) = dirs::data_local_dir()
    {
        for candidate in [
            local_app_data.join("agy").join("bin").join("agy.exe"),
            local_app_data.join("agy").join("bin").join("agy.EXE"),
            local_app_data.join("Programs").join("agy").join("agy.exe"),
        ] {
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }

    #[cfg(not(windows))]
    let _ = agent_id;

    bail!("system CLI '{default_name}' for {agent_id} was not found")
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    struct MockProbe {
        calls: AtomicUsize,
        result: CompatibilityStatus,
    }

    impl MockProbe {
        fn new(result: CompatibilityStatus) -> Self {
            Self {
                calls: AtomicUsize::new(0),
                result,
            }
        }
    }

    impl CompatibilityProbe for MockProbe {
        fn probe(&self, _command: &AcpAgentCommand) -> CompatibilityStatus {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.result.clone()
        }
    }

    fn test_profile(
        mode: RuntimeMode,
        system_program: Option<PathBuf>,
        managed_program: PathBuf,
    ) -> AcpAgentProfile {
        AcpAgentProfile {
            id: "antigravity-acp".into(),
            name: "Google Antigravity".into(),
            program: managed_program,
            args: vec![],
            env: HashMap::from([("TEST_VAR".into(), "1".into())]),
            env_from: HashMap::new(),
            runtime_mode: mode,
            managed_version: Some("1.5.2".into()),
            previous_version: None,
            system_program,
            system_args: vec!["acp".into()],
            ..Default::default()
        }
    }

    #[test]
    fn managed_mode_forces_managed_runtime() {
        let dir = tempfile::tempdir().unwrap();
        let sys_bin = dir.path().join("agy");
        let managed_bin = dir.path().join("agy_acp_server");
        fs::write(&sys_bin, b"sys").unwrap();
        fs::write(&managed_bin, b"managed").unwrap();

        let probe = MockProbe::new(CompatibilityStatus::Compatible {
            version: Some("1.5.31".into()),
        });
        let resolver = RuntimeResolver::new(probe);
        let profile = test_profile(RuntimeMode::Managed, Some(sys_bin), managed_bin.clone());

        let resolved = resolver
            .resolve(&profile, dir.path().to_path_buf())
            .unwrap();
        assert_eq!(resolved.source, RuntimeSource::Managed);
        assert_eq!(resolved.command.program, managed_bin);
        assert_eq!(resolved.detected_version.as_deref(), Some("1.5.2"));
    }

    #[test]
    fn auto_mode_prefers_compatible_system_runtime_without_version_comparison() {
        let dir = tempfile::tempdir().unwrap();
        let sys_bin = dir.path().join("agy");
        let managed_bin = dir.path().join("agy_acp_server");
        fs::write(&sys_bin, b"sys").unwrap();
        fs::write(&managed_bin, b"managed").unwrap();

        // System version is "1.0.0" (lower than managed "1.5.2"), yet Auto still
        // picks System because compatibility—not version comparison—drives Auto.
        let probe = MockProbe::new(CompatibilityStatus::Compatible {
            version: Some("1.0.0".into()),
        });
        let resolver = RuntimeResolver::new(probe);
        let profile = test_profile(RuntimeMode::Auto, Some(sys_bin.clone()), managed_bin);

        let resolved = resolver
            .resolve(&profile, dir.path().to_path_buf())
            .unwrap();
        assert_eq!(resolved.source, RuntimeSource::System);
        assert_eq!(resolved.command.program, sys_bin);
        assert_eq!(resolved.command.args, vec!["acp"]);
        assert_eq!(
            resolved.command.env.get("TEST_VAR").map(String::as_str),
            Some("1")
        );
        assert_eq!(resolved.detected_version.as_deref(), Some("1.0.0"));
        assert_eq!(resolved.fallback_reason, None);
    }

    #[test]
    fn auto_mode_falls_back_to_managed_when_system_incompatible() {
        let dir = tempfile::tempdir().unwrap();
        let sys_bin = dir.path().join("agy");
        let managed_bin = dir.path().join("agy_acp_server");
        fs::write(&sys_bin, b"sys").unwrap();
        fs::write(&managed_bin, b"managed").unwrap();

        let probe = MockProbe::new(CompatibilityStatus::Incompatible {
            reason: "initialize failed".into(),
        });
        let resolver = RuntimeResolver::new(probe);
        let profile = test_profile(RuntimeMode::Auto, Some(sys_bin), managed_bin.clone());

        let resolved = resolver
            .resolve(&profile, dir.path().to_path_buf())
            .unwrap();
        assert_eq!(resolved.source, RuntimeSource::Managed);
        assert_eq!(resolved.command.program, managed_bin);
        assert!(
            resolved
                .fallback_reason
                .as_deref()
                .unwrap_or_default()
                .contains("initialize failed")
        );
    }

    #[test]
    fn system_mode_fails_when_incompatible_without_falling_back() {
        let dir = tempfile::tempdir().unwrap();
        let sys_bin = dir.path().join("agy");
        let managed_bin = dir.path().join("agy_acp_server");
        fs::write(&sys_bin, b"sys").unwrap();
        fs::write(&managed_bin, b"managed").unwrap();

        let probe = MockProbe::new(CompatibilityStatus::Incompatible {
            reason: "unsupported protocol".into(),
        });
        let resolver = RuntimeResolver::new(probe);
        let profile = test_profile(RuntimeMode::System, Some(sys_bin), managed_bin);

        let err = resolver
            .resolve(&profile, dir.path().to_path_buf())
            .unwrap_err();
        assert!(err.to_string().contains("unsupported protocol"));
    }

    #[test]
    fn probe_cache_avoids_repeated_probing_for_unchanged_binary() {
        let dir = tempfile::tempdir().unwrap();
        let sys_bin = dir.path().join("agy");
        let managed_bin = dir.path().join("agy_acp_server");
        fs::write(&sys_bin, b"sys").unwrap();
        fs::write(&managed_bin, b"managed").unwrap();

        let resolver = RuntimeResolver::new(MockProbe::new(CompatibilityStatus::Compatible {
            version: Some("1.5.31".into()),
        }));
        let profile = test_profile(RuntimeMode::Auto, Some(sys_bin), managed_bin);

        let first = resolver
            .resolve(&profile, dir.path().to_path_buf())
            .unwrap();
        let second = resolver
            .resolve(&profile, dir.path().to_path_buf())
            .unwrap();
        assert_eq!(first.source, RuntimeSource::System);
        assert_eq!(second.source, RuntimeSource::System);
        assert_eq!(resolver.probe.calls.load(Ordering::SeqCst), 1);
    }
}
