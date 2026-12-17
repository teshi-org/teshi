//! Layered ACP diagnostics (`teshi acp doctor`).

pub mod antigravity;
pub mod generic;

use std::path::PathBuf;

use serde::Serialize;
use tokio::sync::mpsc;

use crate::{
    AcpClient, ClientInfo, PermissionPolicy,
    client::AcpClientConfig,
    profile::{AcpAgentProfile, RuntimeMode},
    runtime::{ResolvedRuntime, RuntimeResolver, RuntimeSource, build_system_command},
};

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticLayer {
    L1Discovery,
    L2Protocol,
    L3Authentication,
    L4Session,
    L5ToolExecution,
}

impl std::fmt::Display for DiagnosticLayer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::L1Discovery => f.write_str("L1 Discovery"),
            Self::L2Protocol => f.write_str("L2 Protocol"),
            Self::L3Authentication => f.write_str("L3 Authentication"),
            Self::L4Session => f.write_str("L4 Session"),
            Self::L5ToolExecution => f.write_str("L5 Tool Execution"),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticStatus {
    Pass,
    Warn,
    Fail,
    Skipped,
}

impl std::fmt::Display for DiagnosticStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Pass => f.write_str("PASS"),
            Self::Warn => f.write_str("WARN"),
            Self::Fail => f.write_str("FAIL"),
            Self::Skipped => f.write_str("SKIP"),
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct DiagnosticCheck {
    pub layer: DiagnosticLayer,
    pub name: String,
    pub status: DiagnosticStatus,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recommendation: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct DoctorReport {
    pub agent_id: String,
    pub runtime_mode: RuntimeMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_program: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_program: Option<PathBuf>,
    pub managed_program: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub managed_version: Option<String>,
    pub checks: Vec<DiagnosticCheck>,
}

pub trait AgentDiagnostics: Send + Sync {
    fn diagnose(
        &self,
        profile: &AcpAgentProfile,
        resolved: Option<&ResolvedRuntime>,
    ) -> Vec<DiagnosticCheck>;
}

pub fn diagnostics_for_agent(agent_id: &str) -> Box<dyn AgentDiagnostics> {
    match agent_id {
        "antigravity-acp" => Box::new(antigravity::AntigravityDiagnostics),
        _ => Box::new(generic::GenericDiagnostics),
    }
}

pub fn run_doctor(profile: &AcpAgentProfile, cwd: PathBuf, deep: bool) -> DoctorReport {
    let mut checks = Vec::new();
    let system_program = build_system_command(profile, cwd.clone())
        .ok()
        .map(|cmd| cmd.program);

    // L1: Discovery
    let resolved = match RuntimeResolver::default().resolve(profile, cwd.clone()) {
        Ok(res) => {
            let mut detail = format!(
                "Resolved {} runtime at {}",
                res.source,
                res.command.program.display()
            );
            if let Some(ver) = &res.detected_version {
                detail.push_str(&format!(" (version {ver})"));
            }
            if let Some(reason) = &res.fallback_reason {
                detail.push_str(&format!(" [fallback from system: {reason}]"));
            }
            checks.push(DiagnosticCheck {
                layer: DiagnosticLayer::L1Discovery,
                name: "runtime_resolution".into(),
                status: if res.fallback_reason.is_some() {
                    DiagnosticStatus::Warn
                } else {
                    DiagnosticStatus::Pass
                },
                detail,
                recommendation: res.fallback_reason.as_ref().map(|_| {
                    format!(
                        "Install or fix the system CLI for {} or run `teshi acp update {}`",
                        profile.id, profile.id
                    )
                }),
            });
            Some(res)
        }
        Err(err) => {
            checks.push(DiagnosticCheck {
                layer: DiagnosticLayer::L1Discovery,
                name: "runtime_resolution".into(),
                status: DiagnosticStatus::Fail,
                detail: err.to_string(),
                recommendation: Some(format!(
                    "Check executable path or switch runtime mode with `teshi acp runtime {} auto`",
                    profile.id
                )),
            });
            None
        }
    };

    // L2, L3, and optional L4/L5
    if let Some(res) = &resolved {
        let mut runtime_checks = run_protocol_checks(res, cwd, deep);
        checks.append(&mut runtime_checks);
    } else {
        checks.push(DiagnosticCheck {
            layer: DiagnosticLayer::L2Protocol,
            name: "acp_initialize".into(),
            status: DiagnosticStatus::Skipped,
            detail: "Skipped because L1 runtime resolution failed".into(),
            recommendation: None,
        });
        checks.push(DiagnosticCheck {
            layer: DiagnosticLayer::L3Authentication,
            name: "acp_auth".into(),
            status: DiagnosticStatus::Skipped,
            detail: "Skipped because L1 runtime resolution failed".into(),
            recommendation: None,
        });
    }

    if !deep {
        if !checks.iter().any(|c| c.layer == DiagnosticLayer::L4Session) {
            checks.push(DiagnosticCheck {
                layer: DiagnosticLayer::L4Session,
                name: "acp_session_new".into(),
                status: DiagnosticStatus::Skipped,
                detail: "Pass `--deep` to test live session creation".into(),
                recommendation: None,
            });
        }
        if !checks
            .iter()
            .any(|c| c.layer == DiagnosticLayer::L5ToolExecution)
        {
            checks.push(DiagnosticCheck {
                layer: DiagnosticLayer::L5ToolExecution,
                name: "acp_tool_execution".into(),
                status: DiagnosticStatus::Skipped,
                detail: "Pass `--deep` to test live tool execution (may consume model quota)"
                    .into(),
                recommendation: None,
            });
        }
    }

    let agent_diag = diagnostics_for_agent(&profile.id);
    checks.extend(agent_diag.diagnose(profile, resolved.as_ref()));

    DoctorReport {
        agent_id: profile.id.clone(),
        runtime_mode: profile.runtime_mode,
        active_source: resolved.as_ref().map(|r| r.source.to_string()),
        active_program: resolved.as_ref().map(|r| r.command.program.clone()),
        active_version: resolved
            .as_ref()
            .and_then(|r| r.detected_version.clone())
            .or_else(|| {
                resolved
                    .as_ref()
                    .filter(|r| r.source == RuntimeSource::Managed)
                    .and(profile.managed_version.clone())
            }),
        system_program,
        managed_program: profile.program.clone(),
        managed_version: profile.managed_version.clone(),
        checks,
    }
}

fn run_protocol_checks(
    resolved: &ResolvedRuntime,
    cwd: PathBuf,
    deep: bool,
) -> Vec<DiagnosticCheck> {
    let command = resolved.command.clone();
    let handle = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        match rt {
            Ok(rt) => rt.block_on(async move { probe_layers_async(command, cwd, deep).await }),
            Err(err) => vec![DiagnosticCheck {
                layer: DiagnosticLayer::L2Protocol,
                name: "acp_initialize".into(),
                status: DiagnosticStatus::Fail,
                detail: format!("failed to create async runtime: {err}"),
                recommendation: None,
            }],
        }
    });
    handle.join().unwrap_or_else(|_| {
        vec![DiagnosticCheck {
            layer: DiagnosticLayer::L2Protocol,
            name: "acp_initialize".into(),
            status: DiagnosticStatus::Fail,
            detail: "diagnostic probe thread panicked".into(),
            recommendation: None,
        }]
    })
}

async fn probe_layers_async(
    command: crate::AcpAgentCommand,
    cwd: PathBuf,
    deep: bool,
) -> Vec<DiagnosticCheck> {
    let mut checks = Vec::new();
    let (tx, _rx) = mpsc::channel(64);
    let config = AcpClientConfig {
        client_info: ClientInfo {
            name: "teshi-doctor".into(),
            version: env!("CARGO_PKG_VERSION").into(),
        },
        request_timeout: std::time::Duration::from_secs(15),
        ..AcpClientConfig::default()
    };

    let mut client =
        match AcpClient::spawn(command, config, tx, PermissionPolicy::Manual, None).await {
            Ok(client) => client,
            Err(err) => {
                checks.push(DiagnosticCheck {
                    layer: DiagnosticLayer::L2Protocol,
                    name: "acp_initialize".into(),
                    status: DiagnosticStatus::Fail,
                    detail: format!("failed to spawn ACP process: {err}"),
                    recommendation: None,
                });
                return checks;
            }
        };

    let init = match client.initialize().await {
        Ok(init) => {
            let ver = init
                .agent_info
                .get("version")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown");
            checks.push(DiagnosticCheck {
                layer: DiagnosticLayer::L2Protocol,
                name: "acp_initialize".into(),
                status: DiagnosticStatus::Pass,
                detail: format!(
                    "ACP initialize succeeded (protocol {:?}, agent version {ver})",
                    init.protocol_version
                ),
                recommendation: None,
            });
            init
        }
        Err(err) => {
            checks.push(DiagnosticCheck {
                layer: DiagnosticLayer::L2Protocol,
                name: "acp_initialize".into(),
                status: DiagnosticStatus::Fail,
                detail: format!("ACP initialize failed: {err}"),
                recommendation: None,
            });
            let _ = client.shutdown().await;
            return checks;
        }
    };

    // L3 Authentication
    if init.auth_methods.is_empty() && init.auth_method_details.is_empty() {
        checks.push(DiagnosticCheck {
            layer: DiagnosticLayer::L3Authentication,
            name: "acp_auth".into(),
            status: DiagnosticStatus::Pass,
            detail: "No explicit auth methods advertised (implicit or pre-authenticated)".into(),
            recommendation: None,
        });
    } else {
        checks.push(DiagnosticCheck {
            layer: DiagnosticLayer::L3Authentication,
            name: "acp_auth".into(),
            status: DiagnosticStatus::Pass,
            detail: format!(
                "Advertised auth methods: {}",
                if !init.auth_methods.is_empty() {
                    init.auth_methods.join(", ")
                } else {
                    init.auth_method_details
                        .iter()
                        .map(|m| m.id.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                }
            ),
            recommendation: None,
        });
    }

    // L4 Session (--deep only)
    if deep {
        match client.new_session(cwd).await {
            Ok(session) => {
                checks.push(DiagnosticCheck {
                    layer: DiagnosticLayer::L4Session,
                    name: "acp_session_new".into(),
                    status: DiagnosticStatus::Pass,
                    detail: format!("Created test session {}", session.id),
                    recommendation: None,
                });
                // L5 Tool Execution (--deep only)
                match client
                    .prompt(
                        &session,
                        "Reply with OK without running tools if possible, or run `echo ok`.",
                    )
                    .await
                {
                    Ok(stop_reason) => checks.push(DiagnosticCheck {
                        layer: DiagnosticLayer::L5ToolExecution,
                        name: "acp_tool_execution".into(),
                        status: DiagnosticStatus::Pass,
                        detail: format!("Deep prompt completed (stopReason: {:?})", stop_reason),
                        recommendation: None,
                    }),
                    Err(err) => checks.push(DiagnosticCheck {
                        layer: DiagnosticLayer::L5ToolExecution,
                        name: "acp_tool_execution".into(),
                        status: DiagnosticStatus::Fail,
                        detail: format!("Deep prompt/tool execution failed: {err}"),
                        recommendation: None,
                    }),
                }
            }
            Err(err) => {
                checks.push(DiagnosticCheck {
                    layer: DiagnosticLayer::L4Session,
                    name: "acp_session_new".into(),
                    status: DiagnosticStatus::Fail,
                    detail: format!("session/new failed: {err}"),
                    recommendation: Some(
                        "Verify authentication/login status for this ACP agent".into(),
                    ),
                });
            }
        }
    }

    let _ = client.shutdown().await;
    checks
}
