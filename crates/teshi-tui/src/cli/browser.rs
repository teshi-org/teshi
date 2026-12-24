use std::collections::BTreeMap;
use std::fs;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};
use teshi_engine::{
    BrowserAction, BrowserAgentError, BrowserAgentErrorCode, BrowserConsoleLevel,
    BrowserElementInput, BrowserFeatureId, BrowserMode, BrowserOperation, BrowserOperationResponse,
    BrowserOperations, BrowserPrivilegedCapability, BrowserScreenshotFormat, BrowserTarget,
    BrowserWaitCondition, LocatorIntent, PageContextRevision, PlaywrightLocatorCandidate,
    RuntimeConfig, StepBinding, TeshiEngine, chrome_broker_pairing_approve,
    chrome_broker_pairing_list, chrome_broker_pairing_remove, chrome_broker_pairing_store,
    default_browser_service_script, default_winapp_service_script, ensure_user_chrome_broker,
    fetch_chrome_broker_endpoint, load_project_settings, open_project, read_active_step,
    send_sidecar_command_with_timeout, start_browser_sidecar, stop_browser_sidecar,
};

use super::browser_endpoint::{
    auto_reconnect_enabled, doctor_endpoint, ensure_sidecar_healthy, read_cdp_endpoint,
    reconnect_chrome_broker, reconnect_embedded, resolve_browser_project_root,
    write_cdp_endpoint_from_rust, write_chrome_broker_endpoint,
};
use super::check::preflight_feature;
use super::locator_verify::{LocatorVerifyRecord, append_locator_verify, verify_record_json};
use super::replay_screenshots::{
    ReplayScreenshotEntry, artifact_path_from_screenshot_payload, capture_and_save_screenshot,
    iso_now, load_or_create_index, save_index, save_screenshot_from_artifact,
};
use super::{
    BrowserArtifactCleanupArgs, BrowserAuditArgs, BrowserCdpArgs, BrowserCommand,
    BrowserConsoleCommand, BrowserConsoleListArgs, BrowserConsoleStartArgs,
    BrowserContentSettingArgs, BrowserCookiesArgs, BrowserEvidenceArgs, BrowserExecuteArgs,
    BrowserExtensionsArgs, BrowserGrantCommand, BrowserJavascriptArgs, BrowserLeaseCommand,
    BrowserLocatorArgs, BrowserLocatorVerifyArgs, BrowserNavigateArgs, BrowserNetworkCommand,
    BrowserNetworkDetailArgs, BrowserNetworkListArgs, BrowserNetworkStartArgs,
    BrowserPairingApproveArgs, BrowserPairingCommand, BrowserPairingOriginArgs, BrowserPdfArgs,
    BrowserProfileLabelCommand, BrowserReconnectArgs, BrowserReplayArgs, BrowserScreenshotArgs,
    BrowserSelectorArgs, BrowserServeEmbeddedArgs, BrowserSnapshotArgs, BrowserTabCommand,
    BrowserTargetArgs, BrowserVerifyArgs,
};

/// Handles `teshi browser ...` subcommands.
pub fn handle_browser_command(action: &BrowserCommand) -> Result<()> {
    if let BrowserCommand::Pairing { action } = action {
        return pairing(action);
    }
    let cwd = std::env::current_dir().context("resolve current directory")?;
    let project_root = match action {
        BrowserCommand::Replay(args) => replay_project_root(&cwd, args.feature.as_deref()),
        _ => resolve_browser_project_root(&cwd).unwrap_or(cwd),
    };
    match action {
        BrowserCommand::Pairing { action } => pairing(action),
        BrowserCommand::Sessions => {
            ensure_cli_chrome_broker(&project_root)?;
            run_typed_operation(
                &project_root,
                BrowserOperation::ListBrowserSessions,
                Duration::from_secs(15),
            )
        }
        BrowserCommand::Tabs(args) => run_typed_operation(
            &project_root,
            BrowserOperation::ListBrowserTabs {
                extension_instance_id: args.session.clone(),
            },
            Duration::from_secs(15),
        ),
        BrowserCommand::Lookup(args) => run_typed_operation(
            &project_root,
            BrowserOperation::LookupBrowserSessions {
                extension_instance_id: args.session.clone(),
                profile_label: args.label.clone(),
                browser_name: args.browser_name.clone(),
                tab_id: args.tab,
            },
            Duration::from_secs(15),
        ),
        BrowserCommand::ProfileLabel { action } => profile_label(&project_root, action),
        BrowserCommand::Tab { action } => tab_operation(&project_root, action),
        BrowserCommand::Lease { action } => lease(&project_root, action),
        BrowserCommand::Grant { action } => grant(&project_root, action),
        BrowserCommand::Audit(args) => privileged_audit(&project_root, args),
        BrowserCommand::Javascript(args) => privileged_javascript(&project_root, args),
        BrowserCommand::Cdp(args) => privileged_cdp(&project_root, args),
        BrowserCommand::Cookies(args) => privileged_cookies(&project_root, args),
        BrowserCommand::ContentSetting(args) => privileged_content_setting(&project_root, args),
        BrowserCommand::Extensions(args) => privileged_extensions(&project_root, args),
        BrowserCommand::Snapshot(args) => snapshot(&project_root, args),
        BrowserCommand::Scan(args) => scan(&project_root, args),
        BrowserCommand::Navigate(args) => navigate(&project_root, args),
        BrowserCommand::Highlight(args) => highlight(&project_root, args),
        BrowserCommand::ClearHighlight(target) => clear_highlight(&project_root, target),
        BrowserCommand::Execute(args) => execute(&project_root, args),
        BrowserCommand::Replay(args) => replay(&project_root, args),
        BrowserCommand::ServeEmbedded(args) => serve_embedded(args),
        BrowserCommand::Doctor => doctor(&project_root),
        BrowserCommand::Reconnect(args) => reconnect(&project_root, args),
        BrowserCommand::Verify(args) => verify(&project_root, args),
        BrowserCommand::Enhance(args) => enhance(&project_root, args),
        BrowserCommand::HealExecute(args) => heal_execute(&project_root, args),
        BrowserCommand::Locator(args) => locator(&project_root, args),
        BrowserCommand::LocatorVerify(args) => locator_verify(&project_root, args),
        BrowserCommand::Evidence(args) => evidence(&project_root, args),
        BrowserCommand::Screenshot(args) => screenshot(&project_root, args),
        BrowserCommand::Pdf(args) => pdf(&project_root, args),
        BrowserCommand::Console { action } => console(&project_root, action),
        BrowserCommand::Network { action } => network(&project_root, action),
        BrowserCommand::ArtifactCleanup(args) => artifact_cleanup(&project_root, args),
    }
}

fn replay_project_root(cwd: &Path, feature: Option<&str>) -> PathBuf {
    let Some(feature) = feature else {
        return resolve_browser_project_root(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    };
    let path = Path::new(feature);
    if !path.is_absolute() {
        return cwd.to_path_buf();
    }
    teshi_engine::find_project_root(Some(path))
        .or_else(|| path.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| cwd.to_path_buf())
}

fn pairing(action: &BrowserPairingCommand) -> Result<()> {
    match action {
        BrowserPairingCommand::List => {
            let value = if rust_broker_is_live() {
                chrome_broker_pairing_list().map_err(browser_error_to_anyhow)?
            } else {
                let store = chrome_broker_pairing_store().map_err(browser_error_to_anyhow)?;
                json!({
                    "ok": true,
                    "trusted_origins": store.list().map_err(|error| anyhow!(error.message))?,
                    "effective_origins": store
                        .list()
                        .map_err(|error| anyhow!(error.message))?
                        .into_iter()
                        .map(|record| record.origin)
                        .collect::<Vec<_>>(),
                    "pending_pairings": [],
                    "broker": "offline",
                })
            };
            println!("{}", serde_json::to_string_pretty(&value)?);
            Ok(())
        }
        BrowserPairingCommand::Approve(args) => pairing_approve(args),
        BrowserPairingCommand::Remove(args) => pairing_remove(args),
    }
}

fn pairing_approve(args: &BrowserPairingApproveArgs) -> Result<()> {
    let origin = normalize_pairing_origin(&args.origin)?;
    let value = if rust_broker_is_live() {
        chrome_broker_pairing_approve(&origin, args.display_name.as_deref())
            .map_err(browser_error_to_anyhow)?
    } else {
        let store = chrome_broker_pairing_store().map_err(browser_error_to_anyhow)?;
        let change = store
            .add_exact(&origin, args.display_name.as_deref())
            .map_err(|error| anyhow!(error.message))?;
        json!({"ok": true, "changed": change.changed, "origin": origin, "broker": "offline"})
    };
    println!("{}", serde_json::to_string_pretty(&value)?);
    Ok(())
}

fn pairing_remove(args: &BrowserPairingOriginArgs) -> Result<()> {
    let origin = normalize_pairing_origin(&args.origin)?;
    let value = if rust_broker_is_live() {
        chrome_broker_pairing_remove(&origin).map_err(browser_error_to_anyhow)?
    } else {
        let store = chrome_broker_pairing_store().map_err(browser_error_to_anyhow)?;
        let change = store
            .remove_exact(&origin)
            .map_err(|error| anyhow!(error.message))?;
        json!({"ok": true, "changed": change.changed, "origin": origin, "broker": "offline"})
    };
    println!("{}", serde_json::to_string_pretty(&value)?);
    Ok(())
}

fn rust_broker_is_live() -> bool {
    fetch_chrome_broker_endpoint(teshi_engine::CHROME_DISCOVERY_PORT).is_ok_and(|endpoint| {
        endpoint
            .broker_features
            .iter()
            .any(|feature| feature == "transport.v1")
    })
}

fn browser_error_to_anyhow(error: teshi_engine::BrowserError) -> anyhow::Error {
    match error.hint {
        Some(hint) => anyhow!("{} ({hint})", error.message),
        None => anyhow!(error.message),
    }
}

fn normalize_pairing_origin(value: &str) -> Result<String> {
    let value = value.trim();
    if value.starts_with("chrome-extension://") {
        return Ok(value.to_owned());
    }
    if value.len() == 32 && value.bytes().all(|byte| (b'a'..=b'p').contains(&byte)) {
        return Ok(format!("chrome-extension://{value}"));
    }
    Err(anyhow!(
        "pairing target must be an exact chrome-extension:// origin or a 32-character extension ID"
    ))
}

fn grant(project_root: &Path, action: &BrowserGrantCommand) -> Result<()> {
    let operation = match action {
        BrowserGrantCommand::Create(args) => {
            if !args.yes && !args.non_interactive {
                return Err(anyhow!(
                    "privileged grant requires --yes, or --non-interactive with an exact --acknowledge-capability and policy allowlist"
                ));
            }
            let (target, lease_token) = required_target(&args.target)?;
            let capability: BrowserPrivilegedCapability =
                serde_json::from_value(json!(args.capability))?;
            let acknowledged_capability = args
                .acknowledge_capability
                .as_ref()
                .map(|value| serde_json::from_value(json!(value)))
                .transpose()?;
            BrowserOperation::CreateBrowserCapabilityGrant {
                target,
                lease_token,
                capability,
                ttl_secs: args.ttl,
                interactive_confirmed: args.yes,
                non_interactive: args.non_interactive,
                acknowledged_capability,
            }
        }
        BrowserGrantCommand::List(args) => BrowserOperation::ListBrowserCapabilityGrants {
            extension_instance_id: args.session.clone(),
        },
        BrowserGrantCommand::Revoke(args) => BrowserOperation::RevokeBrowserCapabilityGrant {
            grant_id: args.grant_id.clone(),
        },
        BrowserGrantCommand::Expire => BrowserOperation::ExpireBrowserCapabilityGrants,
    };
    run_typed_operation(project_root, operation, Duration::from_secs(15))
}

fn privileged_audit(project_root: &Path, args: &BrowserAuditArgs) -> Result<()> {
    run_typed_operation(
        project_root,
        BrowserOperation::ListBrowserPrivilegedAudit { limit: args.limit },
        Duration::from_secs(15),
    )
}

fn read_project_privileged_input(
    project_root: &Path,
    path: &Path,
    max_bytes: u64,
) -> Result<String> {
    let root = project_root
        .canonicalize()
        .context("canonicalize project root")?;
    let candidate = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    let canonical = candidate
        .canonicalize()
        .context("privileged input file is unavailable")?;
    if !canonical.starts_with(&root) {
        return Err(anyhow!("privileged input file is outside the project root"));
    }
    if canonical.metadata()?.len() > max_bytes {
        return Err(anyhow!(
            "privileged input file exceeds the configured byte limit"
        ));
    }
    fs::read_to_string(canonical).context("read privileged input file")
}

fn privileged_javascript(project_root: &Path, args: &BrowserJavascriptArgs) -> Result<()> {
    let (target, lease_token) = required_target(&args.target)?;
    let (expression, source_kind) = if let Some(expression) = &args.expression {
        (expression.clone(), "inline".to_string())
    } else {
        (
            read_project_privileged_input(
                project_root,
                args.file.as_deref().context("--file is required")?,
                1_048_576,
            )?,
            "file".to_string(),
        )
    };
    run_typed_operation(
        project_root,
        BrowserOperation::ExecutePrivilegedJavascript {
            target,
            lease_token,
            capability_grant_token: args.grant_token.clone(),
            expression,
            source_kind,
            page_context_revision: args.page_revision.clone().map(PageContextRevision),
            timeout_ms: args.timeout_ms,
            max_result_bytes: args.max_result_bytes,
        },
        command_timeout_for_ms(args.timeout_ms),
    )
}

fn privileged_cdp(project_root: &Path, args: &BrowserCdpArgs) -> Result<()> {
    let (target, lease_token) = required_target(&args.target)?;
    let params_text = if let Some(value) = &args.params_json {
        Some(value.clone())
    } else if let Some(path) = &args.params_file {
        Some(read_project_privileged_input(project_root, path, 262_144)?)
    } else {
        None
    };
    let params = params_text
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .context("CDP params must be a JSON object")?
        .unwrap_or_else(|| json!({}));
    if !params.is_object() {
        return Err(anyhow!("CDP params must be a JSON object"));
    }
    run_typed_operation(
        project_root,
        BrowserOperation::ExecutePrivilegedCdp {
            target,
            lease_token,
            capability_grant_token: args.grant_token.clone(),
            method: args.method.clone(),
            params,
            page_context_revision: args.page_revision.clone().map(PageContextRevision),
            max_result_bytes: args.max_result_bytes,
        },
        Duration::from_secs(30),
    )
}

fn privileged_cookies(project_root: &Path, args: &BrowserCookiesArgs) -> Result<()> {
    let (target, lease_token) = required_target(&args.target)?;
    run_typed_operation(
        project_root,
        BrowserOperation::ListBrowserCookies {
            target,
            lease_token,
            capability_grant_token: args.grant_token.clone(),
            value_capability_grant_token: args.value_grant_token.clone(),
            include_values: args.include_values,
            max_entries: args.max_entries,
            max_result_bytes: args.max_result_bytes,
        },
        Duration::from_secs(30),
    )
}

fn privileged_content_setting(project_root: &Path, args: &BrowserContentSettingArgs) -> Result<()> {
    let (target, lease_token) = required_target(&args.target)?;
    run_typed_operation(
        project_root,
        BrowserOperation::AccessBrowserContentSetting {
            target,
            lease_token,
            capability_grant_token: args.grant_token.clone(),
            setting: args.setting.clone(),
            value: args.value.clone(),
        },
        Duration::from_secs(30),
    )
}

fn privileged_extensions(project_root: &Path, args: &BrowserExtensionsArgs) -> Result<()> {
    let (target, lease_token) = required_target(&args.target)?;
    run_typed_operation(
        project_root,
        BrowserOperation::ListBrowserExtensions {
            target,
            lease_token,
            capability_grant_token: args.grant_token.clone(),
            max_entries: args.max_entries,
        },
        Duration::from_secs(30),
    )
}

fn profile_label(project_root: &Path, action: &BrowserProfileLabelCommand) -> Result<()> {
    let operation = match action {
        BrowserProfileLabelCommand::Set(args) => BrowserOperation::SetBrowserProfileLabel {
            extension_instance_id: args.session.clone(),
            profile_label: args.label.clone(),
        },
        BrowserProfileLabelCommand::Clear(args) => BrowserOperation::ClearBrowserProfileLabel {
            extension_instance_id: args.session.clone(),
        },
    };
    run_typed_operation(project_root, operation, Duration::from_secs(15))
}

fn tab_operation(project_root: &Path, action: &BrowserTabCommand) -> Result<()> {
    let operation = match action {
        BrowserTabCommand::Open(args) => {
            let (target, lease_token) = required_target(&args.target)?;
            BrowserOperation::OpenBrowserTab {
                target,
                lease_token,
                url: args.url.clone(),
                active: args.active,
            }
        }
        BrowserTabCommand::Close(args) => {
            let (target, lease_token) = required_target(args)?;
            BrowserOperation::CloseBrowserTab {
                target,
                lease_token,
            }
        }
        BrowserTabCommand::Activate(args) => {
            let (target, lease_token) = required_target(&args.target)?;
            BrowserOperation::ActivateBrowserTab {
                target,
                lease_token,
                focus_window: args.focus_window,
            }
        }
        BrowserTabCommand::NewWindow(args) => {
            let (target, lease_token) = required_target(&args.target)?;
            BrowserOperation::CreateBrowserWindow {
                target,
                lease_token,
                url: args.url.clone(),
                focused: args.focused,
            }
        }
        BrowserTabCommand::Group(args) => {
            let (target, lease_token) = required_target(&args.target)?;
            BrowserOperation::GroupBrowserTabs {
                target,
                lease_token,
                tab_ids: args.tab_ids.clone(),
                title: args.title.clone(),
            }
        }
    };
    run_typed_operation(project_root, operation, Duration::from_secs(30))
}

fn ensure_cli_chrome_broker(project_root: &Path) -> Result<()> {
    if std::env::var("TESHI_BROWSER_BROKER_USE_EXISTING_ENDPOINT").as_deref() == Ok("1") {
        let endpoint = read_cdp_endpoint(project_root)?;
        if endpoint.mode != "chrome" {
            return Err(anyhow!(
                "test broker endpoint is not a Chrome broker endpoint"
            ));
        }
        return Ok(());
    }
    let endpoint = ensure_user_chrome_broker(project_root, &default_browser_service_script())
        .map_err(|error| match error.hint {
            Some(hint) => anyhow!("{} ({hint})", error.message),
            None => anyhow!(error.message),
        })?;
    write_chrome_broker_endpoint(project_root, &endpoint)
}

fn lease(project_root: &Path, action: &BrowserLeaseCommand) -> Result<()> {
    let operation = match action {
        BrowserLeaseCommand::Acquire(args) => BrowserOperation::AcquireBrowserLease {
            extension_instance_id: args.session.clone(),
            owner_label: args.owner.clone(),
            ttl_secs: args.ttl,
        },
        BrowserLeaseCommand::Renew(args) => BrowserOperation::RenewBrowserLease {
            extension_instance_id: args.session.clone(),
            lease_token: args.lease_token.clone(),
            ttl_secs: args.ttl,
        },
        BrowserLeaseCommand::Release(args) => BrowserOperation::ReleaseBrowserLease {
            extension_instance_id: args.session.clone(),
            lease_token: args.lease_token.clone(),
        },
    };
    run_typed_operation(project_root, operation, Duration::from_secs(15))
}

fn locator(project_root: &Path, args: &BrowserLocatorArgs) -> Result<()> {
    let operation = locator_operation(project_root, args)?;
    run_typed_operation(
        project_root,
        operation,
        Duration::from_millis(args.timeout_ms),
    )
}

pub(crate) fn locator_operation(
    project_root: &Path,
    args: &BrowserLocatorArgs,
) -> Result<BrowserOperation> {
    let (target, lease_token) = required_target(&args.target)?;
    let configured = if args.test_id_attributes.is_empty() {
        load_project_settings(project_root)?.playwright_test_id_attributes
    } else {
        args.test_id_attributes.clone()
    };
    Ok(BrowserOperation::ResolvePlaywrightLocator {
        target,
        lease_token,
        intent: LocatorIntent {
            purpose: args.purpose.clone(),
            text: args.text.clone(),
            role: args.role.clone(),
            element_ref: args.element_ref.clone(),
            gherkin_step: args.gherkin_step.clone(),
        },
        test_id_attributes: configured,
    })
}

fn locator_verify(project_root: &Path, args: &BrowserLocatorVerifyArgs) -> Result<()> {
    let (target, lease_token) = required_target(&args.target)?;
    let candidate: PlaywrightLocatorCandidate = serde_json::from_str(&args.candidate_json)
        .context("parse --candidate-json as a Playwright locator candidate")?;
    run_typed_operation(
        project_root,
        BrowserOperation::VerifyPlaywrightLocator {
            target,
            lease_token,
            candidate,
            page_context_revision: PageContextRevision(args.page_revision.clone()),
        },
        Duration::from_millis(args.timeout_ms),
    )
}

fn evidence(project_root: &Path, args: &BrowserEvidenceArgs) -> Result<()> {
    let (target, lease_token) = required_target(&args.target)?;
    run_typed_operation(
        project_root,
        BrowserOperation::CaptureBrowserEvidence {
            target,
            lease_token,
            page_context_revision: PageContextRevision(args.page_revision.clone()),
        },
        Duration::from_millis(args.timeout_ms),
    )
}

fn screenshot(project_root: &Path, args: &BrowserScreenshotArgs) -> Result<()> {
    let (target, lease_token) = required_target(&args.target)?;
    let format = match args.format.to_ascii_lowercase().as_str() {
        "png" => BrowserScreenshotFormat::Png,
        "jpg" | "jpeg" => BrowserScreenshotFormat::Jpeg,
        other => {
            return Err(anyhow!(
                "unsupported screenshot format {other}; use png or jpeg"
            ));
        }
    };
    if matches!(format, BrowserScreenshotFormat::Png) && args.quality.is_some() {
        return Err(anyhow!("--quality is supported only with --format jpeg"));
    }
    if args.quality.is_some_and(|quality| quality > 100) {
        return Err(anyhow!("--quality must be between 0 and 100"));
    }
    let candidate = args
        .candidate_json
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .context("parse --candidate-json")?;
    let element = BrowserElementInput {
        reference: args.reference.clone(),
        candidate,
        css: args.selector.clone(),
        snapshot_id: args.snapshot_id.clone(),
        page_context_revision: args.page_revision.clone().map(PageContextRevision),
    };
    let element =
        if element.reference.is_some() || element.candidate.is_some() || element.css.is_some() {
            element.validate().map_err(|message| anyhow!(message))?;
            if args.full_page {
                return Err(anyhow!(
                    "--full-page cannot be combined with an element target"
                ));
            }
            Some(Box::new(element))
        } else {
            None
        };
    run_typed_operation(
        project_root,
        BrowserOperation::CaptureBrowserScreenshot {
            target,
            lease_token,
            page_context_revision: args.page_revision.clone().map(PageContextRevision),
            format,
            quality: args.quality,
            full_page: args.full_page,
            element,
        },
        Duration::from_millis(args.timeout_ms),
    )
}

fn pdf(project_root: &Path, args: &BrowserPdfArgs) -> Result<()> {
    let (target, lease_token) = required_target(&args.target)?;
    if !(0.1..=2.0).contains(&args.scale) {
        return Err(anyhow!("--scale must be between 0.1 and 2.0"));
    }
    run_typed_operation(
        project_root,
        BrowserOperation::GenerateBrowserPdf {
            target,
            lease_token,
            page_context_revision: args.page_revision.clone().map(PageContextRevision),
            paper_format: args.paper.clone(),
            landscape: args.landscape,
            scale: args.scale,
            print_background: args.print_background,
        },
        Duration::from_millis(args.timeout_ms),
    )
}

fn artifact_cleanup(project_root: &Path, args: &BrowserArtifactCleanupArgs) -> Result<()> {
    run_typed_operation(
        project_root,
        BrowserOperation::CleanupBrowserArtifacts {
            paths: args
                .paths
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect(),
        },
        Duration::from_secs(15),
    )
}

fn console(project_root: &Path, action: &BrowserConsoleCommand) -> Result<()> {
    let operation = match action {
        BrowserConsoleCommand::Start(args) => console_start_operation(args)?,
        BrowserConsoleCommand::List(args) => console_list_operation(args)?,
        BrowserConsoleCommand::Clear(args) => {
            let (target, lease_token) = required_target(args)?;
            BrowserOperation::ClearBrowserConsoleCapture {
                target,
                lease_token,
            }
        }
        BrowserConsoleCommand::Stop(args) => {
            let (target, lease_token) = required_target(args)?;
            BrowserOperation::StopBrowserConsoleCapture {
                target,
                lease_token,
            }
        }
    };
    run_typed_operation(project_root, operation, Duration::from_secs(30))
}

fn console_start_operation(args: &BrowserConsoleStartArgs) -> Result<BrowserOperation> {
    let (target, lease_token) = required_target(&args.target)?;
    Ok(BrowserOperation::StartBrowserConsoleCapture {
        target,
        lease_token,
        levels: parse_console_levels(&args.level)?,
        max_age_ms: args.max_age_ms,
        max_entries: args.max_entries,
        max_bytes: args.max_bytes,
        sensitive_fields: args.sensitive_fields.clone(),
    })
}

fn console_list_operation(args: &BrowserConsoleListArgs) -> Result<BrowserOperation> {
    let (target, lease_token) = required_target(&args.target)?;
    Ok(BrowserOperation::ListBrowserConsoleEvents {
        target,
        lease_token,
        levels: if args.level.is_empty() {
            None
        } else {
            Some(parse_console_levels(&args.level)?)
        },
        max_age_ms: args.max_age_ms,
        max_entries: args.max_entries,
        max_bytes: args.max_bytes,
    })
}

fn parse_console_levels(values: &[String]) -> Result<Vec<BrowserConsoleLevel>> {
    values
        .iter()
        .map(|value| match value.to_ascii_lowercase().as_str() {
            "debug" => Ok(BrowserConsoleLevel::Debug),
            "log" => Ok(BrowserConsoleLevel::Log),
            "info" => Ok(BrowserConsoleLevel::Info),
            "warn" | "warning" => Ok(BrowserConsoleLevel::Warn),
            "error" => Ok(BrowserConsoleLevel::Error),
            other => Err(anyhow!(
                "unsupported console level {other}; use debug, log, info, warn, or error"
            )),
        })
        .collect()
}

fn network(project_root: &Path, action: &BrowserNetworkCommand) -> Result<()> {
    let operation = match action {
        BrowserNetworkCommand::Start(args) => {
            let operation = network_start_operation(args)?;
            let session = args
                .target
                .session
                .as_deref()
                .ok_or_else(|| anyhow!("--session is required for this browser operation"))?;
            ensure_filtered_network_capture_compatible(project_root, session)?;
            operation
        }
        BrowserNetworkCommand::List(args) => network_list_operation(args)?,
        BrowserNetworkCommand::Detail(args) => network_detail_operation(args)?,
        BrowserNetworkCommand::Clear(args) => {
            let (target, lease_token) = required_target(args)?;
            BrowserOperation::ClearBrowserNetworkCapture {
                target,
                lease_token,
            }
        }
        BrowserNetworkCommand::Stop(args) => {
            let (target, lease_token) = required_target(args)?;
            BrowserOperation::StopBrowserNetworkCapture {
                target,
                lease_token,
            }
        }
    };
    run_typed_operation(project_root, operation, Duration::from_secs(30))
}

fn network_start_operation(args: &BrowserNetworkStartArgs) -> Result<BrowserOperation> {
    let (target, lease_token) = required_target(&args.target)?;
    let allowed_hostnames = args
        .hosts
        .iter()
        .map(|hostname| super::normalize_exact_hostname(hostname))
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(anyhow::Error::msg)?;
    Ok(BrowserOperation::StartBrowserNetworkCapture {
        target,
        lease_token,
        allowed_hostnames,
        capture_request_bodies: args.request_body,
        max_request_body_bytes: args.max_request_body_bytes,
        max_age_ms: args.max_age_ms,
        max_entries: args.max_entries,
        max_bytes: args.max_bytes,
        max_body_bytes: args.max_body_bytes,
        sensitive_fields: args.sensitive_fields.clone(),
    })
}

fn ensure_filtered_network_capture_compatible(project_root: &Path, session: &str) -> Result<()> {
    let discovery = execute_typed_operation_value(
        project_root,
        BrowserOperation::ListBrowserSessions,
        Duration::from_secs(15),
    )?;
    if let Err(error) = validate_filtered_network_capture_capabilities(&discovery, session) {
        eprintln!("{}", serde_json::to_string_pretty(&error.to_wire_value())?);
        return Err(error.into());
    }
    Ok(())
}

fn validate_filtered_network_capture_capabilities(
    discovery: &serde_json::Value,
    session: &str,
) -> std::result::Result<(), BrowserAgentError> {
    let selected = discovery
        .get("sessions")
        .and_then(serde_json::Value::as_array)
        .and_then(|sessions| {
            sessions.iter().find(|candidate| {
                candidate
                    .pointer("/identity/extension_instance_id")
                    .and_then(serde_json::Value::as_str)
                    == Some(session)
            })
        })
        .ok_or_else(|| BrowserAgentError {
            code: BrowserAgentErrorCode::BrowserTargetNotFound,
            message: "selected browser session is absent from capability discovery".into(),
            recovery: BTreeMap::from([("extension_instance_id".into(), json!(session))]),
        })?;

    let required = [
        BrowserFeatureId::P1_FILTERED_NETWORK_CAPTURE,
        BrowserFeatureId::P1_NETWORK_BATCH_TRANSPORT,
    ];
    let features = selected
        .pointer("/capabilities/features")
        .and_then(serde_json::Value::as_array);
    let missing = required
        .iter()
        .filter(|required_feature| {
            !features.is_some_and(|items| {
                items.iter().any(|item| {
                    item.get("feature").and_then(serde_json::Value::as_str)
                        == Some(**required_feature)
                        && item.get("available").and_then(serde_json::Value::as_bool) == Some(true)
                })
            })
        })
        .copied()
        .collect::<Vec<_>>();
    if missing.is_empty() {
        return Ok(());
    }

    Err(BrowserAgentError {
        code: BrowserAgentErrorCode::BrowserCapabilityUnavailable,
        message: "selected browser session cannot safely start filtered network capture".into(),
        recovery: BTreeMap::from([
            ("extension_instance_id".into(), json!(session)),
            ("required_features".into(), json!(required)),
            ("missing_features".into(), json!(missing)),
        ]),
    })
}

fn network_list_operation(args: &BrowserNetworkListArgs) -> Result<BrowserOperation> {
    let (target, lease_token) = required_target(&args.target)?;
    Ok(BrowserOperation::ListBrowserNetworkRequests {
        target,
        lease_token,
        max_age_ms: args.max_age_ms,
        max_entries: args.max_entries,
        max_bytes: args.max_bytes,
    })
}

fn network_detail_operation(args: &BrowserNetworkDetailArgs) -> Result<BrowserOperation> {
    let (target, lease_token) = required_target(&args.target)?;
    Ok(BrowserOperation::GetBrowserNetworkRequestDetail {
        target,
        lease_token,
        network_request_id: args.network_request_id.clone(),
        include_body: args.include_body,
        max_body_bytes: args.max_body_bytes,
    })
}

fn run_typed_operation(
    project_root: &Path,
    operation: BrowserOperation,
    timeout: Duration,
) -> Result<()> {
    let payload = execute_typed_operation_value(project_root, operation, timeout)?;
    print_json_response(payload)
}

fn execute_typed_operation_value(
    project_root: &Path,
    operation: BrowserOperation,
    timeout: Duration,
) -> Result<serde_json::Value> {
    let endpoint = read_cdp_endpoint(project_root)?;
    let client = BrowserOperations::new(endpoint.ws_url, timeout)
        .with_caller_label("teshi-cli")
        .with_project_root(project_root.to_string_lossy());
    match client.execute(&operation) {
        Ok(response) => Ok(response.payload),
        Err(error) => Err(browser_agent_cli_error(error)?),
    }
}

/// Shared CLI error output for typed browser failures: attach entry-level
/// guidance, print the wire envelope, and convert the failure into the anyhow
/// error the command layer returns. Both the explicit and the implicit
/// compatibility paths report through this function, so an implicit
/// `BrowserCapabilityUnavailable` never loses `recovery.guidance` or the
/// broker/extension scope metadata.
fn browser_agent_cli_error(error: BrowserAgentError) -> Result<anyhow::Error> {
    let error = with_capability_guidance(error);
    eprintln!("{}", serde_json::to_string_pretty(&error.to_wire_value())?);
    Ok(error.into())
}

/// Adds entry-level recovery guidance to capability negotiation failures so an
/// operator gets an accurate suggestion instead of retrying a surface that
/// cannot serve the request. When the broker ships structured scope metadata
/// (`feature_unavailable` / `unavailable_from`), the guidance names the side
/// that is actually missing the feature: a broker-only gap is an entry-level
/// limitation, while an extension-only gap points at the selected Profile and
/// must not suggest replacing or restarting the broker. Older brokers without
/// that metadata fall back to wording that allows either origin and never
/// recommends stopping the broker. The machine-readable envelope, stable code,
/// original message, and existing recovery entries stay unchanged.
fn with_capability_guidance(mut error: BrowserAgentError) -> BrowserAgentError {
    if error.code != BrowserAgentErrorCode::BrowserCapabilityUnavailable
        || error.recovery.contains_key("guidance")
    {
        return error;
    }
    let feature = error
        .recovery
        .get("feature_unavailable")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let sources: Vec<&str> = error
        .recovery
        .get("unavailable_from")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let broker_missing = sources.contains(&"broker");
    let extension_missing = sources.contains(&"extension");
    let guidance = match (feature.as_deref(), broker_missing, extension_missing) {
        (Some(feature), true, false) => Some(broker_side_capability_guidance(feature)),
        (Some(feature), false, true) => Some(extension_side_capability_guidance(feature)),
        (Some(feature), true, true) => Some(format!(
            "{} {}",
            broker_side_capability_guidance(feature),
            extension_side_capability_guidance(feature)
        )),
        _ => legacy_capability_guidance(&error.message),
    };
    if let Some(guidance) = guidance {
        error.recovery.insert("guidance".into(), json!(guidance));
    }
    error
}

fn broker_side_capability_guidance(feature: &str) -> String {
    if feature.starts_with("p2.") {
        format!(
            "the running broker entry does not provide the P2 privileged feature {feature}, so \
             this operation cannot succeed with this broker generation; everyday P0/P1 testing \
             (navigate, snapshot, DOM/pointer actions, assertions, screenshots, console, network) \
             needs only the profile lease and no grant"
        )
    } else if feature == "p0.control" {
        "the running broker generation provides transport only; stop that broker process and \
         rerun `teshi browser sessions` so a full P0/P1 broker generation starts"
            .to_owned()
    } else {
        format!(
            "the running broker entry does not provide {feature}; check the broker generation \
             serving this endpoint"
        )
    }
}

fn extension_side_capability_guidance(feature: &str) -> String {
    if feature == "p0.control" {
        "the extension in the selected browser Profile does not declare p0.control; restarting \
         or replacing the broker cannot fix this and may interrupt other Profiles — reconnect or \
         update the teshi-bridge extension in the selected Profile"
            .to_owned()
    } else {
        format!(
            "the extension in the selected browser Profile does not declare {feature}; \
             restarting or replacing the broker does not change this — check that the selected \
             Profile runs the current teshi-bridge and has approved the optional permissions this \
             capability requires"
        )
    }
}

/// Guidance for brokers that predate structured scope metadata: the same
/// message can be emitted when either the broker generation or the extension
/// in the selected Profile is missing the feature, so the wording must allow
/// both origins and must not recommend stopping the broker.
fn legacy_capability_guidance(message: &str) -> Option<String> {
    if message.contains("transport only") || message.contains("p0.control") {
        return Some(
            "the running broker generation or the extension in the selected browser Profile is \
             not providing p0.control; check both the broker generation serving this endpoint and \
             the teshi-bridge extension in the selected Profile before changing anything"
                .to_owned(),
        );
    }
    if message.contains("p2.") {
        let feature = message
            .split_once("required browser feature is unavailable: ")
            .map(|(_, feature)| feature.trim())
            .filter(|feature| !feature.is_empty())
            .unwrap_or("the requested P2 privileged feature");
        return Some(format!(
            "the running broker generation or the extension in the selected browser Profile does \
             not provide {feature}; confirm that the broker serving this endpoint advertises it \
             and that the teshi-bridge in the selected Profile declares it before retrying — \
             everyday P0/P1 testing needs only the profile lease and no grant"
        ));
    }
    None
}

/// Execute one legacy compatibility command through the typed Rust broker when
/// the endpoint belongs to that broker. The implicit target remains deliberately
/// strict: it is allowed only when exactly one ready session exists, and the
/// lease is always released before returning to the caller.
fn execute_implicit_rust_browser_operation(
    project_root: &Path,
    timeout: Duration,
    build: impl FnOnce(BrowserTarget, String) -> BrowserOperation,
) -> Result<serde_json::Value> {
    let endpoint = read_cdp_endpoint(project_root)?;
    if endpoint.bridge != "rust" {
        return Err(anyhow!(
            "implicit typed browser targeting requires the Rust broker endpoint"
        ));
    }
    let client = BrowserOperations::new(endpoint.ws_url, timeout)
        .with_caller_label("teshi-cli")
        .with_project_root(project_root.to_string_lossy());
    let sessions = client
        .execute(&BrowserOperation::ListBrowserSessions)?
        .payload;
    let records = sessions
        .get("sessions")
        .and_then(serde_json::Value::as_array)
        .context("browser session discovery returned no sessions array")?;
    let ready: Vec<_> = records
        .iter()
        .filter(|record| record.get("health").and_then(serde_json::Value::as_str) == Some("ready"))
        .collect();
    if ready.len() != 1 {
        anyhow::bail!(
            "implicit browser targeting requires exactly one ready Profile; found {}",
            ready.len()
        );
    }
    let record = ready[0];
    let extension_instance_id = record
        .pointer("/identity/extension_instance_id")
        .and_then(serde_json::Value::as_str)
        .context("browser session missing extension identity")?
        .to_owned();
    let (window_id, tab_id) = record
        .get("windows")
        .and_then(serde_json::Value::as_array)
        .and_then(|windows| {
            windows.iter().find_map(|window| {
                let window_id = window.get("id")?.as_i64()?;
                window
                    .get("tabs")?
                    .as_array()?
                    .iter()
                    .find(|tab| {
                        tab.get("active").and_then(serde_json::Value::as_bool) == Some(true)
                    })
                    .and_then(|tab| Some((window_id, tab.get("id")?.as_i64()?)))
            })
        })
        .context("ready browser session has no active tab")?;
    let target = BrowserTarget {
        extension_instance_id: extension_instance_id.clone(),
        window_id,
        tab_id,
    };
    let lease = client.execute(&BrowserOperation::AcquireBrowserLease {
        extension_instance_id: extension_instance_id.clone(),
        owner_label: "teshi-cli-implicit".into(),
        ttl_secs: 30,
    })?;
    let lease_token = lease
        .payload
        .get("lease_token")
        .and_then(serde_json::Value::as_str)
        .or_else(|| {
            lease
                .payload
                .pointer("/lease/lease_token")
                .and_then(serde_json::Value::as_str)
        })
        .context("browser lease response missing token")?
        .to_owned();
    let result = client.execute(&build(target, lease_token.clone()));
    let release = client.execute(&BrowserOperation::ReleaseBrowserLease {
        extension_instance_id,
        lease_token,
    });
    implicit_operation_payload(result, release)
}

/// Finish one implicit compatibility operation after its lease has already
/// been released. The main operation keeps its error priority and is reported
/// through the shared CLI error output, so implicit `snapshot`/`navigate`
/// capability failures carry the same guidance and broker/extension scope as
/// explicit operations; a lease-release failure only surfaces when the
/// operation itself succeeded.
fn implicit_operation_payload(
    result: Result<BrowserOperationResponse, BrowserAgentError>,
    release: Result<BrowserOperationResponse, BrowserAgentError>,
) -> Result<serde_json::Value> {
    match result {
        Ok(response) => release.map(|_| response.payload).map_err(Into::into),
        Err(error) => Err(browser_agent_cli_error(error)?),
    }
}

fn doctor(project_root: &Path) -> Result<()> {
    let report = doctor_endpoint(project_root)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    if !report.ok {
        std::process::exit(1);
    }
    Ok(())
}

fn reconnect(project_root: &Path, args: &BrowserReconnectArgs) -> Result<()> {
    let before = read_cdp_endpoint(project_root).ok();
    let endpoint = if before
        .as_ref()
        .is_some_and(|endpoint| endpoint.mode == "chrome")
    {
        reconnect_chrome_broker(project_root)?
    } else {
        reconnect_embedded(project_root, args.navigate.as_deref(), args.wait_secs)?
    };
    let report = doctor_endpoint(project_root)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "ok": report.ok,
            "ws_url": endpoint.ws_url,
            "mode": endpoint.mode,
            "page_url": endpoint.page_url,
            "doctor": report
        }))?
    );
    if !report.ok {
        std::process::exit(1);
    }
    Ok(())
}

fn verify(project_root: &Path, args: &BrowserVerifyArgs) -> Result<()> {
    let timeout = command_timeout_for_ms(args.timeout_ms);
    let highlight_command = apply_targeting(
        json!({
            "cmd": "highlight_selector",
            "request_id": "browser-verify-highlight",
            "selector": args.selector
        }),
        &args.target,
    )?;
    let highlight = send_browser_command(
        project_root,
        highlight_command,
        Duration::from_secs(20),
        false,
    )?;
    let highlight_ok = highlight.get("ok").and_then(|v| v.as_bool()) == Some(true);
    let response = if args.action == "open_project" {
        open_project_via_sidecar(
            project_root,
            args.value_arg.as_deref().unwrap_or(&args.selector),
            timeout,
            "browser-verify-open-project",
            Some(&args.target),
        )?
    } else if args.action == "navigate" {
        let url = args
            .value_arg
            .as_deref()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or(&args.selector);
        if args.target.session.is_some() {
            let (target, lease_token) = required_target(&args.target)?;
            execute_typed_operation_value(
                project_root,
                BrowserOperation::NavigateBrowser {
                    target,
                    lease_token,
                    url: url.to_string(),
                    timeout_ms: args.timeout_ms,
                    wait: Some(BrowserWaitCondition::LoadComplete),
                    monitor: false,
                },
                timeout,
            )?
        } else {
            navigate_to_url(
                project_root,
                url,
                args.timeout_ms,
                timeout,
                "browser-verify-navigate",
                false,
                Some(&args.target),
            )?
        }
    } else if args.target.session.is_some() {
        let (target, lease_token) = required_target(&args.target)?;
        let action: BrowserAction = serde_json::from_value(json!(args.action))?;
        execute_typed_operation_value(
            project_root,
            BrowserOperation::ExecuteBrowserAction {
                target,
                lease_token,
                action,
                element: BrowserElementInput {
                    css: Some(args.selector.clone()),
                    ..Default::default()
                },
                value: args.value_arg.clone(),
                files: vec![],
                wait: None,
                timeout_ms: args.timeout_ms,
                focus: false,
                monitor: false,
            },
            timeout,
        )?
    } else {
        execute_locator(
            project_root,
            ExecuteLocatorParams {
                selector: &args.selector,
                action: &args.action,
                value: args.value_arg.as_deref(),
                timeout_ms: args.timeout_ms,
                request_id: "browser-verify-execute",
                health_check: false,
                target: Some(&args.target),
            },
            timeout,
        )?
    };
    let execute_ok = response.get("ok").and_then(|v| v.as_bool()) == Some(true);
    let ok = highlight_ok && execute_ok;
    let record = LocatorVerifyRecord {
        ts_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or_default(),
        step_line: args.step_line,
        selector: args.selector.clone(),
        action: args.action.clone(),
        value_arg: args.value_arg.clone(),
        ok,
    };
    if ok {
        append_locator_verify(project_root, &record)?;
    }
    let mut output = verify_record_json(project_root, &record);
    if let Some(obj) = output.as_object_mut() {
        obj.insert("highlight_ok".into(), json!(highlight_ok));
        obj.insert("execute_ok".into(), json!(execute_ok));
        obj.insert("response".into(), response);
    }
    println!("{}", serde_json::to_string_pretty(&output)?);
    if !ok {
        std::process::exit(1);
    }
    Ok(())
}

fn navigate(project_root: &Path, args: &BrowserNavigateArgs) -> Result<()> {
    if args.target.session.is_some() {
        let (target, lease_token) = required_target(&args.target)?;
        return run_typed_operation(
            project_root,
            BrowserOperation::NavigateBrowser {
                target,
                lease_token,
                url: args.url.clone(),
                timeout_ms: args.timeout_ms,
                wait: Some(BrowserWaitCondition::LoadComplete),
                monitor: args.monitor,
            },
            command_timeout_for_ms(args.timeout_ms),
        );
    }
    let timeout = command_timeout_for_ms(args.timeout_ms);
    if read_cdp_endpoint(project_root)
        .ok()
        .is_some_and(|endpoint| endpoint.bridge == "rust")
    {
        let response = execute_implicit_rust_browser_operation(
            project_root,
            timeout,
            |target, lease_token| BrowserOperation::NavigateBrowser {
                target,
                lease_token,
                url: args.url.clone(),
                timeout_ms: args.timeout_ms,
                wait: Some(BrowserWaitCondition::LoadComplete),
                monitor: args.monitor,
            },
        )?;
        return print_json_response(response);
    }
    let response = navigate_to_url(
        project_root,
        &args.url,
        args.timeout_ms,
        timeout,
        "browser-navigate",
        true,
        Some(&args.target),
    )?;
    ensure_ok(&response)?;
    print_json_response(response)
}

fn scan(project_root: &Path, args: &super::BrowserScanArgs) -> Result<()> {
    let timeout = Duration::from_millis(args.timeout_ms);
    let operation = |target, lease_token| BrowserOperation::GetPageText {
        target,
        lease_token,
        selector: args.selector.clone(),
        offset: args.offset,
        limit: args.limit,
    };
    if args.target.session.is_some() {
        let (target, lease_token) = required_target(&args.target)?;
        return run_typed_operation(project_root, operation(target, lease_token), timeout);
    }
    if read_cdp_endpoint(project_root)
        .ok()
        .is_some_and(|endpoint| endpoint.bridge == "rust")
    {
        let response = execute_implicit_rust_browser_operation(project_root, timeout, operation)?;
        return print_json_response(response);
    }
    let response = send_browser_command(
        project_root,
        json!({"cmd": "get_page_text", "request_id": "browser-scan",
            "selector": args.selector, "offset": args.offset, "limit": args.limit}),
        timeout,
        true,
    )?;
    ensure_ok(&response)?;
    print_json_response(response)
}

fn snapshot(project_root: &Path, args: &BrowserSnapshotArgs) -> Result<()> {
    let timeout = Duration::from_millis(args.timeout_ms);
    if args.target.session.is_some() {
        let (target, lease_token) = required_target(&args.target)?;
        return run_typed_operation(
            project_root,
            BrowserOperation::GetPageSnapshot {
                target,
                lease_token,
            },
            timeout,
        );
    }
    if read_cdp_endpoint(project_root)
        .ok()
        .is_some_and(|endpoint| endpoint.bridge == "rust")
    {
        let response = execute_implicit_rust_browser_operation(
            project_root,
            timeout,
            |target, lease_token| BrowserOperation::GetPageSnapshot {
                target,
                lease_token,
            },
        )?;
        return print_json_response(response);
    }
    let response = send_browser_command(
        project_root,
        json!({ "cmd": "get_page_snapshot", "request_id": "browser-snapshot" }),
        timeout,
        true,
    )?;
    print_json_response(response)
}

fn highlight(project_root: &Path, args: &BrowserSelectorArgs) -> Result<()> {
    let command = apply_targeting(
        json!({
            "cmd": "highlight_selector",
            "request_id": "browser-highlight",
            "selector": args.selector
        }),
        &args.target,
    )?;
    let response = send_browser_command(project_root, command, Duration::from_secs(20), false)?;
    print_json_response(response)
}

fn clear_highlight(project_root: &Path, target: &BrowserTargetArgs) -> Result<()> {
    let command = apply_targeting(
        json!({ "cmd": "clear_highlight", "request_id": "browser-clear-highlight" }),
        target,
    )?;
    let response = send_browser_command(project_root, command, Duration::from_secs(10), false)?;
    print_json_response(response)
}

fn execute(project_root: &Path, args: &BrowserExecuteArgs) -> Result<()> {
    let (target, lease_token) = required_target(&args.target)?;
    let action: BrowserAction = serde_json::from_value(json!(args.action)).with_context(|| {
        format!(
            "invalid --action {}; expected click, pointer_click, fill, type, select, press_key, assert_visible, assert_not_exists, assert_text, navigate, or upload",
            args.action
        )
    })?;
    let candidate = args
        .candidate_json
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .context("parse --candidate-json")?;
    let element = BrowserElementInput {
        reference: args.reference.clone(),
        candidate,
        css: args.selector.clone(),
        snapshot_id: args.snapshot_id.clone(),
        page_context_revision: args.page_revision.clone().map(PageContextRevision),
    };
    element.validate().map_err(|message| anyhow!(message))?;
    let wait = browser_wait_condition(args, &element)?;
    run_typed_operation(
        project_root,
        BrowserOperation::ExecuteBrowserAction {
            target,
            lease_token,
            action,
            element,
            value: args.value_arg.clone(),
            files: args
                .files
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect(),
            wait: wait.map(Box::new),
            timeout_ms: args.timeout_ms,
            focus: args.focus,
            monitor: args.monitor,
        },
        command_timeout_for_ms(args.timeout_ms),
    )
}

fn browser_wait_condition(
    args: &BrowserExecuteArgs,
    element: &BrowserElementInput,
) -> Result<Option<BrowserWaitCondition>> {
    let mut waits = Vec::new();
    if let Some(pattern) = &args.wait_url {
        waits.push(BrowserWaitCondition::Url {
            pattern: pattern.clone(),
        });
    }
    if let Some(text) = &args.wait_text {
        waits.push(BrowserWaitCondition::VisibleText { text: text.clone() });
    }
    if let Some(state) = &args.wait_state {
        let state = serde_json::from_value(json!(state)).with_context(|| {
            format!("invalid --wait-state {state}; expected visible, hidden, enabled, or disabled")
        })?;
        waits.push(BrowserWaitCondition::ElementState {
            element: Box::new(element.clone()),
            state,
        });
    }
    if args.wait_revision_change {
        let from = args
            .page_revision
            .clone()
            .ok_or_else(|| anyhow!("--wait-revision-change requires --page-revision"))?;
        waits.push(BrowserWaitCondition::PageRevisionChange {
            from: PageContextRevision(from),
        });
    }
    if args.wait_load {
        waits.push(BrowserWaitCondition::LoadComplete);
    }
    if waits.len() > 1 {
        anyhow::bail!("choose only one typed --wait-* condition");
    }
    Ok(waits.pop())
}

fn enhance(project_root: &Path, args: &BrowserSelectorArgs) -> Result<()> {
    let timeout = command_timeout_for_ms(10_000);
    let command = apply_targeting(
        json!({
            "cmd": "enhance_locator",
            "request_id": "browser-enhance",
            "selector": args.selector,
        }),
        &args.target,
    )?;
    let response = send_browser_command(project_root, command, timeout, true)?;
    let ok = response
        .get("ok")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if !ok {
        let error = response
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown");
        anyhow::bail!("enhance failed: {error}");
    }
    print_json_response(response)
}

fn heal_execute(project_root: &Path, args: &BrowserExecuteArgs) -> Result<()> {
    if args.target.session.is_some() {
        return execute(project_root, args);
    }
    let selector = args
        .selector
        .as_deref()
        .ok_or_else(|| anyhow!("heal-execute currently requires --selector"))?;
    let timeout = command_timeout_for_ms(args.timeout_ms + 15_000);
    let command = apply_targeting(
        json!({
            "cmd": "heal_execute_locator",
            "request_id": "browser-heal-execute",
            "selector": selector,
            "action": args.action,
            "value": args.value_arg,
            "timeout_ms": args.timeout_ms,
        }),
        &args.target,
    )?;
    let response = send_browser_command(project_root, command, timeout, true)?;
    let ok = response
        .get("ok")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if !ok {
        let error = response
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown");
        anyhow::bail!("heal_execute failed: {error}");
    }
    if response
        .get("healed")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        eprintln!(
            "  healed: original={} → {}",
            response
                .get("original_selector")
                .and_then(|v| v.as_str())
                .unwrap_or("?"),
            response
                .get("selector")
                .and_then(|v| v.as_str())
                .unwrap_or("?"),
        );
    }
    print_json_response(response)
}

fn replay(project_root: &Path, args: &BrowserReplayArgs) -> Result<()> {
    let Some(case_id) = args.emit_runner_protocol.as_deref() else {
        return replay_steps(project_root, args, None);
    };
    let emitter = super::replay_protocol::CaseEmitter::new(case_id);
    // An unreachable browser is classified before any step runs, so it is
    // reported as blocked rather than as a failing assertion.
    match doctor_endpoint(project_root) {
        Err(error) => {
            emitter.blocked(
                super::replay_protocol::TARGET_UNCONFIGURED,
                &format!("no browser endpoint for this project: {error:#}"),
            );
            return Ok(());
        }
        Ok(report) if !report.ok => {
            let reason = report
                .error
                .unwrap_or_else(|| format!("browser target unreachable at {}", report.ws_url));
            emitter.blocked(super::replay_protocol::TARGET_UNAVAILABLE, &reason);
            return Ok(());
        }
        Ok(_) => {}
    }
    let result = replay_steps(project_root, args, Some(&emitter));
    emitter.finish(&result);
    Ok(())
}

fn replay_steps(
    project_root: &Path,
    args: &BrowserReplayArgs,
    emitter: Option<&super::replay_protocol::CaseEmitter>,
) -> Result<()> {
    let protocol = emitter.is_some();
    let feature = match args.feature.as_deref() {
        Some(feature) => feature.replace('\\', "/"),
        None => {
            read_active_step(project_root)
                .context("read .teshi/active-step.json for default feature")?
                .feature_relative_path
        }
    };
    preflight_feature(project_root, &feature)?;
    let plan = super::replay_plan::build_selected(
        project_root,
        &feature,
        args.until_line,
        args.scenario.as_deref(),
    )?;
    if let Some(gap) = plan
        .gaps
        .iter()
        .find(|gap| gap["status"] == "unbound" && gap["step_line"].is_number())
    {
        anyhow::bail!(
            "unbound replay step at line {}: {}",
            gap["step_line"],
            gap["reason"]
        );
    }
    anyhow::ensure!(
        plan.gaps.is_empty(),
        "replay coverage incomplete: {}",
        json!(plan.gaps)
    );
    let steps = &plan.steps;
    anyhow::ensure!(
        !steps.is_empty(),
        "no confirmed bindings found for {feature}"
    );

    let capture_replay_screenshots = replay_screenshots_supported(project_root, args)?;
    if !args.dry_run && !capture_replay_screenshots {
        super::replay_protocol::progress(
            protocol,
            &serde_json::to_string(&json!({
                "event": "replay_screenshots_skipped",
                "reason": "broker_capability_unavailable",
                "required_feature": "p1.observability_artifacts",
                "message": "Capture unavailable; replay will retain test results but cannot pass evidence acceptance"
            }))?,
        );
    }

    let mut screenshot_entries: Vec<ReplayScreenshotEntry> = Vec::new();
    let mut evidence = if args.dry_run || args.evidence_dir.is_some() {
        None
    } else {
        Some(super::replay_screenshots::create_cli_replay(
            project_root,
            &feature,
            args.scenario.as_deref(),
        )?)
    };
    if let Some(run) = evidence.as_mut() {
        for planned in steps {
            let step = &planned.binding;
            run.record(json!({"type":"planned_step","case_id":planned.case_id, "step_id":planned.step_id,
                "feature":feature,"scenario":planned.scenario,"step_line":step.step_line,"screenshot_required":true,"source":"web_page"}))?;
        }
    }
    let screenshot_dir = args
        .evidence_dir
        .clone()
        .or_else(|| evidence.as_ref().map(|run| run.directory().to_path_buf()))
        .unwrap_or_else(|| project_root.join(".teshi/logs/replay-screenshots"));
    let _ = fs::create_dir_all(&screenshot_dir);

    let non_interactive = args.non_interactive || args.yes;
    for (idx, planned) in steps.iter().enumerate() {
        let step = &planned.binding;
        super::replay_protocol::progress(
            protocol,
            &serde_json::to_string_pretty(&json!({
                "index": idx + 1,
                "total": steps.len(),
                "step_line": step.step_line,
                "step": format!("{} {}", step.step_keyword, step.step_text),
                "action": step.primary.action,
                "target": step.primary.value,
                "value_arg": step.primary.value_arg
            }))?,
        );
        if args.dry_run {
            continue;
        }
        if let Some(emitter) = emitter {
            emitter.start_step(
                step.step_line,
                &format!("{} {}", step.step_keyword, step.step_text),
            );
        }
        if !non_interactive {
            prompt_continue(step)?;
        }
        let closing = step.primary.capture_before
            || teshi_engine::replay_evidence::capture_before_action(&step.primary.action);
        let capture_frame = || {
            capture_replay_step_screenshot(
                project_root,
                &feature,
                step.step_line,
                &step.step_keyword,
                &step.step_text,
                &screenshot_dir,
                &args.target,
            )
        };
        let before_capture = (closing && capture_replay_screenshots).then(capture_frame);
        let mut capture_error = None;
        let response = (|| -> Result<serde_json::Value> {
            Ok(
                if step.primary.action == "navigate" && args.target.session.is_some() {
                    let (target, lease_token) = required_target(&args.target)?;
                    let url = step
                        .primary
                        .value_arg
                        .as_deref()
                        .filter(|value| !value.trim().is_empty())
                        .unwrap_or(&step.primary.value);
                    execute_typed_operation_value(
                        project_root,
                        BrowserOperation::NavigateBrowser {
                            target,
                            lease_token,
                            url: url.to_string(),
                            timeout_ms: 15_000,
                            wait: Some(BrowserWaitCondition::LoadComplete),
                            monitor: false,
                        },
                        command_timeout_for_ms(15_000),
                    )?
                } else if step.primary.action == "navigate" {
                    let url = step
                        .primary
                        .value_arg
                        .as_deref()
                        .filter(|value| !value.trim().is_empty())
                        .unwrap_or(&step.primary.value);
                    let timeout_ms = 15_000;
                    navigate_to_url(
                        project_root,
                        url,
                        timeout_ms,
                        command_timeout_for_ms(timeout_ms),
                        &format!("browser-replay-{}", idx + 1),
                        true,
                        Some(&args.target),
                    )?
                } else if step.primary.action == "open_project" {
                    let path = step
                        .primary
                        .value_arg
                        .as_deref()
                        .filter(|value| !value.trim().is_empty())
                        .unwrap_or(&step.primary.value);
                    let timeout_ms = 15_000;
                    open_project_via_sidecar(
                        project_root,
                        path,
                        command_timeout_for_ms(timeout_ms),
                        &format!("browser-replay-{}", idx + 1),
                        Some(&args.target),
                    )?
                } else if args.target.session.is_some() {
                    let (target, lease_token) = required_target(&args.target)?;
                    let action: BrowserAction = serde_json::from_value(json!(step.primary.action))
                        .with_context(|| {
                            format!("unsupported binding action {}", step.primary.action)
                        })?;
                    let candidate = step
                        .primary
                        .structured_candidate
                        .clone()
                        .map(serde_json::from_value)
                        .transpose()
                        .context("binding structured_candidate is invalid")?;
                    let page_context_revision = match step.primary.page_context_revision.clone() {
                        Some(revision) => Some(PageContextRevision(revision)),
                        None => Some(current_page_context_revision(
                            project_root,
                            &target,
                            &lease_token,
                        )?),
                    };
                    let element = BrowserElementInput {
                        reference: step.primary.element_reference.clone(),
                        candidate,
                        css: (step.primary.element_reference.is_none()
                            && step.primary.structured_candidate.is_none())
                        .then(|| step.primary.value.clone()),
                        snapshot_id: None,
                        page_context_revision,
                    };
                    execute_typed_operation_value(
                        project_root,
                        BrowserOperation::ExecuteBrowserAction {
                            target,
                            lease_token,
                            action,
                            element,
                            value: step.primary.value_arg.clone(),
                            files: vec![],
                            wait: None,
                            // Feature pages may finish their WASM/UI update after
                            // navigation reports load-complete. Keep replay bounded,
                            // without relying on stage-5 screenshots as a delay.
                            timeout_ms: 15_000,
                            focus: false,
                            monitor: false,
                        },
                        command_timeout_for_ms(15_000),
                    )?
                } else {
                    let timeout_ms = 5_000;
                    execute_locator(
                        project_root,
                        ExecuteLocatorParams {
                            selector: &step.primary.value,
                            action: &step.primary.action,
                            value: step.primary.value_arg.as_deref(),
                            timeout_ms,
                            request_id: &format!("browser-replay-{}", idx + 1),
                            health_check: true,
                            target: Some(&args.target),
                        },
                        command_timeout_for_ms(timeout_ms),
                    )?
                },
            )
        })()
        .unwrap_or_else(|error| json!({"ok":false,"error":error.to_string()}));
        // Capture screenshot after each step (before ensure_ok so we capture even on failure).
        if !args.dry_run && capture_replay_screenshots {
            match before_capture.unwrap_or_else(capture_frame) {
                Ok(entry) => {
                    super::replay_protocol::progress(
                        protocol,
                        &serde_json::to_string(&json!({
                            "event": "replay_screenshot",
                            "step_line": entry.step_line,
                            "screenshot_file": entry.screenshot_file,
                            "screenshots_dir": screenshot_dir.to_string_lossy(),
                        }))?,
                    );
                    screenshot_entries.push(entry);
                }
                Err(e) => {
                    eprintln!(
                        "warning: screenshot capture failed at L{}: {e}",
                        step.step_line
                    );
                    capture_error = Some(e.to_string());
                }
            }
        }
        // When the TUI owns the evidence run, screenshot events must carry the
        // protocol case id (`f0:s0`), not the local plan id (`scenario:N:R`).
        let protocol_case = emitter
            .map(|emitter| emitter.case_id().to_string())
            .unwrap_or_else(|| planned.case_id.clone());
        let protocol_step = emitter
            .map(|emitter| emitter.step_id(step.step_line))
            .unwrap_or_else(|| planned.step_id.clone());
        let replay_step = super::replay_screenshots::CliReplayStep {
            feature: &feature,
            identity: Some((&protocol_case, &protocol_step, &planned.scenario)),
            source: (step.step_line, &step.step_keyword, &step.step_text),
            passed: ensure_ok(&response).is_ok(),
            response: Some(&response),
            capture_supported: capture_replay_screenshots,
            capture_error: capture_error.as_deref(),
            before_close: closing,
        };
        let entry = screenshot_entries
            .last()
            .filter(|entry| entry.step_line == step.step_line);
        if let Some(run) = evidence.as_mut() {
            super::replay_screenshots::record_cli_step(run, project_root, replay_step, entry)?;
        } else if protocol {
            // The owning TUI process records this event in its shared run.
            println!(
                "{}",
                super::replay_screenshots::cli_step_event(project_root, replay_step, entry)
            );
        }
        if let Some(emitter) = emitter {
            let outcome = ensure_ok(&response);
            let message = outcome.as_ref().err().map(ToString::to_string);
            emitter.end_step(step.step_line, outcome.is_ok(), message.as_deref());
        }
        ensure_ok(&response).with_context(|| {
            format!(
                "replay failed at line {}: {} {}",
                step.step_line, step.step_keyword, step.step_text
            )
        })?;
    }

    if let Some(run) = evidence.as_mut() {
        run.record(json!({"type":"end_run", "failed":0, "status":if plan.omitted>0 {"partial"} else {"passed"}}))?;
    }

    if !args.dry_run && !screenshot_entries.is_empty() {
        let mut index = load_or_create_index(&screenshot_dir, &feature);
        index.steps = screenshot_entries;
        index.completed_at = Some(iso_now());
        index.status = evidence
            .as_ref()
            .map(|run| run.snapshot().status.clone())
            .unwrap_or_else(|| "unknown".into());
        if let Err(e) = save_index(&screenshot_dir, &index) {
            eprintln!("warning: failed to write screenshot index: {e}");
        }
    }

    if !args.dry_run {
        super::replay_protocol::progress(
            protocol,
            &serde_json::to_string(&json!({
                "event": "replay_complete", "steps_replayed": steps.len(),
                "status":evidence.as_ref().map(|run|&run.snapshot().status),
                "test_status":evidence.as_ref().map(|run|&run.snapshot().test_status),
                "evidence":evidence.as_ref().map(|run|&run.snapshot().evidence),
                "scenario": args.scenario,
                "screenshots_dir": screenshot_dir.to_string_lossy(),
            }))?,
        );
    }

    if let Some(run) = evidence.as_ref() {
        run.ensure_accepted()?;
    }

    Ok(())
}

fn replay_screenshots_supported(project_root: &Path, args: &BrowserReplayArgs) -> Result<bool> {
    if args.dry_run || args.target.session.is_none() {
        return Ok(true);
    }
    let endpoint = read_cdp_endpoint(project_root)?;
    let rust_transport = endpoint.mode == "chrome"
        && endpoint.bridge == "rust"
        && endpoint
            .broker_features
            .iter()
            .any(|feature| feature == "transport.v1");
    if !rust_transport {
        return Ok(true);
    }
    Ok(endpoint
        .broker_features
        .iter()
        .any(|feature| feature == "p1.observability_artifacts"))
}

/// Starts the embedded Playwright sidecar and blocks until interrupted (for CI/scripts).
fn serve_embedded(args: &BrowserServeEmbeddedArgs) -> Result<()> {
    let rt = tokio::runtime::Runtime::new().context("create tokio runtime")?;
    rt.block_on(serve_embedded_async(args))
}

async fn serve_embedded_async(args: &BrowserServeEmbeddedArgs) -> Result<()> {
    let project_root = match &args.project {
        Some(path) => path.clone(),
        None => std::env::current_dir().context("resolve current directory")?,
    };
    let project_root = project_root
        .canonicalize()
        .with_context(|| format!("canonicalize project {}", project_root.display()))?;

    let dev_browser_script = resolve_embedded_browser_service_script(&project_root);
    // Headless CI: use repo browser_service.py and disable JPEG preview.
    // SAFETY: set before constructing runtime / spawning the Python sidecar child.
    unsafe {
        std::env::set_var("TESHI_BROWSER_SERVICE", &dev_browser_script);
    }

    let runtime = TeshiEngine::new(
        RuntimeConfig {
            browser_service_script: dev_browser_script,
            winapp_service_script: default_winapp_service_script(),
            embedded_no_preview_stream: false,
            requirements_root: None,
        },
        None,
    );

    open_project(runtime.clone(), project_root.to_string_lossy().to_string())
        .await
        .map_err(|e| anyhow!("open project: {e}"))?;

    let start = start_browser_sidecar(runtime.clone(), BrowserMode::Embedded)
        .await
        .map_err(browser_error)?;

    eprintln!("embedded sidecar ws_url={}", start.ws_url);
    eprintln!("cdp endpoint={}", start.cdp_endpoint_path);

    // Ensure cdp-endpoint.json is written from the Rust side with the actual ws_url,
    // so subsequent commands (e.g. navigate) don't race with the Python sidecar's write.
    if let Err(e) =
        write_cdp_endpoint_from_rust(&project_root, &start.ws_url, &start.mode, "about:blank")
    {
        eprintln!("warning: failed to write cdp-endpoint.json: {e}");
    }

    if let Some(url) = args.navigate.as_deref() {
        let timeout_ms = 15_000;
        let response = navigate_to_url(
            &project_root,
            url,
            timeout_ms,
            command_timeout_for_ms(timeout_ms),
            "serve-embedded-navigate",
            false,
            None,
        )?;
        ensure_ok(&response).with_context(|| format!("navigate to {url}"))?;
        eprintln!("navigated to {url}");
    }

    eprintln!("embedded sidecar running; press Ctrl+C to stop");
    tokio::signal::ctrl_c().await.context("wait for Ctrl+C")?;
    stop_browser_sidecar(&runtime)
        .await
        .map_err(|e| anyhow!("stop sidecar: {e}"))?;
    Ok(())
}

fn browser_error(err: teshi_engine::BrowserError) -> anyhow::Error {
    if let Some(hint) = err.hint {
        anyhow!("{} — {hint}", err.message)
    } else {
        anyhow!(err.message)
    }
}

/// Prefers the repo `browser_service.py` so CI picks up the latest embedded flags.
fn resolve_embedded_browser_service_script(project_root: &Path) -> PathBuf {
    let repo_script = project_root.join("resources/browser_service.py");
    if repo_script.is_file() {
        return repo_script;
    }
    default_browser_service_script()
}

fn prompt_continue(step: &StepBinding) -> Result<()> {
    eprint!(
        "About to run L{}: {} {}. Press Enter to continue, or Ctrl+C to stop.",
        step.step_line, step.step_keyword, step.step_text
    );
    io::stderr().flush().ok();
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    Ok(())
}

/// Capture one replay screenshot: Chrome uses P1 `capture_browser_screenshot`;
/// embedded/WinApp still use the sidecar `cmd: screenshot` JPEG.
fn capture_replay_step_screenshot(
    project_root: &Path,
    feature: &str,
    step_line: usize,
    step_keyword: &str,
    step_text: &str,
    screenshot_dir: &Path,
    target: &BrowserTargetArgs,
) -> Result<ReplayScreenshotEntry> {
    let feature_sanitized = teshi_engine::sanitize_feature_path(feature);
    if target.session.is_some() {
        let (browser_target, lease_token) = required_target(target)?;
        let endpoint = read_cdp_endpoint(project_root)?;
        let client = BrowserOperations::new(endpoint.ws_url, Duration::from_secs(15))
            .with_caller_label("teshi-cli")
            .with_project_root(project_root.to_string_lossy());
        let response = client
            .execute(&BrowserOperation::CaptureBrowserScreenshot {
                target: browser_target,
                lease_token,
                page_context_revision: None,
                format: BrowserScreenshotFormat::Jpeg,
                quality: Some(70),
                full_page: false,
                element: None,
            })
            .map_err(|error| anyhow!("{}", error.message))?;
        let artifact = artifact_path_from_screenshot_payload(project_root, &response.payload)?;
        save_screenshot_from_artifact(
            &artifact,
            &feature_sanitized,
            step_line,
            step_keyword,
            step_text,
            screenshot_dir,
        )
    } else {
        let endpoint = read_cdp_endpoint(project_root)?;
        capture_and_save_screenshot(
            &endpoint.ws_url,
            project_root,
            &feature_sanitized,
            step_line,
            step_keyword,
            step_text,
            screenshot_dir,
        )
    }
}

/// Sidecar wait budget: locator timeout plus slack for Chrome heartbeat and CDP work.
fn command_timeout_for_ms(timeout_ms: u64) -> Duration {
    let secs = timeout_ms.div_ceil(1000).saturating_add(5);
    Duration::from_secs(secs.max(15))
}

fn required_target(args: &BrowserTargetArgs) -> Result<(BrowserTarget, String)> {
    let session = args
        .session
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| anyhow!("--session is required for this browser operation"))?;
    let window_id = args
        .window
        .ok_or_else(|| anyhow!("--window is required for this browser operation"))?;
    let tab_id = args
        .tab
        .ok_or_else(|| anyhow!("--tab is required for this browser operation"))?;
    let lease_token = args
        .lease_token
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| anyhow!("--lease-token is required for this browser operation"))?;
    Ok((
        BrowserTarget {
            extension_instance_id: session.to_string(),
            window_id,
            tab_id,
        },
        lease_token.to_string(),
    ))
}

fn current_page_context_revision(
    project_root: &Path,
    target: &BrowserTarget,
    lease_token: &str,
) -> Result<PageContextRevision> {
    let snapshot = || {
        execute_typed_operation_value(
            project_root,
            BrowserOperation::GetPageSnapshot {
                target: target.clone(),
                lease_token: lease_token.to_owned(),
            },
            Duration::from_secs(15),
        )
    };
    // The first snapshot after navigation can race extension stream resumption.
    // Take a second bounded observation before the locator action; this is not an
    // action retry and therefore cannot duplicate a side effect.
    let _ = snapshot()?;
    let snapshot = snapshot()?;
    let revision = snapshot
        .get("page_context_revision")
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .context("browser snapshot did not return page_context_revision")?;
    Ok(PageContextRevision(revision.to_owned()))
}

fn apply_targeting(
    mut command: serde_json::Value,
    args: &BrowserTargetArgs,
) -> Result<serde_json::Value> {
    let supplied = [
        args.session.is_some(),
        args.window.is_some(),
        args.tab.is_some(),
        args.lease_token.is_some(),
    ];
    if supplied.iter().all(|value| !value) {
        return Ok(command);
    }
    let (target, lease_token) = required_target(args)?;
    let object = command
        .as_object_mut()
        .ok_or_else(|| anyhow!("browser command must be a JSON object"))?;
    object.insert("target".to_string(), serde_json::to_value(target)?);
    object.insert("lease_token".to_string(), json!(lease_token));
    Ok(command)
}

fn navigate_to_url(
    project_root: &Path,
    url: &str,
    timeout_ms: u64,
    sidecar_timeout: Duration,
    request_id: &str,
    health_check: bool,
    target: Option<&BrowserTargetArgs>,
) -> Result<serde_json::Value> {
    let has_explicit_target = target.is_some_and(|value| value.session.is_some());
    if !has_explicit_target
        && read_cdp_endpoint(project_root)
            .ok()
            .is_some_and(|endpoint| endpoint.bridge == "rust")
    {
        return execute_implicit_rust_browser_operation(
            project_root,
            sidecar_timeout,
            |target, lease_token| BrowserOperation::NavigateBrowser {
                target,
                lease_token,
                url: url.to_owned(),
                timeout_ms,
                wait: Some(BrowserWaitCondition::LoadComplete),
                monitor: false,
            },
        );
    }
    let command = json!({
        "cmd": "navigate",
        "request_id": request_id,
        "url": url,
        "timeout_ms": timeout_ms
    });
    send_browser_command(
        project_root,
        match target {
            Some(target) => apply_targeting(command, target)?,
            None => command,
        },
        sidecar_timeout,
        health_check,
    )
}

fn open_project_via_sidecar(
    project_root: &Path,
    path: &str,
    sidecar_timeout: Duration,
    request_id: &str,
    target: Option<&BrowserTargetArgs>,
) -> Result<serde_json::Value> {
    let command = json!({
        "cmd": "open_project",
        "request_id": request_id,
        "path": path
    });
    send_browser_command(
        project_root,
        match target {
            Some(target) => apply_targeting(command, target)?,
            None => command,
        },
        sidecar_timeout,
        true,
    )
}

/// Bundles parameters for a single `execute_locator` sidecar command.
struct ExecuteLocatorParams<'a> {
    selector: &'a str,
    action: &'a str,
    value: Option<&'a str>,
    timeout_ms: u64,
    request_id: &'a str,
    health_check: bool,
    target: Option<&'a BrowserTargetArgs>,
}

fn execute_locator(
    project_root: &Path,
    params: ExecuteLocatorParams<'_>,
    sidecar_timeout: Duration,
) -> Result<serde_json::Value> {
    let has_explicit_target = params.target.is_some_and(|value| value.session.is_some());
    if !has_explicit_target
        && read_cdp_endpoint(project_root)
            .ok()
            .is_some_and(|endpoint| endpoint.bridge == "rust")
    {
        let action: BrowserAction = serde_json::from_value(json!(params.action))
            .with_context(|| format!("unsupported Rust browser action {}", params.action))?;
        let selector = params.selector.to_owned();
        let value = params.value.map(str::to_owned);
        let timeout_ms = params.timeout_ms;
        return execute_implicit_rust_browser_operation(
            project_root,
            sidecar_timeout,
            move |target, lease_token| BrowserOperation::ExecuteBrowserAction {
                target,
                lease_token,
                action,
                element: BrowserElementInput {
                    css: Some(selector),
                    ..Default::default()
                },
                value,
                files: vec![],
                wait: None,
                timeout_ms,
                focus: false,
                monitor: false,
            },
        );
    }
    let command = json!({
        "cmd": "execute_locator",
        "request_id": params.request_id,
        "selector": params.selector,
        "action": params.action,
        "value": params.value,
        "timeout_ms": params.timeout_ms
    });
    send_browser_command(
        project_root,
        match params.target {
            Some(target) => apply_targeting(command, target)?,
            None => command,
        },
        sidecar_timeout,
        params.health_check,
    )
}

fn send_browser_command(
    project_root: &Path,
    command: serde_json::Value,
    timeout: Duration,
    health_check: bool,
) -> Result<serde_json::Value> {
    // A project can also be connected to a native window. Never dispatch a
    // browser action (or reconnect) through that unrelated sidecar.
    let endpoint = read_cdp_endpoint(project_root)?;
    if endpoint.mode == "winapp" {
        return Err(anyhow!(
            "browser target unavailable: project endpoint is in winapp mode; select an explicit browser session or use a separate browser test project"
        ));
    }
    let started = Instant::now();
    let cmd = command
        .get("cmd")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown")
        .to_string();
    let request_id = command
        .get("request_id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if health_check && auto_reconnect_enabled() {
        let _ = ensure_sidecar_healthy(project_root);
    }
    let endpoint = read_cdp_endpoint(project_root)?;
    debug_log(
        project_root,
        json!({
            "event": "browser_command_start",
            "cmd": cmd.clone(),
            "request_id": request_id.clone(),
            "command": command.clone(),
            "timeout_ms": timeout.as_millis(),
            "endpoint_path": endpoint.endpoint_path.display().to_string(),
            "project_root": endpoint.project_root.display().to_string(),
        }),
    );
    let ws_url = endpoint.ws_url;
    match send_sidecar_command_with_timeout(&ws_url, command, timeout).map_err(anyhow::Error::msg) {
        Ok(response) => {
            debug_log(
                project_root,
                json!({
                    "event": "browser_command_end",
                    "cmd": cmd.clone(),
                    "request_id": request_id.clone(),
                    "elapsed_ms": started.elapsed().as_millis(),
                    "ok": response.get("ok").and_then(|v| v.as_bool()),
                    "error": response.get("error")
                }),
            );
            Ok(response)
        }
        Err(err) => {
            debug_log(
                project_root,
                json!({
                    "event": "browser_command_error",
                    "cmd": cmd.clone(),
                    "request_id": request_id.clone(),
                    "elapsed_ms": started.elapsed().as_millis(),
                    "error": err.to_string()
                }),
            );
            Err(err)
        }
    }
}

fn ensure_ok(response: &serde_json::Value) -> Result<()> {
    if response.get("ok").and_then(|v| v.as_bool()) == Some(true) {
        return Ok(());
    }
    let error = response
        .get("error")
        .and_then(|v| v.as_str())
        .unwrap_or("browser command failed");
    Err(anyhow!("{error}"))
}

fn print_json_response(response: serde_json::Value) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(&response)?);
    if let Some(error) = json_response_error(&response) {
        return Err(anyhow!(error));
    }
    Ok(())
}

fn json_response_error(response: &serde_json::Value) -> Option<String> {
    if response.get("ok").and_then(|value| value.as_bool()) == Some(false) {
        let code = response
            .get("code")
            .and_then(|value| value.as_str())
            .unwrap_or("browser_operation_failed");
        let error = response
            .get("error")
            .and_then(|value| value.as_str())
            .unwrap_or("browser operation failed");
        return Some(format!("{code}: {error}"));
    }
    None
}

fn debug_log(project_root: &Path, mut payload: serde_json::Value) {
    if std::env::var_os("TESHI_BROWSER_DEBUG").is_none() {
        return;
    }
    if let serde_json::Value::Object(ref mut object) = payload {
        let ts_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or_default();
        object.insert("ts_ms".to_string(), json!(ts_ms));
    }
    redact_sensitive_json(&mut payload);
    let log_dir = project_root.join(".teshi").join("logs");
    if fs::create_dir_all(&log_dir).is_err() {
        return;
    }
    let path = log_dir.join("cli-browser.log");
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{}", payload);
    }
}

fn redact_sensitive_json(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(object) => {
            object.retain(|key, nested| {
                let normalized = key.to_ascii_lowercase().replace('-', "_");
                let secret = normalized == "lease_token"
                    || normalized == "capability_grant"
                    || normalized == "capability_grant_token"
                    || normalized.ends_with("_secret");
                if !secret {
                    redact_sensitive_json(nested);
                }
                !secret
            });
        }
        serde_json::Value::Array(values) => {
            for value in values {
                redact_sensitive_json(value);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_json_operation_failure_becomes_a_cli_error() {
        let response = json!({
            "ok": false,
            "code": "ambiguous_browser_target",
            "error": "select a browser profile",
        });
        assert_eq!(
            json_response_error(&response).as_deref(),
            Some("ambiguous_browser_target: select a browser profile")
        );
    }

    #[test]
    fn successful_json_operation_has_no_cli_error() {
        assert_eq!(json_response_error(&json!({"ok": true})), None);
    }

    #[test]
    fn cli_diagnostic_json_removes_lease_and_grant_secrets() {
        let mut payload = json!({
            "event": "browser_command_start",
            "command": {
                "lease_token": "lease-private",
                "target": {"extension_instance_id": "profile-a"},
                "nested": {
                    "capability_grant_token": "grant-private",
                    "retryable": false
                }
            },
            "recovery": {
                "owner_label": "agent-a",
                "broker_secret": "broker-private"
            }
        });
        redact_sensitive_json(&mut payload);
        let serialized = payload.to_string();
        assert!(!serialized.contains("lease-private"));
        assert!(!serialized.contains("grant-private"));
        assert!(!serialized.contains("broker-private"));
        assert!(serialized.contains("profile-a"));
        assert!(serialized.contains("retryable"));
    }

    #[test]
    fn filtered_network_capture_fails_closed_for_legacy_capabilities() {
        let discovery = json!({
            "sessions": [{
                "identity": {"extension_instance_id": "profile-a"},
                "capabilities": {
                    "features": [{
                        "feature": "p1.observability_artifacts",
                        "available": true
                    }]
                }
            }]
        });
        let error =
            validate_filtered_network_capture_capabilities(&discovery, "profile-a").unwrap_err();
        assert_eq!(
            error.code,
            BrowserAgentErrorCode::BrowserCapabilityUnavailable
        );
        assert_eq!(
            error.recovery["missing_features"],
            json!(["p1.filtered_network_capture", "p1.network_batch_transport"])
        );
    }

    #[test]
    fn filtered_network_capture_accepts_both_negotiated_capabilities() {
        let discovery = json!({
            "sessions": [{
                "identity": {"extension_instance_id": "profile-a"},
                "capabilities": {
                    "features": [
                        {"feature": "p1.filtered_network_capture", "available": true},
                        {"feature": "p1.network_batch_transport", "available": true}
                    ]
                }
            }]
        });
        assert!(validate_filtered_network_capture_capabilities(&discovery, "profile-a").is_ok());
    }

    #[test]
    fn rust_p0_replay_skips_stage_five_screenshots() {
        let temp = tempfile::tempdir().unwrap();
        let endpoint_dir = temp.path().join(".teshi");
        fs::create_dir_all(&endpoint_dir).unwrap();
        fs::write(
            endpoint_dir.join("cdp-endpoint.json"),
            r#"{"mode":"chrome","bridge":"rust","ws_url":"ws://127.0.0.1:1","broker_features":["transport.v1","p0.control"]}"#,
        )
        .unwrap();
        let args = BrowserReplayArgs {
            feature: Some("features/example.feature".into()),
            scenario: None,
            until_line: None,
            dry_run: false,
            non_interactive: true,
            yes: true,
            target: BrowserTargetArgs {
                session: Some("profile-a".into()),
                window: Some(1),
                tab: Some(2),
                lease_token: Some("lease".into()),
            },
            emit_runner_protocol: None,
            evidence_dir: None,
        };
        assert!(!replay_screenshots_supported(temp.path(), &args).unwrap());
    }

    #[test]
    fn browser_dispatch_rejects_winapp_endpoint_before_connecting() {
        let temp = tempfile::tempdir().unwrap();
        let endpoint_dir = temp.path().join(".teshi");
        fs::create_dir_all(&endpoint_dir).unwrap();
        let path = endpoint_dir.join("cdp-endpoint.json");
        let original = r#"{"mode":"winapp","bridge":"python","ws_url":"ws://127.0.0.1:1"}"#;
        fs::write(&path, original).unwrap();
        let error = send_browser_command(
            temp.path(),
            json!({"cmd":"navigate", "url":"http://127.0.0.1/"}),
            Duration::from_millis(1),
            true,
        )
        .unwrap_err();
        assert!(error.to_string().contains("endpoint is in winapp mode"));
        assert_eq!(fs::read_to_string(path).unwrap(), original);
    }

    #[test]
    fn scenario_replay_rejects_incomplete_bindings_before_dispatch() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(
            temp.path().join("case.feature"),
            "Feature: Replay\n  Scenario: Sample\n    Given ready\n    Then complete\n",
        )
        .unwrap();
        fs::write(
            temp.path().join("case.bindings.json"),
            serde_json::to_vec(&json!({
                "format_version":2, "feature":"case.feature", "steps":[{
                    "step_line":3, "step_keyword":"Given", "step_text":"ready",
                    "step_text_normalized":"ready", "source":"binding", "status":"confirmed",
                    "primary":{"strategy":"css", "value":"body", "action":"assert_visible"}
                }]
            }))
            .unwrap(),
        )
        .unwrap();
        let args = BrowserReplayArgs {
            feature: Some("case.feature".into()),
            scenario: Some("Sample".into()),
            until_line: None,
            dry_run: true,
            non_interactive: true,
            yes: true,
            target: BrowserTargetArgs {
                session: None,
                window: None,
                tab: None,
                lease_token: None,
            },
            emit_runner_protocol: None,
            evidence_dir: None,
        };
        assert!(
            replay(temp.path(), &args)
                .unwrap_err()
                .to_string()
                .contains("unbound replay step at line 4")
        );
    }

    #[test]
    fn python_or_p1_replay_keeps_screenshot_capture_enabled() {
        let temp = tempfile::tempdir().unwrap();
        let endpoint_dir = temp.path().join(".teshi");
        fs::create_dir_all(&endpoint_dir).unwrap();
        fs::write(
            endpoint_dir.join("cdp-endpoint.json"),
            r#"{"mode":"chrome","bridge":"python","ws_url":"ws://127.0.0.1:1","broker_features":["p0.control"]}"#,
        )
        .unwrap();
        let args = BrowserReplayArgs {
            feature: Some("features/example.feature".into()),
            scenario: None,
            until_line: None,
            dry_run: false,
            non_interactive: true,
            yes: true,
            target: BrowserTargetArgs {
                session: Some("profile-a".into()),
                window: Some(1),
                tab: Some(2),
                lease_token: Some("lease".into()),
            },
            emit_runner_protocol: None,
            evidence_dir: None,
        };
        assert!(replay_screenshots_supported(temp.path(), &args).unwrap());
    }

    fn capability_error(
        message: &str,
        recovery: BTreeMap<String, serde_json::Value>,
    ) -> BrowserAgentError {
        BrowserAgentError {
            code: BrowserAgentErrorCode::BrowserCapabilityUnavailable,
            message: message.into(),
            recovery,
        }
    }

    fn structured_scope(recovery: &BTreeMap<String, serde_json::Value>) -> (String, Vec<String>) {
        let feature = recovery["feature_unavailable"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let sources = recovery["unavailable_from"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        (feature, sources)
    }

    fn guidance_of(error: &BrowserAgentError) -> String {
        error
            .recovery
            .get("guidance")
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .to_owned()
    }

    #[test]
    fn structured_p2_broker_only_gap_names_the_broker_entry() {
        let error = with_capability_guidance(capability_error(
            "required browser feature is unavailable: p2.cookies",
            BTreeMap::from([
                (
                    "feature_unavailable".into(),
                    serde_json::json!("p2.cookies"),
                ),
                ("unavailable_from".into(), serde_json::json!(["broker"])),
            ]),
        ));
        let guidance = guidance_of(&error);
        assert!(
            guidance.contains("broker entry does not provide the P2 privileged feature p2.cookies")
        );
        assert!(guidance.contains("no grant"));
        // A confirmed broker-only gap must not point at the selected Profile.
        assert!(!guidance.contains("selected browser Profile"));
        // The stable code, message, and scope metadata stay unchanged.
        assert_eq!(
            error.message,
            "required browser feature is unavailable: p2.cookies"
        );
        let wire = error.to_wire_value();
        assert_eq!(wire["code"], "browser_capability_unavailable");
        assert_eq!(wire["recovery"]["feature_unavailable"], "p2.cookies");
        assert!(
            wire["recovery"]["guidance"]
                .as_str()
                .is_some_and(|text| text.contains("no grant"))
        );
    }

    #[test]
    fn structured_p2_extension_only_gap_points_at_the_profile_extension() {
        // The broker declares the feature but the selected Profile's extension
        // does not: restarting or replacing the broker must not be suggested.
        let error = with_capability_guidance(capability_error(
            "required browser feature is unavailable: p2.javascript",
            BTreeMap::from([
                (
                    "feature_unavailable".into(),
                    serde_json::json!("p2.javascript"),
                ),
                ("unavailable_from".into(), serde_json::json!(["extension"])),
            ]),
        ));
        let guidance = guidance_of(&error);
        assert!(
            guidance.contains(
                "extension in the selected browser Profile does not declare p2.javascript"
            )
        );
        assert!(guidance.contains("teshi-bridge"));
        assert!(!guidance.contains("broker entry does not provide"));
        assert!(!guidance.contains("stop that broker"));
        assert!(!guidance.contains("teshi browser sessions"));
        let (feature, sources) = structured_scope(&error.recovery);
        assert_eq!(feature, "p2.javascript");
        assert_eq!(sources, vec!["extension".to_owned()]);
    }

    #[test]
    fn structured_p0_broker_only_gap_keeps_the_restart_guidance() {
        let error = with_capability_guidance(capability_error(
            "this broker generation provides transport only; browser control is not enabled",
            BTreeMap::from([
                (
                    "feature_unavailable".into(),
                    serde_json::json!("p0.control"),
                ),
                ("unavailable_from".into(), serde_json::json!(["broker"])),
            ]),
        ));
        let guidance = guidance_of(&error);
        assert!(guidance.contains("stop that broker process"));
        assert!(guidance.contains("teshi browser sessions"));
        assert!(!guidance.contains("selected browser Profile"));
    }

    #[test]
    fn structured_p0_extension_only_gap_avoids_broker_restart_advice() {
        let error = with_capability_guidance(capability_error(
            "this broker generation provides transport only; browser control is not enabled",
            BTreeMap::from([
                (
                    "feature_unavailable".into(),
                    serde_json::json!("p0.control"),
                ),
                ("unavailable_from".into(), serde_json::json!(["extension"])),
            ]),
        ));
        let guidance = guidance_of(&error);
        assert!(
            guidance
                .contains("extension in the selected browser Profile does not declare p0.control")
        );
        assert!(!guidance.contains("stop that broker"));
        assert!(!guidance.contains("teshi browser sessions"));
    }

    #[test]
    fn structured_both_sides_missing_mentions_both() {
        let error = with_capability_guidance(capability_error(
            "required browser feature is unavailable: p2.cookies",
            BTreeMap::from([
                (
                    "feature_unavailable".into(),
                    serde_json::json!("p2.cookies"),
                ),
                (
                    "unavailable_from".into(),
                    serde_json::json!(["broker", "extension"]),
                ),
            ]),
        ));
        let guidance = guidance_of(&error);
        assert!(guidance.contains("broker entry does not provide"));
        assert!(
            guidance
                .contains("extension in the selected browser Profile does not declare p2.cookies")
        );
    }

    #[test]
    fn legacy_broker_without_scope_metadata_allows_both_origins() {
        // Old brokers emit the same messages without structured metadata; the
        // wording must allow either origin and never recommend stopping the
        // broker, because an extension-only gap would make a restart useless
        // and disruptive to other Profiles.
        let p2_error = with_capability_guidance(capability_error(
            "required browser feature is unavailable: p2.cookies",
            BTreeMap::new(),
        ));
        let guidance = guidance_of(&p2_error);
        assert!(
            guidance.contains("broker generation or the extension in the selected browser Profile")
        );
        assert!(guidance.contains("p2.cookies"));
        assert!(guidance.contains("no grant"));
        assert!(!guidance.contains("stop that broker"));
        assert!(!guidance.contains("teshi browser sessions"));

        let p0_error = with_capability_guidance(capability_error(
            "this broker generation provides transport only; browser control is not enabled",
            BTreeMap::new(),
        ));
        let guidance = guidance_of(&p0_error);
        assert!(
            guidance.contains("broker generation or the extension in the selected browser Profile")
        );
        assert!(guidance.contains("p0.control"));
        assert!(!guidance.contains("stop that broker"));
        assert!(!guidance.contains("teshi browser sessions"));
    }

    #[test]
    fn existing_recovery_entries_survive_and_guidance_is_not_overwritten() {
        let mut recovery = BTreeMap::from([
            (
                "feature_unavailable".into(),
                serde_json::json!("p2.cookies"),
            ),
            ("unavailable_from".into(), serde_json::json!(["broker"])),
            (
                "retry".into(),
                serde_json::json!("do_not_retry_automatically"),
            ),
        ]);
        let error = with_capability_guidance(capability_error(
            "required browser feature is unavailable: p2.cookies",
            recovery.clone(),
        ));
        assert_eq!(error.recovery["retry"], "do_not_retry_automatically");
        assert!(error.recovery.contains_key("guidance"));
        recovery.insert("guidance".into(), serde_json::json!("custom guidance"));
        let preserved = with_capability_guidance(capability_error(
            "required browser feature is unavailable: p2.cookies",
            recovery,
        ));
        assert_eq!(
            preserved.recovery["guidance"],
            serde_json::json!("custom guidance")
        );
    }

    #[test]
    fn unrelated_capability_errors_keep_their_metadata() {
        let error = with_capability_guidance(capability_error(
            "required browser feature is unavailable: p1.network_batch_transport",
            BTreeMap::new(),
        ));
        assert!(error.recovery.is_empty());

        let denied = with_capability_guidance(BrowserAgentError {
            code: BrowserAgentErrorCode::BrowserCapabilityDenied,
            message: "a valid capability grant is required".into(),
            recovery: BTreeMap::new(),
        });
        assert!(denied.recovery.is_empty());
    }

    fn operation_response(operation: &str, payload: serde_json::Value) -> BrowserOperationResponse {
        BrowserOperationResponse {
            schema_version: 1,
            operation: operation.to_owned(),
            request_id: "implicit-test".to_owned(),
            broker_identity: None,
            payload,
        }
    }

    #[test]
    fn implicit_capability_failure_reports_guidance_like_the_explicit_path() {
        // Regression: the implicit snapshot/navigate path used to surface the
        // raw message only, dropping recovery.guidance and the broker/
        // extension scope metadata that the explicit path prints.
        let result: Result<BrowserOperationResponse, BrowserAgentError> = Err(capability_error(
            "required browser feature is unavailable: p2.cookies",
            BTreeMap::from([
                ("feature_unavailable".into(), json!("p2.cookies")),
                ("unavailable_from".into(), json!(["extension"])),
            ]),
        ));
        let release: Result<BrowserOperationResponse, BrowserAgentError> = Ok(operation_response(
            "release_browser_lease",
            json!({"released": true}),
        ));
        let error =
            implicit_operation_payload(result, release).expect_err("implicit operation failed");
        let agent_error = error
            .downcast_ref::<BrowserAgentError>()
            .expect("implicit failure keeps the typed browser error");
        let guidance = agent_error
            .recovery
            .get("guidance")
            .and_then(|value| value.as_str())
            .unwrap_or_default();
        assert!(guidance.contains("selected browser Profile"));
        assert!(!guidance.contains("stop that broker"));
        // The shared wire envelope carries the guidance and the scope metadata.
        let wire = agent_error.to_wire_value();
        assert_eq!(wire["code"], "browser_capability_unavailable");
        assert_eq!(wire["recovery"]["feature_unavailable"], "p2.cookies");
        assert_eq!(wire["recovery"]["unavailable_from"], json!(["extension"]));
        assert!(wire["recovery"]["guidance"].as_str().is_some());
    }

    #[test]
    fn implicit_main_operation_error_outranks_a_release_failure() {
        let result: Result<BrowserOperationResponse, BrowserAgentError> = Err(capability_error(
            "this broker generation provides transport only; browser control is not enabled",
            BTreeMap::from([
                ("feature_unavailable".into(), json!("p0.control")),
                ("unavailable_from".into(), json!(["broker"])),
            ]),
        ));
        let release: Result<BrowserOperationResponse, BrowserAgentError> = Err(BrowserAgentError {
            code: BrowserAgentErrorCode::BrowserOperationFailed,
            message: "lease release failed".into(),
            recovery: BTreeMap::new(),
        });
        let error =
            implicit_operation_payload(result, release).expect_err("implicit operation failed");
        let agent_error = error
            .downcast_ref::<BrowserAgentError>()
            .expect("the main operation error keeps its priority");
        assert_eq!(
            agent_error.message,
            "this broker generation provides transport only; browser control is not enabled"
        );
        // A confirmed broker-only P0 gap keeps the restart suggestion.
        let guidance = agent_error
            .recovery
            .get("guidance")
            .and_then(|value| value.as_str())
            .unwrap_or_default();
        assert!(guidance.contains("stop that broker process"));
    }

    #[test]
    fn implicit_release_failure_surfaces_only_when_the_operation_succeeded() {
        let release_failure = || BrowserAgentError {
            code: BrowserAgentErrorCode::BrowserOperationFailed,
            message: "lease release failed".into(),
            recovery: BTreeMap::new(),
        };
        // A successful operation still reports a failed release, unchanged.
        let error = implicit_operation_payload(
            Ok(operation_response(
                "navigate",
                json!({"url": "https://example.test/"}),
            )),
            Err(release_failure()),
        )
        .expect_err("release failure was swallowed");
        let agent_error = error
            .downcast_ref::<BrowserAgentError>()
            .expect("typed error");
        assert_eq!(agent_error.message, "lease release failed");
        // Release failures are not capability negotiations: no guidance is attached.
        assert!(agent_error.recovery.is_empty());

        // The success path returns the operation payload unchanged.
        let payload = implicit_operation_payload(
            Ok(operation_response(
                "navigate",
                json!({"url": "https://example.test/"}),
            )),
            Ok(operation_response(
                "release_browser_lease",
                json!({"released": true}),
            )),
        )
        .expect("implicit operation succeeded");
        assert_eq!(payload, json!({"url": "https://example.test/"}));
    }
}
