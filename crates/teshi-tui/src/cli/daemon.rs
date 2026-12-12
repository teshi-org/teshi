use std::path::Path;

use anyhow::{Context, Result, bail};
use teshi_agent_daemon::{
    agent_daemon_dir, ensure_agent_daemon, log_path, query_daemon_status, stop_agent_daemon,
};
use teshi_engine::{DaemonManifest, DaemonManifestExt, find_project_root, spawn_daemon_background};

use super::DaemonCommand;

/// Handles `teshi daemon` subcommands.
///
/// Without `--project`, operates on the persistent user-level global agent daemon.
/// With `--project PATH`, operates on the legacy project-level web daemon.
pub fn handle_daemon_command(project: Option<&Path>, action: &DaemonCommand) -> Result<()> {
    if let Some(project_arg) = project {
        return handle_project_daemon_command(project_arg, action);
    }
    handle_user_daemon_command(action)
}

fn handle_user_daemon_command(action: &DaemonCommand) -> Result<()> {
    let state_dir = agent_daemon_dir()?;
    match action {
        DaemonCommand::Start => {
            let connected = ensure_agent_daemon(&state_dir)?;
            if connected.spawned {
                println!(
                    "Agent daemon started (pid {}, port {})",
                    connected.manifest.pid, connected.manifest.port
                );
            } else {
                println!(
                    "Agent daemon already running (pid {}, port {})",
                    connected.manifest.pid, connected.manifest.port
                );
            }
            Ok(())
        }
        DaemonCommand::Stop { force } => match stop_agent_daemon(&state_dir, *force)? {
            Some(manifest) => {
                println!(
                    "Agent daemon stopped (pid {}, port {}); process exit confirmed",
                    manifest.pid, manifest.port
                );
                Ok(())
            }
            None => {
                println!("Agent daemon is not running");
                Ok(())
            }
        },
        DaemonCommand::Status { json } => {
            let status = query_daemon_status(&state_dir)?;
            if *json {
                println!("{}", serde_json::to_string_pretty(&status)?);
                return Ok(());
            }
            println!(
                "Agent daemon running (pid {}, port {}, uptime {}s)",
                status.pid, status.port, status.uptime_secs
            );
            println!(
                "Protocol: v{} | Build: {} ({})",
                status.protocol_version,
                status.build_identity.semver,
                status.build_identity.git_sha
            );
            println!(
                "Clients: {} | ACP pool: {} active / {} idle | Sessions: {}",
                status.connected_clients,
                status.active_acp_connections,
                status.idle_acp_connections,
                status.sessions.len()
            );
            for session in &status.sessions {
                let mut flags = Vec::new();
                if session.has_pending_permission {
                    flags.push("awaiting-permission");
                }
                if session.has_pending_file_change {
                    flags.push("awaiting-file-approval");
                }
                if session.has_pending_host_tool {
                    flags.push("awaiting-tool");
                }
                if session.queued_count > 0 {
                    flags.push("queued");
                }
                if session.settled {
                    flags.push("settled");
                }
                let flag_text = if flags.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", flags.join(", "))
                };
                println!(
                    "  - {} ({:?}, {:?}) {}{}",
                    session.id, session.backend_kind, session.status, session.title, flag_text
                );
            }
            Ok(())
        }
        DaemonCommand::Restart { force } => {
            if let Some(stopped) = stop_agent_daemon(&state_dir, *force)? {
                println!(
                    "Stopped previous agent daemon (pid {}, port {})",
                    stopped.pid, stopped.port
                );
            }
            let connected = ensure_agent_daemon(&state_dir)?;
            println!(
                "Agent daemon started (pid {}, port {})",
                connected.manifest.pid, connected.manifest.port
            );
            Ok(())
        }
        DaemonCommand::Logs { tail } => {
            let path = log_path(&state_dir);
            if !path.exists() {
                println!("No agent daemon log file found at {}", path.display());
                return Ok(());
            }
            let content = std::fs::read_to_string(&path)
                .with_context(|| format!("read {}", path.display()))?;
            let lines: Vec<&str> = content.lines().collect();
            let start = lines.len().saturating_sub(*tail);
            for line in &lines[start..] {
                println!("{line}");
            }
            Ok(())
        }
    }
}

fn handle_project_daemon_command(project_arg: &Path, action: &DaemonCommand) -> Result<()> {
    let project_root = find_project_root(Some(project_arg))
        .context("no .teshi/ directory found under the specified --project path")?;
    match action {
        DaemonCommand::Start => project_daemon_start(&project_root),
        DaemonCommand::Stop { force } => project_daemon_stop(&project_root, *force),
        DaemonCommand::Status { .. }
        | DaemonCommand::Restart { .. }
        | DaemonCommand::Logs { .. } => {
            bail!(
                "status/restart/logs apply to the user-level global daemon; omit --project to inspect it"
            )
        }
    }
}

fn project_daemon_start(project_root: &Path) -> Result<()> {
    let manifest_path = project_root.join(".teshi").join("daemon.json");
    if let Ok(data) = std::fs::read_to_string(&manifest_path)
        && let Ok(m) = serde_json::from_str::<DaemonManifest>(&data)
        && m.is_daemon_alive()
    {
        eprintln!("daemon already running (pid {}, port {})", m.pid, m.port);
        return Ok(());
    }

    let port = teshi_engine::pick_free_port()?;
    spawn_daemon_background(project_root, port, "0.0.0.0", None)?;
    eprintln!("daemon spawning on port {port}");
    Ok(())
}

fn project_daemon_stop(project_root: &Path, force: bool) -> Result<()> {
    use std::time::Duration;
    use teshi_update::processes::{self, DaemonEndpoint};
    let manifest = DaemonManifest::load_manifest(project_root)
        .context("daemon not running (no daemon.json found)")?;
    let Some(process) = processes::inspect(manifest.pid)? else {
        teshi_engine::remove_daemon_manifest_if_matches(project_root, &manifest)?;
        println!("Daemon was not running; stale manifest removed");
        return Ok(());
    };
    let executable = std::fs::canonicalize(std::env::current_exe()?)?;
    anyhow::ensure!(
        processes::same_image(&process.executable, &executable),
        "Daemon executable does not belong to this Teshi installation; refusing shutdown"
    );
    if let Some(expected) = &manifest.process_start {
        anyhow::ensure!(
            expected == &process.started,
            "Daemon PID was reused; refusing shutdown and retaining manifest"
        );
    }
    let endpoint = DaemonEndpoint {
        process: process.clone(),
        port: manifest.port,
        project_root: Some(std::fs::canonicalize(project_root)?),
    };
    let graceful = processes::request_daemon_shutdown(&endpoint);
    if !processes::is_running(&process)?
        || (graceful.is_ok()
            && processes::wait_for_exit(
                &process,
                if force {
                    Duration::from_secs(3)
                } else {
                    Duration::from_secs(10)
                },
            )?)
    {
        teshi_engine::remove_daemon_manifest_if_matches(project_root, &manifest)?;
        println!(
            "Daemon stopped (pid {}, port {}); process exit confirmed",
            manifest.pid, manifest.port
        );
        return Ok(());
    }
    if !force && let Err(error) = &graceful {
        return Err(error.clone().into());
    }
    anyhow::ensure!(
        force,
        "Daemon did not exit; manifest retained. Retry with --force to close this verified process"
    );
    anyhow::ensure!(
        manifest.process_start.as_deref() == Some(process.started.as_str()),
        "No matching process creation identity in daemon manifest; refusing unsafe force close"
    );
    processes::terminate(&process)?;
    teshi_engine::remove_daemon_manifest_if_matches(project_root, &manifest)?;
    println!(
        "Daemon force-closed (pid {}, port {}); process exit confirmed",
        manifest.pid, manifest.port
    );
    Ok(())
}
