use std::{collections::HashMap, io::Write, path::Path};

use anyhow::{Context, Result, bail};

use super::AcpCommand;

pub fn handle_acp_command(action: &AcpCommand) -> Result<()> {
    let root = teshi_acp::profile::store_dir()?;
    handle_acp_command_at(action, &root, &mut std::io::stdout())
}

fn handle_acp_command_at(action: &AcpCommand, root: &Path, writer: &mut dyn Write) -> Result<()> {
    use teshi_acp::profile;

    match action {
        AcpCommand::ConfigPath => {
            writeln!(writer, "{}", profile::config_path(root).display())?;
        }
        AcpCommand::List { json } => {
            let profiles = profile::load(root)?;
            if *json {
                writeln!(writer, "{}", serde_json::to_string_pretty(&profiles)?)?;
            } else if profiles.is_empty() {
                writeln!(writer, "No ACP agents configured.")?;
            } else {
                for item in profiles {
                    writeln!(
                        writer,
                        "{}\t{}\t{}\t{}",
                        item.id,
                        item.name,
                        item.runtime_mode,
                        item.program.display()
                    )?;
                }
            }
        }
        AcpCommand::Show { id, json } => {
            let item = find(root, id)?;
            if *json {
                writeln!(writer, "{}", serde_json::to_string_pretty(&item)?)?;
            } else {
                writeln!(writer, "ID: {}", item.id)?;
                writeln!(writer, "Name: {}", item.name)?;
                writeln!(writer, "Runtime Mode: {}", item.runtime_mode)?;
                if let Some(version) = &item.managed_version {
                    writeln!(writer, "Managed Version: {version}")?;
                }
                writeln!(writer, "Program: {}", item.program.display())?;
                writeln!(writer, "Arguments: {}", serde_json::to_string(&item.args)?)?;
                if !item.env_from.is_empty() {
                    let mut references: Vec<_> = item.env_from.iter().collect();
                    references.sort();
                    for (child, source) in references {
                        writeln!(writer, "Environment: {child} <- {source}")?;
                    }
                }
            }
        }
        AcpCommand::Add {
            id,
            program,
            name,
            args,
            env_from,
            json,
        } => {
            let resolved = profile::resolve_program(program)?;
            let item = profile::AcpAgentProfile {
                id: id.clone(),
                name: name.clone().unwrap_or_else(|| id.clone()),
                program: resolved,
                args: args.clone(),
                env: HashMap::new(),
                env_from: parse_env_references(env_from)?,
                runtime_mode: profile::RuntimeMode::Managed,
                ..Default::default()
            };
            let item = profile::upsert(root, item)?;
            if *json {
                writeln!(writer, "{}", serde_json::to_string_pretty(&item)?)?;
            } else {
                writeln!(writer, "Configured ACP Agent {} ({}).", item.name, item.id)?;
            }
        }
        AcpCommand::Remove { id, json } => {
            let item = profile::remove(root, id)?;
            if *json {
                writeln!(writer, "{}", serde_json::to_string_pretty(&item)?)?;
            } else {
                writeln!(writer, "Removed ACP Agent {} ({}).", item.name, item.id)?;
            }
        }
        AcpCommand::Runtime { id, mode, json } => {
            let parsed_mode: profile::RuntimeMode = mode.parse()?;
            let mut item = find(root, id)?;
            item.runtime_mode = parsed_mode;
            let item = profile::upsert(root, item)?;
            if *json {
                writeln!(writer, "{}", serde_json::to_string_pretty(&item)?)?;
            } else {
                writeln!(
                    writer,
                    "Set ACP Agent {} ({}) runtime mode to {}.",
                    item.name, item.id, item.runtime_mode
                )?;
            }
        }
        AcpCommand::Update { id, all, json } => {
            let target = match (id.as_deref(), *all) {
                (Some(id), false) => Some(id),
                (None, true) => None,
                (Some(_), true) => bail!("specify either an agent ID or --all, not both"),
                (None, false) => bail!("specify an agent ID or pass --all"),
            };
            let outcomes = crate::acp_agents::fetch_and_update(root, target)?;
            if *json {
                writeln!(writer, "{}", serde_json::to_string_pretty(&outcomes)?)?;
            } else if outcomes.is_empty() {
                writeln!(writer, "No ACP agents configured.")?;
            } else {
                for outcome in outcomes {
                    writeln!(
                        writer,
                        "{}\t{:?}\t{} -> {}",
                        outcome.id,
                        outcome.status,
                        outcome.previous_version.as_deref().unwrap_or("-"),
                        outcome.current_version.as_deref().unwrap_or("-")
                    )?;
                }
            }
        }
        AcpCommand::Rollback { id, json } => {
            let item = crate::acp_agents::rollback(root, id)?;
            if *json {
                writeln!(writer, "{}", serde_json::to_string_pretty(&item)?)?;
            } else {
                writeln!(
                    writer,
                    "Rolled back ACP Agent {} ({}) to version {}.",
                    item.name,
                    item.id,
                    item.managed_version.as_deref().unwrap_or("unversioned")
                )?;
            }
        }
        AcpCommand::Doctor { id, deep, json } => {
            let cwd = std::env::current_dir()?;
            let targets = match id {
                Some(id) => vec![find(root, id)?],
                None => profile::load(root)?,
            };
            let reports: Vec<_> = targets
                .iter()
                .map(|item| teshi_acp::diagnostics::run_doctor(item, cwd.clone(), *deep))
                .collect();
            if *json {
                writeln!(writer, "{}", serde_json::to_string_pretty(&reports)?)?;
            } else if reports.is_empty() {
                writeln!(writer, "No ACP agents configured.")?;
            } else {
                for report in reports {
                    writeln!(
                        writer,
                        "=== {} (mode: {}, active: {} {}) ===",
                        report.agent_id,
                        report.runtime_mode,
                        report.active_source.as_deref().unwrap_or("none"),
                        report.active_version.as_deref().unwrap_or("")
                    )?;
                    for check in &report.checks {
                        writeln!(
                            writer,
                            "  [{}] {}: {}",
                            check.status, check.layer, check.detail
                        )?;
                        if let Some(rec) = &check.recommendation {
                            writeln!(writer, "    -> {rec}")?;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn find(root: &Path, id: &str) -> Result<teshi_acp::profile::AcpAgentProfile> {
    teshi_acp::profile::load(root)?
        .into_iter()
        .find(|item| item.id == id)
        .with_context(|| format!("ACP Agent {id} is not configured"))
}

fn parse_env_references(values: &[String]) -> Result<HashMap<String, String>> {
    let mut references = HashMap::new();
    for value in values {
        let (child, source) = value
            .split_once('=')
            .map_or((value.as_str(), value.as_str()), |(child, source)| {
                (child, source)
            });
        if child.is_empty() || source.is_empty() || child.contains('=') || source.contains('=') {
            bail!("invalid environment reference {value:?}; expected NAME or NAME=SOURCE_ENV");
        }
        if references
            .insert(child.to_string(), source.to_string())
            .is_some()
        {
            bail!("duplicate child environment variable: {child}");
        }
    }
    Ok(references)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::Cli;
    use clap::Parser;

    #[test]
    fn parses_structured_add_command() {
        let cli = Cli::try_parse_from([
            "teshi",
            "acp",
            "add",
            "local",
            "--program",
            "agent",
            "--name",
            "Local Agent",
            "--arg",
            "acp",
            "--arg=--stdio",
            "--env",
            "API_KEY=MY_AGENT_KEY",
        ])
        .unwrap();
        let Some(crate::cli::Command::Acp {
            action: AcpCommand::Add {
                id, args, env_from, ..
            },
        }) = cli.command
        else {
            panic!("expected ACP add command");
        };
        assert_eq!(id, "local");
        assert_eq!(args, ["acp", "--stdio"]);
        assert_eq!(env_from, ["API_KEY=MY_AGENT_KEY"]);
    }

    #[test]
    fn json_output_never_resolves_environment_values() {
        let root = tempfile::tempdir().unwrap();
        let executable = std::env::current_exe().unwrap();
        let action = AcpCommand::Add {
            id: "local".into(),
            program: executable,
            name: Some("Local Agent".into()),
            args: vec!["acp".into()],
            env_from: vec!["API_KEY=VERY_SECRET_HOST_NAME".into()],
            json: true,
        };
        let mut output = Vec::new();
        handle_acp_command_at(&action, root.path(), &mut output).unwrap();
        let text = String::from_utf8(output).unwrap();
        assert!(text.contains("VERY_SECRET_HOST_NAME"));
        assert!(!text.contains("secret-value"));
    }

    #[test]
    fn failed_add_preserves_existing_configuration() {
        let root = tempfile::tempdir().unwrap();
        let path = teshi_acp::profile::config_path(root.path());
        std::fs::write(&path, b"[]").unwrap();
        let before = std::fs::read(&path).unwrap();
        let action = AcpCommand::Add {
            id: "local".into(),
            program: root.path().join("missing-agent"),
            name: None,
            args: vec![],
            env_from: vec![],
            json: false,
        };
        assert!(handle_acp_command_at(&action, root.path(), &mut Vec::new()).is_err());
        assert_eq!(std::fs::read(path).unwrap(), before);
    }

    #[test]
    fn runtime_command_updates_mode_and_rejects_invalid_mode() {
        let root = tempfile::tempdir().unwrap();
        let executable = std::env::current_exe().unwrap();
        handle_acp_command_at(
            &AcpCommand::Add {
                id: "antigravity-acp".into(),
                program: executable,
                name: Some("Google Antigravity".into()),
                args: vec![],
                env_from: vec![],
                json: false,
            },
            root.path(),
            &mut Vec::new(),
        )
        .unwrap();

        let mut output = Vec::new();
        handle_acp_command_at(
            &AcpCommand::Runtime {
                id: "antigravity-acp".into(),
                mode: "system".into(),
                json: true,
            },
            root.path(),
            &mut output,
        )
        .unwrap();
        let updated: teshi_acp::profile::AcpAgentProfile = serde_json::from_slice(&output).unwrap();
        assert_eq!(updated.runtime_mode, teshi_acp::RuntimeMode::System);

        assert!(
            handle_acp_command_at(
                &AcpCommand::Runtime {
                    id: "antigravity-acp".into(),
                    mode: "invalid".into(),
                    json: false,
                },
                root.path(),
                &mut Vec::new(),
            )
            .is_err()
        );
    }
}
