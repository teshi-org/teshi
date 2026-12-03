//! `teshi approval` subcommands.
//!
//! Grants live in `<app_data>/approvals.json` and remember ACP
//! `session/request_permission` decisions for a workspace or a standalone
//! directory.

use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Serialize;
use teshi_engine::approvals::{self, ApprovalFilter, ApprovalGrant, ApprovalScope};

use crate::cli::ApprovalCommand;

/// Runs one `teshi approval` subcommand.
///
/// # Errors
///
/// Returns an error when the store cannot be read or written, a workspace
/// cannot be resolved, or `clear` is invoked without a filter.
pub fn handle_approval_command(action: &ApprovalCommand) -> Result<()> {
    let path = approvals::store_path()?;
    println!("{}", execute_approval_command(action, &path)?);
    Ok(())
}

#[derive(Serialize)]
struct ListJsonEnvelope {
    ok: bool,
    grants: Vec<GrantJson>,
}

#[derive(Serialize)]
struct ClearJsonEnvelope {
    ok: bool,
    removed: usize,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum GrantJson {
    Workspace {
        id: String,
        capability: String,
        created_at: String,
    },
    Workdir {
        path: String,
        capability: String,
        created_at: String,
    },
}

fn execute_approval_command(action: &ApprovalCommand, path: &Path) -> Result<String> {
    match action {
        ApprovalCommand::List {
            workspace,
            workdir,
            json,
        } => {
            let filter = list_filter(path, workspace.as_deref(), workdir.as_deref())?;
            let grants = approvals::list_matching(path, &filter)?;
            if *json {
                let envelope = ListJsonEnvelope {
                    ok: true,
                    grants: grants.iter().map(grant_json).collect(),
                };
                return serde_json::to_string(&envelope).context("serialize approval grants");
            }
            Ok(render_list(&grants))
        }
        ApprovalCommand::Clear {
            workspace,
            workdir,
            all,
            json,
        } => {
            let filter = clear_filter(path, workspace.as_deref(), workdir.as_deref(), *all)?;
            let removed = approvals::clear_matching(path, &filter)?;
            if *json {
                let envelope = ClearJsonEnvelope { ok: true, removed };
                return serde_json::to_string(&envelope).context("serialize approval clear result");
            }
            Ok(format!("Removed {removed} approval grant(s)"))
        }
    }
}

fn list_filter(
    store_path: &Path,
    workspace: Option<&str>,
    workdir: Option<&std::path::Path>,
) -> Result<ApprovalFilter> {
    match (workspace, workdir) {
        (None, None) => Ok(ApprovalFilter::All),
        (Some(reference), None) => approvals::workspace_filter_for_store(store_path, reference),
        (None, Some(path)) => approvals::workdir_filter(path),
        (Some(_), Some(_)) => bail!("pass only one of --workspace or --workdir"),
    }
}

fn clear_filter(
    store_path: &Path,
    workspace: Option<&str>,
    workdir: Option<&std::path::Path>,
    all: bool,
) -> Result<ApprovalFilter> {
    match (workspace, workdir, all) {
        (None, None, true) => Ok(ApprovalFilter::All),
        (Some(reference), None, false) => {
            approvals::workspace_filter_for_store(store_path, reference)
        }
        (None, Some(path), false) => approvals::workdir_filter(path),
        (Some(_), _, true) | (_, Some(_), true) => {
            bail!("--all cannot be combined with --workspace or --workdir")
        }
        _ => bail!("pass --workspace, --workdir, or --all"),
    }
}

fn render_list(grants: &[ApprovalGrant]) -> String {
    if grants.is_empty() {
        return "No remembered ACP permission grants".to_owned();
    }
    grants
        .iter()
        .map(|grant| match &grant.scope {
            ApprovalScope::Workspace { id } => {
                format!(
                    "workspace\t{id}\t{}\t{}",
                    grant.capability, grant.created_at
                )
            }
            ApprovalScope::Workdir { path } => format!(
                "workdir\t{}\t{}\t{}",
                path.display(),
                grant.capability,
                grant.created_at
            ),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn grant_json(grant: &ApprovalGrant) -> GrantJson {
    match &grant.scope {
        ApprovalScope::Workspace { id } => GrantJson::Workspace {
            id: id.clone(),
            capability: grant.capability.clone(),
            created_at: grant.created_at.clone(),
        },
        ApprovalScope::Workdir { path } => GrantJson::Workdir {
            path: path.to_string_lossy().into_owned(),
            capability: grant.capability.clone(),
            created_at: grant.created_at.clone(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use teshi_engine::approvals::{ACP_PERMISSION, ApprovalScope};

    #[test]
    fn list_and_clear_round_trip() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("approvals.json");
        teshi_engine::approvals::remember(
            &path,
            ApprovalScope::Workspace { id: "ws-1".into() },
            ACP_PERMISSION,
        )
        .unwrap();

        let listed = execute_approval_command(
            &ApprovalCommand::List {
                workspace: None,
                workdir: None,
                json: true,
            },
            &path,
        )
        .unwrap();
        let json: serde_json::Value = serde_json::from_str(&listed).unwrap();
        assert_eq!(json["grants"].as_array().unwrap().len(), 1);

        let cleared = execute_approval_command(
            &ApprovalCommand::Clear {
                workspace: None,
                workdir: None,
                all: true,
                json: true,
            },
            &path,
        )
        .unwrap();
        let json: serde_json::Value = serde_json::from_str(&cleared).unwrap();
        assert_eq!(json["removed"], 1);
        assert!(
            execute_approval_command(
                &ApprovalCommand::List {
                    workspace: None,
                    workdir: None,
                    json: false,
                },
                &path,
            )
            .unwrap()
            .contains("No remembered")
        );
    }

    #[test]
    fn clear_without_filter_is_rejected() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("approvals.json");
        let error = execute_approval_command(
            &ApprovalCommand::Clear {
                workspace: None,
                workdir: None,
                all: false,
                json: false,
            },
            &path,
        )
        .unwrap_err();
        assert!(error.to_string().contains("--all"), "{error}");
    }

    #[test]
    fn workdir_filter_lists_only_that_directory() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("approvals.json");
        let folder = root.path().join("proj");
        std::fs::create_dir_all(&folder).unwrap();
        teshi_engine::approvals::remember(
            &path,
            ApprovalScope::Workdir {
                path: folder.clone(),
            },
            ACP_PERMISSION,
        )
        .unwrap();
        teshi_engine::approvals::remember(
            &path,
            ApprovalScope::Workspace { id: "other".into() },
            ACP_PERMISSION,
        )
        .unwrap();
        let listed = execute_approval_command(
            &ApprovalCommand::List {
                workspace: None,
                workdir: Some(folder),
                json: true,
            },
            &path,
        )
        .unwrap();
        let json: serde_json::Value = serde_json::from_str(&listed).unwrap();
        assert_eq!(json["grants"].as_array().unwrap().len(), 1);
        assert_eq!(json["grants"][0]["kind"], "workdir");
    }

    #[test]
    fn clear_rejects_all_combined_with_workspace_or_workdir() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("approvals.json");
        let error = execute_approval_command(
            &ApprovalCommand::Clear {
                workspace: Some("ws-1".into()),
                workdir: None,
                all: true,
                json: false,
            },
            &path,
        )
        .unwrap_err();
        assert!(error.to_string().contains("--all"), "{error}");
    }
}
