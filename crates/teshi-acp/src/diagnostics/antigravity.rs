//! Antigravity-specific read-only diagnostics (e.g., global hooks compatibility).

use std::{fs, path::Path};

use serde_json::Value;

use crate::{
    profile::AcpAgentProfile,
    runtime::{ResolvedRuntime, RuntimeSource},
};

use super::{AgentDiagnostics, DiagnosticCheck, DiagnosticLayer, DiagnosticStatus};

pub struct AntigravityDiagnostics;

impl AgentDiagnostics for AntigravityDiagnostics {
    fn diagnose(
        &self,
        _profile: &AcpAgentProfile,
        resolved: Option<&ResolvedRuntime>,
    ) -> Vec<DiagnosticCheck> {
        let Some(home) = dirs::home_dir() else {
            return Vec::new();
        };
        let hooks_path = home.join(".gemini").join("config").join("hooks.json");
        check_hooks_file(&hooks_path, resolved)
    }
}

pub fn check_hooks_file(
    hooks_path: &Path,
    resolved: Option<&ResolvedRuntime>,
) -> Vec<DiagnosticCheck> {
    if !hooks_path.is_file() {
        return Vec::new();
    }
    let Ok(raw) = fs::read_to_string(hooks_path) else {
        return Vec::new();
    };
    let Ok(json) = serde_json::from_str::<Value>(&raw) else {
        return vec![DiagnosticCheck {
            layer: DiagnosticLayer::L1Discovery,
            name: "antigravity_hooks_config".into(),
            status: DiagnosticStatus::Warn,
            detail: format!("{} is not valid JSON", hooks_path.display()),
            recommendation: Some("Validate or fix the JSON syntax in hooks.json".into()),
        }];
    };

    let parameterized_hooks = find_parameterized_pre_tool_hooks(&json);
    if parameterized_hooks.is_empty() {
        return Vec::new();
    }

    let is_legacy_managed = resolved.is_some_and(|r| {
        r.source == RuntimeSource::Managed
            && r.detected_version
                .as_deref()
                .is_some_and(|v| v == "1.5.2" || v.starts_with("1.5.2"))
    });

    if cfg!(windows) && is_legacy_managed {
        vec![DiagnosticCheck {
            layer: DiagnosticLayer::L5ToolExecution,
            name: "antigravity_hooks_compat".into(),
            status: DiagnosticStatus::Warn,
            detail: format!(
                "Parameterized PreToolUse hook(s) [{}] detected in {} while active runtime is legacy Managed ({})",
                parameterized_hooks.join(", "),
                hooks_path.display(),
                resolved
                    .and_then(|r| r.detected_version.as_deref())
                    .unwrap_or("unknown")
            ),
            recommendation: Some(
                "Run `teshi acp update antigravity-acp` or switch to `teshi acp runtime antigravity-acp system` (if `agy` >= 1.5.31 is installed)".into(),
            ),
        }]
    } else {
        vec![DiagnosticCheck {
            layer: DiagnosticLayer::L1Discovery,
            name: "antigravity_hooks_detected".into(),
            status: DiagnosticStatus::Pass,
            detail: format!(
                "External PreToolUse hook(s) [{}] detected in {} (read-only check)",
                parameterized_hooks.join(", "),
                hooks_path.display()
            ),
            recommendation: None,
        }]
    }
}

fn find_parameterized_pre_tool_hooks(root: &Value) -> Vec<String> {
    let Some(obj) = root.as_object() else {
        return Vec::new();
    };
    let mut hits = Vec::new();
    for (hook_name, spec) in obj {
        if spec.get("enabled").and_then(Value::as_bool) == Some(false) {
            continue;
        }
        let Some(pre_tool) = spec.get("PreToolUse").and_then(Value::as_array) else {
            continue;
        };
        let has_spaced_command = pre_tool.iter().any(|group| {
            group
                .get("hooks")
                .and_then(Value::as_array)
                .is_some_and(|hooks| {
                    hooks.iter().any(|h| {
                        h.get("command")
                            .and_then(Value::as_str)
                            .is_some_and(|cmd| cmd.contains(' '))
                    })
                })
        });
        if has_spaced_command {
            hits.push(hook_name.clone());
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use crate::AcpAgentCommand;

    use super::*;

    #[test]
    fn detects_parameterized_pre_tool_hook_on_legacy_managed_runtime() {
        let dir = tempfile::tempdir().unwrap();
        let hooks_path = dir.path().join("hooks.json");
        fs::write(
            &hooks_path,
            r#"{
                "example-status-hook": {
                    "PreToolUse": [{
                        "matcher": "*",
                        "hooks": [{
                            "type": "command",
                            "command": "C:\\WINDOWS\\System32\\cmd.exe /d /v:off /c \"echo ok\""
                        }]
                    }]
                }
            }"#,
        )
        .unwrap();

        let resolved = ResolvedRuntime {
            source: RuntimeSource::Managed,
            command: AcpAgentCommand {
                program: "agy_acp_server.exe".into(),
                args: vec![],
                cwd: dir.path().to_path_buf(),
                env: HashMap::new(),
            },
            detected_version: Some("1.5.2".into()),
            fallback_reason: None,
        };

        let checks = check_hooks_file(&hooks_path, Some(&resolved));
        assert_eq!(checks.len(), 1);
        assert!(checks[0].detail.contains("example-status-hook"));
        if cfg!(windows) {
            assert_eq!(checks[0].status, DiagnosticStatus::Warn);
            assert!(checks[0].recommendation.is_some());
        }
    }
}
