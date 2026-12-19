use anyhow::{Context, Result};
use clap::Parser;

mod internal_broker;

#[derive(Debug, Parser)]
#[command(name = "teshi web", disable_version_flag = true)]
struct WebCommand {
    /// Launch the personal assistant independently of a project
    #[arg(long, conflicts_with_all = ["project", "port", "host", "start_embedded"])]
    agent: bool,
    #[command(flatten)]
    options: teshi_daemon::WebOptions,
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();

    if args.get(1).is_some_and(|arg| arg == "--update-identity") {
        println!(
            "{}",
            serde_json::to_string(&teshi_core::version::build_identity())?
        );
        return Ok(());
    }
    if args
        .get(1)
        .is_some_and(|arg| arg == "--browser-broker-internal")
    {
        let options = internal_broker::InternalBrokerOptions::parse(
            std::iter::once(args[0].clone()).chain(args.iter().skip(2).cloned()),
        )?;
        let runtime = tokio::runtime::Runtime::new().context("create tokio runtime")?;
        return runtime.block_on(internal_broker::run(options));
    }
    let _update_participant = if teshi_update::transaction::registers_install_participant(&args) {
        teshi_update::transaction::participate(&std::env::current_exe()?)?
    } else {
        None
    };

    if args.iter().any(|arg| arg == "--agent-daemon-internal") {
        let options = teshi_agent_daemon::AgentDaemonInternalOptions::parse_from(args);
        let runtime = tokio::runtime::Runtime::new().context("create tokio runtime")?;
        return runtime.block_on(teshi_agent_daemon::run_agent_daemon_internal(options));
    }

    if args.iter().any(|arg| arg == "--daemon-internal") {
        let options = teshi_daemon::DaemonInternalOptions::parse_from(args);
        let runtime = tokio::runtime::Runtime::new().context("create tokio runtime")?;
        return runtime.block_on(teshi_daemon::run_daemon_internal(options));
    }

    if args.get(1).is_some_and(|arg| arg == "web") {
        let forwarded = std::iter::once("teshi web".to_owned()).chain(args.into_iter().skip(2));
        let command = WebCommand::parse_from(forwarded);
        if command.agent {
            return teshi_tui::launch_agent_web(command.options.dist, command.options.no_open);
        }
        let runtime = tokio::runtime::Runtime::new().context("create tokio runtime")?;
        return runtime.block_on(teshi_daemon::run_client(command.options));
    }

    match teshi_tui::run() {
        // Blocked-only runs get a dedicated exit code so CI can tell an
        // unavailable target apart from a failing assertion.
        Err(error) if error.is::<teshi_tui::RunBlocked>() => {
            eprintln!("Error: {error}");
            drop(_update_participant);
            std::process::exit(teshi_tui::RUN_BLOCKED_EXIT_CODE);
        }
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_agent_is_independent_of_project_options() {
        let agent =
            WebCommand::try_parse_from(["web", "--agent", "--dist", "dist", "--no-open"]).unwrap();
        assert!(agent.agent && agent.options.no_open);
        assert!(WebCommand::try_parse_from(["web", "--agent", "--project", "."]).is_err());
        assert!(WebCommand::try_parse_from(["web", "--agent", "--host", "0.0.0.0"]).is_err());
        let project = WebCommand::try_parse_from(["web", "--project", "."]).unwrap();
        assert!(!project.agent);
    }
}
