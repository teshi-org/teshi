//! User-level workspace registry.
//!
//! A workspace groups one or more directories that share requirement
//! links, test points, and generated state. Grouping is keyed by the
//! normalized directory path, so a workspace spans repositories and plain
//! directories alike; nothing here depends on git metadata or on
//! `.teshi/project.json` being present in a directory.

pub mod config;
pub mod paths;
pub mod worktree;

pub use config::{InitReport, WorkspaceConfig};
pub use paths::{
    comparable_path, expand_user_path, normalize_literal_path, path_matches, paths_overlap,
    require_existing_dir, resolve_workspace_paths, ResolvedWorkspacePaths,
};

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::app_data::app_data_dir;
use crate::fs_util::{
    try_with_exclusive_lock, with_exclusive_lock, with_shared_lock, write_json_unlocked,
};

/// Environment override for the user-level workspaces directory.
pub const WORKSPACES_DIR_ENV: &str = "TESHI_WORKSPACES_DIR";

/// Port base of the first workspace; directory ports are `base + slot`.
///
/// It sits above `teshi web`'s default port (20253) so no directory claims it.
pub const DEFAULT_PORT_BASE: u16 = 20_300;

/// Ports reserved per workspace; also the maximum number of directory slots.
///
/// Each workspace owns `[port_base, port_base + PORT_BLOCK_SIZE)`, so directories
/// in different workspaces never share a port.
pub const PORT_BLOCK_SIZE: u16 = 100;

/// Registry schema version written to [`WorkspaceRegistry::version`].
pub const REGISTRY_VERSION: u32 = 1;

/// Display names reserved for the unnamed / unscoped workspace view.
pub const RESERVED_WORKSPACE_NAMES: &[&str] = &["Unspecified", "未指定"];

const REGISTRY_FILE: &str = "index.json";

fn revision_is_zero(value: &u64) -> bool {
    *value == 0
}

/// All workspaces known to this user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceRegistry {
    /// Schema version of the on-disk file.
    pub version: u32,
    /// Workspaces in creation order.
    #[serde(default)]
    pub workspaces: Vec<Workspace>,
}

impl Default for WorkspaceRegistry {
    fn default() -> Self {
        Self {
            version: REGISTRY_VERSION,
            workspaces: Vec::new(),
        }
    }
}

/// A named group of directories sharing one project identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    /// Stable workspace identity, independent of name and paths.
    pub id: String,
    /// Display name, unique within the registry.
    pub name: String,
    /// Requirement-library project identity shared by all directories.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// Base port; a directory listens on `port_base + slot`.
    pub port_base: u16,
    /// Build directory shared by every workspace directory, injected as `CARGO_TARGET_DIR`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_dir: Option<PathBuf>,
    /// RFC 3339 creation timestamp.
    pub created_at: String,
    /// RFC 3339 timestamp of the last open or switch, used for picker sorting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<String>,
    /// Optimistic-lock version; incremented on definition changes, not on
    /// [`touch_last_used`].
    #[serde(default, skip_serializing_if = "revision_is_zero")]
    pub revision: u64,
    /// Directories in registration order. The first directory is primary.
    pub members: Vec<WorkspaceMember>,
    /// Reference directories (docs, specs, related source) attached as extra
    /// context for agents.
    ///
    /// They are not workspace directories, do not receive `workspace.toml` initialization,
    /// and are not scanned for `.feature` files. They are intended to be
    /// read-only (advised in system prompts), though ACP `additionalDirectories`
    /// has no wire-level read-only enforcement and write boundaries depend on
    /// the external ACP agent and permission policy.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reference_dirs: Vec<ReferenceDir>,
}

/// A reference directory attached to a workspace as extra agent context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReferenceDir {
    /// Normalized absolute path, retained even if the directory later goes missing.
    pub path: PathBuf,
    /// Optional alias; defaults to the directory name when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl ReferenceDir {
    /// Label shown in CLI and TUI listings.
    #[must_use]
    pub fn display_label(&self) -> String {
        self.label
            .as_deref()
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                self.path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| self.path.display().to_string())
            })
    }
}

impl Workspace {
    /// Finds a directory whose registered path is `path`.
    ///
    /// Missing directories still match by normalized literal path so a
    /// deleted checkout can be archived or the workspace deleted.
    #[must_use]
    pub fn member_for_path(&self, path: &Path) -> Option<&WorkspaceMember> {
        self.members
            .iter()
            .find(|member| path_matches(path, &member.path))
    }

    /// Finds a reference directory by stored path, query path, or label.
    #[must_use]
    pub fn reference_dir_for(&self, path_or_label: &str) -> Option<&ReferenceDir> {
        let trimmed = path_or_label.trim();
        if trimmed.is_empty() {
            return None;
        }
        let exact = self.reference_dirs.iter().find(|reference| {
            reference
                .label
                .as_deref()
                .is_some_and(|label| label == trimmed)
                || path_matches(Path::new(trimmed), &reference.path)
        });
        if exact.is_some() {
            return exact;
        }
        let mut by_display = self
            .reference_dirs
            .iter()
            .filter(|reference| reference.display_label() == trimmed);
        let first = by_display.next()?;
        by_display.next().is_none().then_some(first)
    }

    /// Lowest free slot, so archived directories' ports are reused before the
    /// block runs out.
    fn next_slot(&self) -> Result<u16> {
        (0..PORT_BLOCK_SIZE)
            .find(|slot| self.members.iter().all(|member| member.slot != *slot))
            .with_context(|| {
                format!(
                    "workspace '{}' already has {PORT_BLOCK_SIZE} directories",
                    self.name
                )
            })
    }
}

/// Lowest port block not used by any workspace.
fn next_port_base(registry: &WorkspaceRegistry) -> Result<u16> {
    (0u32..)
        .map(|block| u32::from(DEFAULT_PORT_BASE) + block * u32::from(PORT_BLOCK_SIZE))
        .take_while(|base| base + u32::from(PORT_BLOCK_SIZE) <= u32::from(u16::MAX) + 1)
        .filter_map(|base| u16::try_from(base).ok())
        .find(|base| {
            registry
                .workspaces
                .iter()
                .all(|workspace| workspace.port_base != *base)
        })
        .context("no free port block left for a new workspace")
}

/// One directory belonging to a workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceMember {
    /// Display name, unique within the workspace.
    pub name: String,
    /// Absolute normalized directory path.
    pub path: PathBuf,
    /// Checked-out branch, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Port slot inside the workspace.
    pub slot: u16,
}

/// Resolves the user-level directory holding the registry.
///
/// Priority: explicit override, then [`WORKSPACES_DIR_ENV`], then
/// `<app data>/workspaces`. The directory is not created here.
///
/// # Errors
///
/// Returns an error when the app data directory cannot be resolved.
pub fn workspaces_dir(override_dir: Option<&Path>) -> Result<PathBuf> {
    if let Some(dir) = override_dir.filter(|dir| !dir.as_os_str().is_empty()) {
        return paths::absolute(dir);
    }
    if let Some(raw) = std::env::var_os(WORKSPACES_DIR_ENV) {
        let trimmed = raw.to_string_lossy().trim().to_owned();
        if !trimmed.is_empty() {
            return paths::absolute(Path::new(&trimmed));
        }
    }
    Ok(app_data_dir()?.join("workspaces"))
}

/// Reads the registry, returning an empty one when the file is absent.
///
/// # Errors
///
/// Returns an error when the file exists but cannot be read or parsed.
pub fn load_registry(workspaces_root: &Path) -> Result<WorkspaceRegistry> {
    let path = registry_path(workspaces_root);
    if let Err(error) = std::fs::symlink_metadata(&path) {
        if error.kind() == std::io::ErrorKind::NotFound {
            return Ok(WorkspaceRegistry::default());
        }
    }
    with_shared_lock(&path, || read_registry_unlocked(&path))
}

/// Replaces the registry file under an exclusive lock.
///
/// # Errors
///
/// Returns an error when the lock cannot be taken or the file cannot be written.
pub fn save_registry(workspaces_root: &Path, registry: &WorkspaceRegistry) -> Result<()> {
    let path = registry_path(workspaces_root);
    with_exclusive_lock(&path, || write_json_unlocked(&path, registry))
}

/// Creates a workspace owning `dirs`.
///
/// Member names are derived from directory names and de-duplicated with a
/// numeric suffix; slots are assigned from zero. Every directory must exist and
/// must not already belong to another workspace.
///
/// # Errors
///
/// Returns an error for an empty or duplicate name, an empty directory list, a
/// missing or non-directory path, a directory owned by another workspace, an
/// exhausted port range, or a failed registry write.
pub fn create_workspace(workspaces_root: &Path, name: &str, dirs: &[PathBuf]) -> Result<Workspace> {
    create_workspace_with_target(workspaces_root, name, dirs, None)
}

/// Creates a workspace with an explicit shared build directory.
///
/// When the first directory is a Cargo project, `target_dir` defaults to
/// `<first directory>/target` so parallel directories reuse one dependency build
/// instead of paying a cold compile each. Other workspaces get no default.
///
/// # Errors
///
/// Same as [`create_workspace`].
pub fn create_workspace_with_target(
    workspaces_root: &Path,
    name: &str,
    dirs: &[PathBuf],
    target_dir: Option<PathBuf>,
) -> Result<Workspace> {
    let name = name.trim();
    if name.is_empty() {
        bail!("workspace name must not be empty");
    }
    ensure_name_allowed(name)?;
    if dirs.is_empty() {
        bail!("workspace needs at least one --dir");
    }
    let normalized: Vec<PathBuf> = dirs
        .iter()
        .map(|dir| normalize_existing_dir(dir))
        .collect::<Result<_>>()?;
    for (index, left) in normalized.iter().enumerate() {
        for right in &normalized[index + 1..] {
            if path_matches(left, right) {
                bail!("duplicate workspace directory: {}", right.display());
            }
        }
    }
    // Agents run from other directories, so a relative build path would point
    // somewhere different for each of them.
    let target_dir = target_dir.as_deref().map(paths::absolute).transpose()?;

    let project_id = normalized
        .iter()
        .find_map(|dir| project_id_from_member(dir))
        .or_else(|| Some(uuid::Uuid::new_v4().to_string()));

    let workspace = update_registry(workspaces_root, |registry| {
        ensure_name_available(registry, name)?;
        for dir in &normalized {
            ensure_unclaimed(registry, dir)?;
        }
        let created_at = chrono::Utc::now().to_rfc3339();
        let mut workspace = Workspace {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.to_owned(),
            project_id: project_id.clone(),
            port_base: next_port_base(registry)?,
            target_dir: target_dir.or_else(|| default_target_dir(&normalized)),
            created_at: created_at.clone(),
            last_used_at: Some(created_at),
            revision: 0,
            members: Vec::new(),
            reference_dirs: Vec::new(),
        };
        for dir in &normalized {
            workspace.push_member(dir.clone())?;
        }
        registry.workspaces.push(workspace.clone());
        Ok(workspace)
    })?;
    config::ensure_config(workspaces_root, &workspace.id)?;
    Ok(workspace)
}

/// Adds `dir` to an existing workspace.
///
/// `reference` matches a workspace id or name; when omitted and the registry
/// holds exactly one workspace, that workspace is used.
///
/// # Errors
///
/// Returns an error when the directory is missing or already registered, when
/// the reference is unknown or ambiguous, or when the registry write fails.
pub fn attach_member(
    workspaces_root: &Path,
    reference: Option<&str>,
    dir: &Path,
) -> Result<Workspace> {
    let normalized = normalize_existing_dir(dir)?;

    update_registry(workspaces_root, |registry| {
        ensure_unclaimed(registry, &normalized)?;
        let index = selected_workspace_index(registry, reference)?;
        let workspace = &mut registry.workspaces[index];
        ensure_member_not_overlapping_refs(workspace, &normalized)?;
        workspace.push_member(normalized.clone())?;
        bump_revision(workspace);
        Ok(workspace.clone())
    })
}

/// Outcome of [`create_worktree_member`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeMember {
    /// Workspace that owns the new directory.
    pub workspace: Workspace,
    /// The new directory, with its branch already recorded.
    pub member: WorkspaceMember,
    /// Whether this call created the workspace because none owned `dir`.
    pub workspace_created: bool,
}

/// Creates a linked git worktree and registers it as a workspace directory.
///
/// `dir` may be any directory inside the repository. When no workspace owns
/// `dir`, a workspace named after it is created with `dir` and the new worktree
/// as its two directories, so a caller that already runs inside a project does not
/// have to register one first. A registration failure removes the worktree and
/// its new branch again, leaving the repository as it was.
///
/// # Errors
///
/// Returns an error when `dir` is not inside a repository, `branch` is empty,
/// `path` already exists, `git worktree add` fails, or the registry write fails.
pub fn create_worktree_member(
    workspaces_root: &Path,
    dir: &Path,
    branch: &str,
    path: &Path,
    base: Option<&str>,
) -> Result<WorktreeMember> {
    if branch.trim().is_empty() {
        bail!("branch name must not be empty");
    }
    if path.exists() {
        bail!("worktree path already exists: {}", path.display());
    }
    let repo = worktree::repo_root(dir)
        .with_context(|| format!("{} is not inside a git repository", dir.display()))?;
    let existing = workspace_for_path(&load_registry(workspaces_root)?, dir).cloned();

    let created = worktree::add_worktree(&repo, branch, path, base)?;
    let registered = match existing {
        Some(workspace) => attach_member(workspaces_root, Some(&workspace.id), &created)
            .map(|workspace| (workspace, false)),
        None => create_workspace_around(workspaces_root, dir, &created)
            .map(|workspace| (workspace, true)),
    };
    let (workspace, workspace_created) = match registered {
        Ok(value) => value,
        Err(error) => {
            if let Err(cleanup) = worktree::discard_worktree(&repo, &created, branch) {
                bail!(
                    "{error:#}; removing the new worktree {} also failed: {cleanup:#}",
                    created.display()
                );
            }
            return Err(error);
        }
    };
    let member = workspace
        .member_for_path(&created)
        .with_context(|| format!("{} was not registered as a directory", created.display()))?
        .clone();
    Ok(WorktreeMember {
        workspace,
        member,
        workspace_created,
    })
}

/// Creates a workspace holding `dir` and the worktree just made from it.
///
/// The name follows `dir` because it is the directory the caller already works
/// in; an existing name is suffixed instead of failing the request.
fn create_workspace_around(
    workspaces_root: &Path,
    dir: &Path,
    worktree: &Path,
) -> Result<Workspace> {
    let registry = load_registry(workspaces_root)?;
    let base = dir
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty() && !is_reserved_workspace_name(name))
        .unwrap_or_else(|| "workspace".to_owned());
    let mut name = base.clone();
    let mut suffix = 2;
    while is_reserved_workspace_name(&name)
        || registry
            .workspaces
            .iter()
            .any(|workspace| names_equal(&workspace.name, &name))
    {
        name = format!("{base}-{suffix}");
        suffix += 1;
    }
    create_workspace(
        workspaces_root,
        &name,
        &[dir.to_path_buf(), worktree.to_path_buf()],
    )
}

/// Finds a workspace containing `path`.
///
/// A missing directory still matches when `path` normalizes to the
/// stored path, so a deleted checkout does not hide the workspace.
#[must_use]
pub fn workspace_for_path<'a>(
    registry: &'a WorkspaceRegistry,
    path: &Path,
) -> Option<&'a Workspace> {
    registry
        .workspaces
        .iter()
        .find(|workspace| workspace.member_for_path(path).is_some())
}

/// Outcome of [`archive_member`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveReport {
    /// Workspace the member belonged to, after removal.
    pub workspace: Workspace,
    /// Removed member record.
    pub member: WorkspaceMember,
    /// Whether `git worktree remove` deleted the directory.
    pub worktree_removed: bool,
    /// Whether the shared build directory lived inside the removed worktree
    /// and was therefore unset.
    pub target_dir_cleared: bool,
}

/// Removes a member from a workspace.
///
/// Linked git worktrees are deleted with `git worktree remove`, which keeps the
/// branch; plain directories are only unregistered. A dirty worktree, or one
/// whose state cannot be determined, is refused unless `force` is set. So is a
/// worktree containing the shared build directory; with `force` it is removed
/// and the workspace's `target_dir` is cleared. The last member cannot be
/// archived.
///
/// # Errors
///
/// Returns an error for an unknown workspace or directory, an attempt to archive the
/// last directory, a dirty worktree or one holding the shared build directory
/// without `force`, a failed `git worktree remove`, or a failed registry write.
pub fn archive_member(
    workspaces_root: &Path,
    workspace_ref: Option<&str>,
    member_ref: &str,
    force: bool,
) -> Result<ArchiveReport> {
    // The whole check-remove-unregister sequence holds the registry lock so a
    // concurrent attach or archive cannot observe a half-archived member.
    update_registry(workspaces_root, |registry| {
        let index = selected_workspace_index(registry, workspace_ref)?;
        let workspace = &mut registry.workspaces[index];
        let member = find_member(workspace, member_ref)
            .with_context(|| format!("unknown directory '{member_ref}'"))?
            .clone();
        if workspace.members.len() <= 1 {
            bail!(
                "workspace '{}' has only one directory; archiving it would empty the workspace",
                workspace.name
            );
        }

        let linked = worktree::linked_worktree_common_dir(&member.path).is_some();
        // `git status` ignores ignored files, but `git worktree remove` deletes
        // them, so a shared build directory inside the worktree would vanish
        // for every directory without the dirty check noticing.
        let holds_target_dir = linked
            && workspace
                .target_dir
                .as_deref()
                .is_some_and(|target| is_within(target, &member.path));
        if linked {
            // An undeterminable state counts as dirty: deleting the directory
            // is irreversible, so only an explicit --force may skip the check.
            if !force && worktree::is_dirty(&member.path) != Some(false) {
                bail!(
                    "{} has uncommitted changes or its state is unknown; commit them or pass --force",
                    member.path.display()
                );
            }
            if !force && holds_target_dir {
                bail!(
                    "{} holds the workspace's shared build directory, which removing the worktree \
                     would delete; pass --force to remove it and clear the shared build directory",
                    member.path.display()
                );
            }
            worktree::remove_worktree(&member.path, force)?;
        }
        if holds_target_dir {
            workspace.target_dir = None;
        }

        workspace.members.retain(|other| other.path != member.path);
        bump_revision(workspace);
        Ok(ArchiveReport {
            workspace: workspace.clone(),
            member,
            worktree_removed: linked,
            target_dir_cleared: holds_target_dir,
        })
    })
}

/// Finds a member by display name or by path.
#[must_use]
pub fn find_member<'a>(workspace: &'a Workspace, reference: &str) -> Option<&'a WorkspaceMember> {
    let path = Path::new(reference);
    workspace
        .members
        .iter()
        .find(|member| member.name == reference || path_matches(path, &member.path))
}

/// Finds a workspace by exact id or exact display name.
///
/// User-facing commands should call [`resolve_workspace_ref`], which also
/// accepts a unique id prefix and matches names case-insensitively.
#[must_use]
pub fn find_workspace<'a>(
    registry: &'a WorkspaceRegistry,
    reference: &str,
) -> Option<&'a Workspace> {
    registry
        .workspaces
        .iter()
        .find(|workspace| workspace.id == reference || workspace.name == reference)
}

/// Resolves a user-supplied workspace reference.
///
/// Lookup order: full id, case-insensitive unique name, unique id prefix.
///
/// # Errors
///
/// Returns an error when the reference is empty, unknown, or ambiguous.
pub fn resolve_workspace_ref<'a>(
    registry: &'a WorkspaceRegistry,
    reference: &str,
) -> Result<&'a Workspace> {
    let index = resolve_workspace_index(registry, reference)?;
    Ok(&registry.workspaces[index])
}

/// Index of the workspace identified by [`resolve_workspace_ref`].
///
/// # Errors
///
/// Same as [`resolve_workspace_ref`].
pub fn resolve_workspace_index(registry: &WorkspaceRegistry, reference: &str) -> Result<usize> {
    let reference = reference.trim();
    if reference.is_empty() {
        bail!("workspace reference must not be empty");
    }
    if let Some(index) = registry
        .workspaces
        .iter()
        .position(|workspace| workspace.id == reference)
    {
        return Ok(index);
    }
    let name_matches: Vec<usize> = registry
        .workspaces
        .iter()
        .enumerate()
        .filter(|(_, workspace)| names_equal(&workspace.name, reference))
        .map(|(index, _)| index)
        .collect();
    match name_matches.as_slice() {
        [index] => return Ok(*index),
        [] => {}
        _ => bail!("workspace name '{reference}' is ambiguous"),
    }
    let prefix_matches: Vec<usize> = registry
        .workspaces
        .iter()
        .enumerate()
        .filter(|(_, workspace)| workspace.id.starts_with(reference))
        .map(|(index, _)| index)
        .collect();
    match prefix_matches.as_slice() {
        [index] => Ok(*index),
        [] => bail!("unknown workspace '{reference}'"),
        _ => bail!("workspace id prefix '{reference}' is ambiguous"),
    }
}

/// Renames a workspace.
///
/// Names are unique ignoring ASCII case. [`RESERVED_WORKSPACE_NAMES`] cannot
/// be used. `expected_revision` rejects a stale editor snapshot.
///
/// # Errors
///
/// Returns an error for an unknown reference, a reserved or duplicate name, a
/// revision mismatch, or a failed registry write.
pub fn rename_workspace(
    workspaces_root: &Path,
    workspace_ref: &str,
    new_name: &str,
    expected_revision: Option<u64>,
) -> Result<Workspace> {
    let new_name = new_name.trim();
    if new_name.is_empty() {
        bail!("workspace name must not be empty");
    }
    ensure_name_allowed(new_name)?;
    update_registry(workspaces_root, |registry| {
        let index = resolve_workspace_index(registry, workspace_ref)?;
        ensure_revision(&registry.workspaces[index], expected_revision)?;
        let current_id = registry.workspaces[index].id.clone();
        if registry
            .workspaces
            .iter()
            .any(|workspace| workspace.id != current_id && names_equal(&workspace.name, new_name))
        {
            bail!("workspace '{new_name}' already exists");
        }
        let workspace = &mut registry.workspaces[index];
        workspace.name = new_name.to_owned();
        bump_revision(workspace);
        Ok(workspace.clone())
    })
}

/// Removes a workspace from the registry.
///
/// Member directories and saved chat sessions stay on disk. The workspace
/// state directory under `workspaces_root/<id>` (including `workspace.toml` and
/// shared `testpoints/`) is removed when safe to delete, and any remembered ACP
/// approval grants scoped to this workspace are cleared when operating on the
/// active user registry.
///
/// # Errors
///
/// Returns an error for an unknown reference, a revision mismatch, or a failed
/// registry write.
pub fn delete_workspace(
    workspaces_root: &Path,
    workspace_ref: &str,
    expected_revision: Option<u64>,
) -> Result<Workspace> {
    let workspace = update_registry(workspaces_root, |registry| {
        let index = resolve_workspace_index(registry, workspace_ref)?;
        ensure_revision(&registry.workspaces[index], expected_revision)?;
        Ok(registry.workspaces.remove(index))
    })?;
    if is_safe_workspace_id(&workspace.id) {
        let state_dir = workspaces_root.join(&workspace.id);
        if state_dir.parent() == Some(workspaces_root)
            && std::fs::symlink_metadata(&state_dir)
                .is_ok_and(|meta| !meta.file_type().is_symlink() && meta.is_dir())
        {
            let _ = std::fs::remove_dir_all(&state_dir);
        }
    }
    if workspaces_dir(None)
        .ok()
        .is_some_and(|default_root| path_matches(workspaces_root, &default_root))
    {
        if let Ok(approvals_path) = crate::approvals::store_path() {
            let _ = crate::approvals::clear_matching(
                &approvals_path,
                &crate::approvals::ApprovalFilter::Workspace(workspace.id.clone()),
            );
        }
    }
    Ok(workspace)
}

/// Adds a reference directory (extra context) to a workspace.
///
/// Reference directories are intended as read-only context (advised in system
/// prompts) and are never initialized from `workspace.toml` or scanned for
/// features. When forwarded via ACP `additionalDirectories`, enforcement of
/// read-only access depends on the external ACP agent and permission policy.
///
/// The directory must exist. It may not overlap this workspace's members or
/// other reference directories, and explicit labels must be unique within the
/// workspace. The same path may be referenced by several workspaces.
///
/// # Errors
///
/// Returns an error for a missing path, an overlap, a duplicate label, an
/// unknown workspace, a revision mismatch, or a failed registry write.
pub fn add_reference_dir(
    workspaces_root: &Path,
    workspace_ref: Option<&str>,
    path: &Path,
    label: Option<&str>,
    expected_revision: Option<u64>,
) -> Result<Workspace> {
    let normalized = normalize_existing_dir(path)?;
    let label = label
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    update_registry(workspaces_root, |registry| {
        let index = selected_workspace_index(registry, workspace_ref)?;
        let workspace = &mut registry.workspaces[index];
        ensure_revision(workspace, expected_revision)?;
        ensure_reference_not_overlapping(workspace, &normalized)?;
        if let Some(ref new_label) = label {
            if workspace.reference_dirs.iter().any(|reference| {
                reference
                    .label
                    .as_deref()
                    .is_some_and(|existing| existing == new_label)
            }) {
                bail!("reference directory label '{new_label}' already exists");
            }
        }
        workspace.reference_dirs.push(ReferenceDir {
            path: normalized.clone(),
            label,
        });
        bump_revision(workspace);
        Ok(workspace.clone())
    })
}

/// Removes a reference directory by path or label.
///
/// # Errors
///
/// Returns an error when the workspace or reference cannot be resolved, the
/// selector is empty or ambiguous, the revision does not match, or the
/// registry cannot be written.
pub fn remove_reference_dir(
    workspaces_root: &Path,
    workspace_ref: Option<&str>,
    path_or_label: &str,
    expected_revision: Option<u64>,
) -> Result<Workspace> {
    let trimmed = path_or_label.trim();
    if trimmed.is_empty() {
        bail!("reference directory path or label must not be empty");
    }
    update_registry(workspaces_root, |registry| {
        let index = selected_workspace_index(registry, workspace_ref)?;
        let workspace = &mut registry.workspaces[index];
        ensure_revision(workspace, expected_revision)?;
        let exact_matches: Vec<usize> = workspace
            .reference_dirs
            .iter()
            .enumerate()
            .filter_map(|(pos, reference)| {
                let matched = reference
                    .label
                    .as_deref()
                    .is_some_and(|label| label == trimmed)
                    || path_matches(Path::new(trimmed), &reference.path);
                matched.then_some(pos)
            })
            .collect();
        let position = match exact_matches.as_slice() {
            [only] => *only,
            [_, ..] => bail!(
                "reference directory '{path_or_label}' is ambiguous; pass its full path instead"
            ),
            [] => {
                let display_matches: Vec<usize> = workspace
                    .reference_dirs
                    .iter()
                    .enumerate()
                    .filter_map(|(pos, reference)| {
                        (reference.display_label() == trimmed).then_some(pos)
                    })
                    .collect();
                match display_matches.as_slice() {
                    [only] => *only,
                    [_, ..] => bail!(
                        "reference directory '{path_or_label}' is ambiguous; pass its full path instead"
                    ),
                    [] => bail!("unknown reference directory '{path_or_label}'"),
                }
            }
        };
        workspace.reference_dirs.remove(position);
        bump_revision(workspace);
        Ok(workspace.clone())
    })
}

/// Removes a reference directory by its path (supports non-UTF-8 paths and
/// avoids label collisions).
///
/// # Errors
///
/// Returns an error when the workspace or reference cannot be resolved, the
/// path is empty, the revision does not match, or the registry cannot be written.
pub fn remove_reference_dir_by_path(
    workspaces_root: &Path,
    workspace_ref: Option<&str>,
    path: &Path,
    expected_revision: Option<u64>,
) -> Result<Workspace> {
    if path.as_os_str().is_empty() {
        bail!("reference directory path must not be empty");
    }
    update_registry(workspaces_root, |registry| {
        let index = selected_workspace_index(registry, workspace_ref)?;
        let workspace = &mut registry.workspaces[index];
        ensure_revision(workspace, expected_revision)?;
        let Some(position) = workspace
            .reference_dirs
            .iter()
            .position(|reference| path_matches(path, &reference.path))
        else {
            bail!("unknown reference directory '{}'", path.display());
        };
        workspace.reference_dirs.remove(position);
        bump_revision(workspace);
        Ok(workspace.clone())
    })
}

/// Records that `workspace_id` was opened or switched to.
///
/// Best-effort: a contended registry lock is a no-op so TUI exit and project
/// switches never wait on this write. Does not increment [`Workspace::revision`].
///
/// # Errors
///
/// Returns an error only when the lock is acquired and the registry cannot be
/// read or written.
pub fn touch_last_used(workspaces_root: &Path, workspace_id: &str) -> Result<()> {
    let path = registry_path(workspaces_root);
    let now = chrono::Utc::now().to_rfc3339();
    match try_with_exclusive_lock(&path, || {
        let mut registry = read_registry_unlocked(&path)?;
        if registry.version > REGISTRY_VERSION {
            return Ok(());
        }
        let Some(workspace) = registry
            .workspaces
            .iter_mut()
            .find(|workspace| workspace.id == workspace_id)
        else {
            return Ok(());
        };
        workspace.last_used_at = Some(now.clone());
        write_json_unlocked(&path, &registry)?;
        Ok(())
    }) {
        Ok(None) | Ok(Some(())) => Ok(()),
        Err(error) => Err(error),
    }
}

/// Launch directory for `teshi --workspace`.
///
/// # Errors
///
/// Returns an error when the workspace has no directories or the primary
/// directory is missing.
pub fn launch_dir(workspace: &Workspace) -> Result<PathBuf> {
    let Some(primary) = workspace.members.first() else {
        bail!("workspace '{}' has no directories", workspace.name);
    };
    if !primary.path.is_dir() {
        bail!(
            "workspace '{}' primary directory is missing: {}",
            workspace.name,
            primary.path.display()
        );
    }
    Ok(primary.path.clone())
}

/// Builds the environment that tells a spawned agent where it is.
///
/// Returns `None` when `member` belongs to no workspace. Errors only when the
/// registry itself cannot be read.
///
/// # Errors
///
/// Returns an error when the registry file cannot be read or parsed.
pub fn agent_env_at(
    workspaces_root: &Path,
    member: &Path,
) -> Result<Option<HashMap<String, String>>> {
    let registry = load_registry(workspaces_root)?;
    let Some(workspace) = workspace_for_path(&registry, member) else {
        return Ok(None);
    };
    let Some(found) = workspace.member_for_path(member) else {
        return Ok(None);
    };
    let mut env = HashMap::new();
    env.insert("TESHI_WORKSPACE_ID".to_owned(), workspace.id.clone());
    env.insert("TESHI_WORKSPACE_NAME".to_owned(), workspace.name.clone());
    env.insert(
        "TESHI_WORKSPACE_STATE_DIR".to_owned(),
        workspaces_root.join(&workspace.id).display().to_string(),
    );
    env.insert(
        "TESHI_WORKSPACE_ROOT".to_owned(),
        found.path.display().to_string(),
    );
    env.insert(
        "TESHI_WORKSPACE_PORT".to_owned(),
        (u32::from(workspace.port_base) + u32::from(found.slot)).to_string(),
    );
    env.insert("TESHI_WORKTREE_NAME".to_owned(), found.name.clone());
    if let Some(branch) = &found.branch {
        env.insert("TESHI_WORKTREE_BRANCH".to_owned(), branch.clone());
    }
    if let Some(target_dir) = &workspace.target_dir {
        let value = target_dir.display().to_string();
        env.insert("TESHI_WORKSPACE_TARGET_DIR".to_owned(), value.clone());
        // Agents building inside a workspace directory reuse one dependency build.
        env.insert("CARGO_TARGET_DIR".to_owned(), value);
    }
    let members: Vec<serde_json::Value> = workspace
        .members
        .iter()
        .map(|member| {
            serde_json::json!({
                "name": member.name,
                "path": member.path,
                "branch": member.branch,
                "slot": member.slot,
            })
        })
        .collect();
    env.insert(
        "TESHI_WORKSPACE_MEMBERS".to_owned(),
        serde_json::Value::Array(members).to_string(),
    );
    env.insert(
        "TESHI_WORKSPACE_REF_DIRS".to_owned(),
        reference_dirs_json(workspace).to_string(),
    );
    Ok(Some(env))
}

fn reference_dirs_json(workspace: &Workspace) -> serde_json::Value {
    let resolved = resolve_workspace_paths(workspace);
    serde_json::Value::Array(
        workspace
            .reference_dirs
            .iter()
            .map(|reference| {
                let available = resolved
                    .available_refs
                    .iter()
                    .any(|available| available.path == reference.path);
                serde_json::json!({
                    "label": reference.display_label(),
                    "path": reference.path,
                    "available": available,
                })
            })
            .collect(),
    )
}

/// Extra ACP roots from this workspace's available reference directories.
///
/// Sibling directories are never included. Paths equal to `cwd` after
/// canonicalization are dropped, as are exact duplicates. Missing reference
/// directories are returned separately so session start can warn without
/// failing.
#[must_use]
pub fn acp_additional_directories(
    workspace: &Workspace,
    cwd: &Path,
) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let resolved = resolve_workspace_paths(workspace);
    let cwd_canon = dunce::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    let mut available = Vec::new();
    for reference in &resolved.available_refs {
        let path = dunce::canonicalize(&reference.path).unwrap_or_else(|_| reference.path.clone());
        if path == cwd_canon || available.iter().any(|existing| existing == &path) {
            continue;
        }
        available.push(path);
    }
    let missing = resolved
        .missing_refs
        .iter()
        .map(|reference| reference.path.clone())
        .collect();
    (available, missing)
}

/// [`acp_additional_directories`] for the user-level registry.
///
/// Missing or unreadable registries yield empty lists so agent startup never
/// fails because of workspace metadata.
#[must_use]
pub fn acp_additional_directories_for(member: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    workspaces_dir(None)
        .ok()
        .and_then(|root| {
            let registry = load_registry(&root).ok()?;
            let workspace = workspace_for_path(&registry, member)?;
            Some(acp_additional_directories(workspace, member))
        })
        .unwrap_or_default()
}

/// Short workspace description for Native and ACP system prompts.
///
/// # Errors
///
/// Returns an error when the registry cannot be read.
pub fn agent_prompt_summary_at(workspaces_root: &Path, member: &Path) -> Result<Option<String>> {
    let registry = load_registry(workspaces_root)?;
    let Some(workspace) = workspace_for_path(&registry, member) else {
        return Ok(None);
    };
    Ok(Some(format_agent_prompt_summary(workspace, member)))
}

/// Best-effort [`agent_prompt_summary_at`] for the user-level registry.
#[must_use]
pub fn agent_prompt_summary(member: &Path) -> Option<String> {
    workspaces_dir(None)
        .ok()
        .and_then(|root| agent_prompt_summary_at(&root, member).ok().flatten())
}

/// Human-readable workspace description for `get_workspace_info`.
#[must_use]
pub fn format_workspace_info(
    workspace: &Workspace,
    agent_dir: &Path,
    feature_dir: &Path,
    state_root: &Path,
) -> String {
    let current = workspace
        .member_for_path(agent_dir)
        .map(|member| member.name.as_str())
        .unwrap_or("(unknown)");
    let resolved = resolve_workspace_paths(workspace);
    let mut lines = vec![
        format!("Workspace: {} ({})", workspace.name, workspace.id),
        format!("Current directory: {current}"),
        format!("Teshi feature tools act on: {}", feature_dir.display()),
        format!(
            "State directory: {}",
            state_root.join(&workspace.id).display()
        ),
        format!(
            "Shared build directory: {}",
            workspace
                .target_dir
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "(none)".into())
        ),
    ];
    if let Some(member) = workspace.member_for_path(agent_dir) {
        lines.push(format!(
            "Port: {}",
            u32::from(workspace.port_base) + u32::from(member.slot)
        ));
    }
    lines.push("Directories:".to_owned());
    for member in &workspace.members {
        let missing = resolved
            .missing_members
            .iter()
            .any(|missing| missing.path == member.path);
        lines.push(format!(
            "- {} @ {} (slot {}, {}){}{}",
            member.name,
            member.branch.as_deref().unwrap_or("detached"),
            member.slot,
            member.path.display(),
            if member.name == current {
                "  ← current"
            } else {
                ""
            },
            if missing { "  MISSING" } else { "" }
        ));
    }
    lines.push("Reference directories:".to_owned());
    if workspace.reference_dirs.is_empty() {
        lines.push("- (none)".to_owned());
    } else {
        for reference in &workspace.reference_dirs {
            let missing = resolved
                .missing_refs
                .iter()
                .any(|missing| missing.path == reference.path);
            lines.push(format!(
                "- {} ({}){}",
                reference.display_label(),
                reference.path.display(),
                if missing { "  MISSING" } else { "  available" }
            ));
        }
    }
    lines.join("\n")
}

fn format_agent_prompt_summary(workspace: &Workspace, member: &Path) -> String {
    let current = workspace.member_for_path(member);
    let resolved = resolve_workspace_paths(workspace);
    let mut lines = vec![format!(
        "You are working in Teshi workspace '{}' ({}).",
        workspace.name, workspace.id
    )];
    if let Some(current) = current {
        lines.push(format!(
            "Current directory: {}{}.",
            current.name,
            current
                .branch
                .as_deref()
                .map(|branch| format!(" @ {branch}"))
                .unwrap_or_default()
        ));
    }
    if workspace.reference_dirs.is_empty() {
        lines.push(
            "No reference directories are attached. Sibling directories are listed by get_workspace_info; they are not extra ACP roots."
                .to_owned(),
        );
    } else {
        lines.push(
            "Reference directories are read-only extra context (ACP additionalDirectories when advertised); do not modify files inside them:"
                .to_owned(),
        );
        for reference in &workspace.reference_dirs {
            let missing = resolved
                .missing_refs
                .iter()
                .any(|missing| missing.path == reference.path);
            lines.push(format!(
                "- {} ({}){}",
                reference.display_label(),
                reference.path.display(),
                if missing { " MISSING" } else { "" }
            ));
        }
        lines.push(
            "Sibling directories are not extra ACP roots; use get_workspace_info if you need them."
                .to_owned(),
        );
    }
    lines.join("\n")
}

/// Best-effort [`agent_env_at`] for the user-level registry.
///
/// Agent startup must not fail because the registry is missing or unreadable, so
/// failures degrade to "no workspace context". A `CARGO_TARGET_DIR` already set
/// for this process wins over the workspace's shared build directory.
#[must_use]
pub fn agent_env(member: &Path) -> HashMap<String, String> {
    let mut env = workspaces_dir(None)
        .ok()
        .and_then(|root| agent_env_at(&root, member).ok().flatten())
        .unwrap_or_default();
    if std::env::var_os("CARGO_TARGET_DIR").is_some() {
        env.remove("CARGO_TARGET_DIR");
    }
    env
}

/// Last modification time of the registry file, if it exists.
///
/// Lets long-lived readers such as the TUI notice CLI edits cheaply without
/// re-parsing the registry on every frame.
#[must_use]
pub fn registry_modified(workspaces_root: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(registry_path(workspaces_root))
        .and_then(|metadata| metadata.modified())
        .ok()
}

/// Membership of one directory, for display in the TUI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceContext {
    /// Workspace display name.
    pub workspace_name: String,
    /// Workspace identity.
    pub workspace_id: String,
    /// Directory name inside the workspace.
    pub member_name: String,
    /// Absolute normalized directory path of the member.
    pub member_path: PathBuf,
    /// Checked-out branch, when known.
    pub branch: Option<String>,
    /// Port slot inside the workspace.
    pub slot: u16,
    /// Number of members sharing the workspace.
    pub member_count: usize,
}

impl WorkspaceContext {
    /// Compact label such as `main @ dev/x`, or just the directory name.
    #[must_use]
    pub fn badge(&self) -> String {
        match &self.branch {
            Some(branch) => format!("{} @ {branch}", self.member_name),
            None => self.member_name.clone(),
        }
    }
}

/// Resolves display context for `member`.
///
/// # Errors
///
/// Returns an error when the registry file cannot be read or parsed.
pub fn context_at(workspaces_root: &Path, member: &Path) -> Result<Option<WorkspaceContext>> {
    let registry = load_registry(workspaces_root)?;
    let Some(workspace) = workspace_for_path(&registry, member) else {
        return Ok(None);
    };
    let Some(found) = workspace.member_for_path(member) else {
        return Ok(None);
    };
    Ok(Some(WorkspaceContext {
        workspace_name: workspace.name.clone(),
        workspace_id: workspace.id.clone(),
        member_name: found.name.clone(),
        member_path: found.path.clone(),
        branch: found.branch.clone(),
        slot: found.slot,
        member_count: workspace.members.len(),
    }))
}

/// Best-effort [`context_at`] for the user-level registry.
#[must_use]
pub fn context(member: &Path) -> Option<WorkspaceContext> {
    workspaces_dir(None)
        .ok()
        .and_then(|root| context_at(&root, member).ok().flatten())
}

/// Requirement identity owned by the workspace containing `dir`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceProjectIdentity {
    /// Workspace identity, used to persist a newly assigned project id.
    pub workspace_id: String,
    /// User-visible workspace display name.
    pub workspace_name: String,
    /// Shared requirement-library project id, absent before first use.
    pub project_id: Option<String>,
}

/// Resolves the workspace-level requirement identity for `dir`.
///
/// The registry is the source of truth: every directory of a workspace reports the
/// same project id, which is why directories no longer need their own
/// `.teshi/project.json`.
///
/// # Errors
///
/// Returns an error when the registry file cannot be read or parsed.
pub fn project_identity(dir: &Path) -> Result<Option<WorkspaceProjectIdentity>> {
    let root = workspaces_dir(None)?;
    let registry = load_registry(&root)?;
    let Some(workspace) = workspace_for_path(&registry, dir) else {
        return Ok(None);
    };
    Ok(Some(WorkspaceProjectIdentity {
        workspace_id: workspace.id.clone(),
        workspace_name: workspace.name.clone(),
        project_id: workspace.project_id.clone(),
    }))
}

/// Maps each workspace's requirement `project_id` to its display name.
///
/// # Errors
///
/// Returns an error when the workspace registry cannot be read or parsed.
pub fn workspace_names_by_project_id() -> Result<HashMap<String, String>> {
    let root = workspaces_dir(None)?;
    let registry = load_registry(&root)?;
    Ok(registry
        .workspaces
        .into_iter()
        .filter_map(|ws| ws.project_id.map(|id| (id, ws.name)))
        .collect())
}

/// Stores the requirement project id assigned to a workspace, unless one exists.
///
/// The check runs under the registry lock, so concurrent first uses from two
/// members agree on a single id. Returns the id now stored, which is the
/// existing one when another caller won the race.
///
/// # Errors
///
/// Returns an error when the workspace is unknown or the registry cannot be
/// written.
pub fn set_project_id(workspace_id: &str, project_id: &str) -> Result<String> {
    let root = workspaces_dir(None)?;
    update_registry(&root, |registry| {
        let workspace = registry
            .workspaces
            .iter_mut()
            .find(|workspace| workspace.id == workspace_id)
            .with_context(|| format!("unknown workspace '{workspace_id}'"))?;
        let inserted = workspace.project_id.is_none();
        let assigned = workspace
            .project_id
            .get_or_insert_with(|| project_id.to_owned())
            .clone();
        if inserted {
            bump_revision(workspace);
        }
        Ok(assigned)
    })
}

/// Canonical test-points file for `project_root`.
///
/// Members of one workspace share a single file, so parallel checkouts never
/// fight over `<project>/testpoints/testpoints.json`. Unregistered directories
/// keep the legacy per-project path.
///
/// # Errors
///
/// Returns an error when the registry cannot be resolved, read, or parsed.
/// Falling back to the legacy path in that case would silently split one
/// workspace's test points across files.
pub fn testpoints_path(project_root: &Path) -> Result<PathBuf> {
    let root = workspaces_dir(None)?;
    let registry = load_registry(&root)?;
    Ok(match workspace_for_path(&registry, project_root) {
        Some(workspace) => {
            if !is_safe_workspace_id(&workspace.id) {
                bail!("invalid workspace id '{}'", workspace.id);
            }
            root.join(&workspace.id)
                .join("testpoints")
                .join("testpoints.json")
        }
        None => teshi_core::authoring::testpoints_file(project_root),
    })
}

/// Shared build directory used when none is given: `<first directory>/target`,
/// but only for a Cargo project, where `CARGO_TARGET_DIR` means something.
fn default_target_dir(members: &[PathBuf]) -> Option<PathBuf> {
    members
        .first()
        .filter(|dir| dir.join("Cargo.toml").is_file())
        .map(|dir| dir.join("target"))
}

impl Workspace {
    /// Registers `dir` with a de-duplicated name and the lowest free slot.
    fn push_member(&mut self, dir: PathBuf) -> Result<()> {
        let slot = self.next_slot()?;
        let base = dir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "directory".to_owned());
        let mut name = base.clone();
        let mut suffix = 2;
        while self.members.iter().any(|member| member.name == name) {
            name = format!("{base}-{suffix}");
            suffix += 1;
        }
        self.members.push(WorkspaceMember {
            name,
            branch: worktree::current_branch(&dir),
            path: dir,
            slot,
        });
        Ok(())
    }
}

/// Reads a legacy per-directory project id, if the member has one.
fn project_id_from_member(dir: &Path) -> Option<String> {
    let bytes = std::fs::read(dir.join(".teshi").join("project.json")).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    value.get("id")?.as_str().map(str::to_owned)
}

fn registry_path(workspaces_root: &Path) -> PathBuf {
    workspaces_root.join(REGISTRY_FILE)
}

fn read_registry_unlocked(path: &Path) -> Result<WorkspaceRegistry> {
    match std::fs::read(path) {
        Ok(bytes) => {
            let registry: WorkspaceRegistry = serde_json::from_slice(&bytes)
                .with_context(|| format!("parse {}", path.display()))?;
            Ok(registry)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(WorkspaceRegistry::default())
        }
        Err(error) => Err(error).with_context(|| format!("read {}", path.display())),
    }
}

fn update_registry<T>(
    workspaces_root: &Path,
    update: impl FnOnce(&mut WorkspaceRegistry) -> Result<T>,
) -> Result<T> {
    let path = registry_path(workspaces_root);
    with_exclusive_lock(&path, || {
        let mut registry = read_registry_unlocked(&path)?;
        if registry.version > REGISTRY_VERSION {
            bail!(
                "workspace registry version {} is newer than the supported version {REGISTRY_VERSION}",
                registry.version
            );
        }
        registry.version = REGISTRY_VERSION;
        let value = update(&mut registry)?;
        write_json_unlocked(&path, &registry)?;
        Ok(value)
    })
}

/// Rejects a directory that already belongs to any workspace.
fn ensure_unclaimed(registry: &WorkspaceRegistry, dir: &Path) -> Result<()> {
    if let Some(workspace) = workspace_for_path(registry, dir) {
        bail!(
            "{} already belongs to workspace '{}'",
            dir.display(),
            workspace.name
        );
    }
    Ok(())
}

/// Canonicalizes an existing directory so member paths are comparable.
///
/// Windows paths are case-insensitive; canonicalization resolves the on-disk
/// spelling, which keeps equality checks stable regardless of how the user
/// typed the path. A leading `~` is expanded first.
fn normalize_existing_dir(path: &Path) -> Result<PathBuf> {
    require_existing_dir(path)
}

/// Whether `path` is `dir` or lies inside it.
///
/// `path` may not exist yet (a build directory before the first build), so it is
/// canonicalized only when possible; `dir` is an already normalized member path.
fn is_within(path: &Path, dir: &Path) -> bool {
    dunce::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .starts_with(dir)
}

fn names_equal(left: &str, right: &str) -> bool {
    left.eq_ignore_ascii_case(right)
}

/// True when `name` is reserved for the unnamed workspace view.
#[must_use]
pub fn is_reserved_workspace_name(name: &str) -> bool {
    let name = name.trim();
    RESERVED_WORKSPACE_NAMES
        .iter()
        .any(|reserved| names_equal(reserved, name))
}

fn ensure_name_allowed(name: &str) -> Result<()> {
    if is_reserved_workspace_name(name) {
        bail!("'{name}' is a reserved workspace name");
    }
    Ok(())
}

fn ensure_name_available(registry: &WorkspaceRegistry, name: &str) -> Result<()> {
    if registry
        .workspaces
        .iter()
        .any(|workspace| names_equal(&workspace.name, name))
    {
        bail!("workspace '{name}' already exists");
    }
    Ok(())
}

fn selected_workspace_index(
    registry: &WorkspaceRegistry,
    reference: Option<&str>,
) -> Result<usize> {
    match reference.map(str::trim).filter(|value| !value.is_empty()) {
        Some(reference) => resolve_workspace_index(registry, reference),
        None if registry.workspaces.len() == 1 => Ok(0),
        None if registry.workspaces.is_empty() => bail!(
            "no workspace yet; create one with `teshi workspace new --name <name> --dir <path>`"
        ),
        None => {
            let names: Vec<&str> = registry
                .workspaces
                .iter()
                .map(|workspace| workspace.name.as_str())
                .collect();
            bail!(
                "several workspaces exist ({}); pass --workspace",
                names.join(", ")
            )
        }
    }
}

fn bump_revision(workspace: &mut Workspace) {
    workspace.revision = workspace.revision.saturating_add(1);
}

fn ensure_revision(workspace: &Workspace, expected: Option<u64>) -> Result<()> {
    if let Some(expected) = expected {
        if workspace.revision != expected {
            bail!(
                "workspace '{}' was modified (revision {}, expected {expected})",
                workspace.name,
                workspace.revision
            );
        }
    }
    Ok(())
}

fn ensure_reference_not_overlapping(workspace: &Workspace, candidate: &Path) -> Result<()> {
    for member in &workspace.members {
        if paths_overlap(candidate, &member.path) {
            bail!(
                "{} overlaps directory '{}' ({})",
                candidate.display(),
                member.name,
                member.path.display()
            );
        }
    }
    for reference in &workspace.reference_dirs {
        if paths_overlap(candidate, &reference.path) {
            bail!(
                "{} overlaps reference directory {}",
                candidate.display(),
                reference.path.display()
            );
        }
    }
    Ok(())
}

fn ensure_member_not_overlapping_refs(workspace: &Workspace, candidate: &Path) -> Result<()> {
    for reference in &workspace.reference_dirs {
        if paths_overlap(candidate, &reference.path) {
            bail!(
                "{} overlaps reference directory {}",
                candidate.display(),
                reference.path.display()
            );
        }
    }
    Ok(())
}

/// Whether `id` is a single safe path segment suitable for workspace state files.
#[must_use]
pub fn is_safe_workspace_id(id: &str) -> bool {
    if id.is_empty() || id.contains(['/', '\\', '\0']) {
        return false;
    }
    let mut components = Path::new(id).components();
    matches!(
        components.next(),
        Some(std::path::Component::Normal(name)) if name == std::ffi::OsStr::new(id)
    ) && components.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(parent: &Path, name: &str) -> PathBuf {
        let path = parent.join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn missing_registry_loads_empty() {
        let root = tempfile::tempdir().unwrap();
        let registry = load_registry(root.path()).unwrap();
        assert!(registry.workspaces.is_empty());
        assert_eq!(registry.version, REGISTRY_VERSION);
    }

    #[test]
    fn creates_workspace_with_slots_and_names() {
        let root = tempfile::tempdir().unwrap();
        let first = dir(root.path(), "alpha");
        let second = dir(root.path(), "beta");

        let workspace =
            create_workspace(root.path(), "demo", &[first.clone(), second.clone()]).unwrap();

        assert_eq!(workspace.members.len(), 2);
        assert_eq!(workspace.members[0].name, "alpha");
        assert_eq!(workspace.members[0].slot, 0);
        assert_eq!(workspace.members[1].name, "beta");
        assert_eq!(workspace.members[1].slot, 1);
        assert_eq!(
            workspace.members[0].path,
            dunce::canonicalize(&first).unwrap()
        );
        assert_eq!(workspace.port_base, DEFAULT_PORT_BASE);

        let reloaded = load_registry(root.path()).unwrap();
        assert_eq!(reloaded.workspaces.len(), 1);
        assert_eq!(reloaded.workspaces[0].id, workspace.id);
    }

    #[test]
    fn rejects_duplicate_workspace_name() {
        let root = tempfile::tempdir().unwrap();
        let first = dir(root.path(), "alpha");
        create_workspace(root.path(), "demo", &[first]).unwrap();
        let second = dir(root.path(), "beta");

        let error = create_workspace(root.path(), "demo", &[second]).unwrap_err();
        assert!(error.to_string().contains("already exists"), "{error}");
    }

    #[test]
    fn rejects_directory_owned_by_another_workspace() {
        let root = tempfile::tempdir().unwrap();
        let first = dir(root.path(), "alpha");
        create_workspace(root.path(), "demo", std::slice::from_ref(&first)).unwrap();

        let error = attach_member(root.path(), None, &first).unwrap_err();
        assert!(error.to_string().contains("already belongs"), "{error}");
    }

    #[test]
    fn rejects_missing_directory() {
        let root = tempfile::tempdir().unwrap();
        let missing = root.path().join("missing");

        let error = create_workspace(root.path(), "demo", &[missing]).unwrap_err();
        assert!(error.to_string().contains("resolve directory"), "{error}");
    }

    #[test]
    fn attach_uses_the_only_workspace() {
        let root = tempfile::tempdir().unwrap();
        let first = dir(root.path(), "alpha");
        create_workspace(root.path(), "demo", &[first]).unwrap();
        let second = dir(root.path(), "beta");

        let workspace = attach_member(root.path(), None, &second).unwrap();
        assert_eq!(workspace.name, "demo");
        assert_eq!(workspace.members.len(), 2);
        assert_eq!(workspace.members[1].slot, 1);
    }

    #[test]
    fn attach_requires_reference_when_several_workspaces_exist() {
        let root = tempfile::tempdir().unwrap();
        let first = dir(root.path(), "alpha");
        create_workspace(root.path(), "one", &[first]).unwrap();
        let second = dir(root.path(), "beta");
        create_workspace(root.path(), "two", &[second]).unwrap();
        let third = dir(root.path(), "gamma");

        let error = attach_member(root.path(), None, &third).unwrap_err();
        assert!(error.to_string().contains("--workspace"), "{error}");

        let workspace = attach_member(root.path(), Some("two"), &third).unwrap();
        assert_eq!(workspace.name, "two");
    }

    #[test]
    fn resolves_workspace_from_member_path_with_redundant_segments() {
        let root = tempfile::tempdir().unwrap();
        let member = dir(root.path(), "alpha");
        let workspace =
            create_workspace(root.path(), "demo", std::slice::from_ref(&member)).unwrap();

        let registry = load_registry(root.path()).unwrap();
        let indirect = member.join("..").join("alpha");
        let found = workspace_for_path(&registry, &indirect).expect("workspace for member");
        assert_eq!(found.id, workspace.id);
    }

    #[test]
    fn member_names_are_deduplicated() {
        let root = tempfile::tempdir().unwrap();
        let first = dir(root.path(), "alpha");
        let second = {
            let nested = root.path().join("nested");
            std::fs::create_dir_all(&nested).unwrap();
            dir(&nested, "alpha")
        };

        let workspace = create_workspace(root.path(), "demo", &[first, second]).unwrap();
        assert_eq!(workspace.members[0].name, "alpha");
        assert_eq!(workspace.members[1].name, "alpha-2");
    }

    /// Restores `TESHI_WORKSPACES_DIR` on drop, including when a test panics.
    struct EnvRestore(Option<std::ffi::OsString>);

    impl Drop for EnvRestore {
        fn drop(&mut self) {
            // SAFETY: dropped while the shared test env lock is still held.
            match self.0.take() {
                Some(previous) => unsafe { std::env::set_var(WORKSPACES_DIR_ENV, previous) },
                None => unsafe { std::env::remove_var(WORKSPACES_DIR_ENV) },
            }
        }
    }

    /// Runs `f` with `TESHI_WORKSPACES_DIR` pointing at a temporary registry.
    fn with_workspaces_env<T>(dir: &Path, f: impl FnOnce() -> T) -> T {
        let _guard = crate::app_data::TEST_ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Declared after the lock guard so it drops first, while still locked.
        let _restore = EnvRestore(std::env::var_os(WORKSPACES_DIR_ENV));
        // SAFETY: the shared test env lock serializes every override.
        unsafe { std::env::set_var(WORKSPACES_DIR_ENV, dir) };
        f()
    }

    #[test]
    fn workspace_supplies_one_requirement_identity_for_all_members() {
        let root = tempfile::tempdir().unwrap();
        let registry_root = root.path().join("registry");
        let first = dir(root.path(), "alpha");
        let second = dir(root.path(), "beta");

        with_workspaces_env(&registry_root, || {
            let workspace =
                create_workspace(&registry_root, "demo", &[first.clone(), second.clone()]).unwrap();

            let resolved = crate::authoring::read_requirement_project(&second)
                .unwrap()
                .expect("workspace project id");
            assert_eq!(Some(resolved.id.clone()), workspace.project_id);
            assert_eq!(
                crate::authoring::read_requirement_project(&first)
                    .unwrap()
                    .map(|project| project.id),
                workspace.project_id
            );
            assert!(!second.join(".teshi").join("project.json").exists());
        });
    }

    #[test]
    fn workspace_members_share_one_testpoints_file() {
        let root = tempfile::tempdir().unwrap();
        let registry_root = root.path().join("registry");
        let first = dir(root.path(), "alpha");
        let second = dir(root.path(), "beta");

        with_workspaces_env(&registry_root, || {
            let workspace =
                create_workspace(&registry_root, "demo", &[first.clone(), second.clone()]).unwrap();
            let expected = registry_root
                .join(&workspace.id)
                .join("testpoints")
                .join("testpoints.json");

            assert_eq!(testpoints_path(&first).unwrap(), expected);
            assert_eq!(testpoints_path(&second).unwrap(), expected);
        });
    }

    #[test]
    fn unregistered_directory_keeps_the_legacy_testpoints_path() {
        let root = tempfile::tempdir().unwrap();
        let registry_root = root.path().join("registry");
        let outside = dir(root.path(), "outside");

        with_workspaces_env(&registry_root, || {
            assert_eq!(
                testpoints_path(&outside).unwrap(),
                outside.join("testpoints").join("testpoints.json")
            );
        });
    }

    #[test]
    fn corrupt_registry_fails_testpoints_resolution_instead_of_falling_back() {
        let root = tempfile::tempdir().unwrap();
        let registry_root = root.path().join("registry");
        std::fs::create_dir_all(&registry_root).unwrap();
        std::fs::write(registry_root.join(REGISTRY_FILE), "{not json").unwrap();
        let member = dir(root.path(), "alpha");

        with_workspaces_env(&registry_root, || {
            let error = testpoints_path(&member).unwrap_err();
            assert!(error.to_string().contains("parse"), "{error}");
        });
    }

    #[test]
    fn existing_project_id_wins_over_a_concurrent_assignment() {
        let root = tempfile::tempdir().unwrap();
        let registry_root = root.path().join("registry");
        let member = dir(root.path(), "alpha");

        with_workspaces_env(&registry_root, || {
            let workspace =
                create_workspace(&registry_root, "demo", std::slice::from_ref(&member)).unwrap();
            let existing = workspace.project_id.clone().expect("assigned at creation");

            let stored = set_project_id(&workspace.id, "late-candidate").unwrap();

            assert_eq!(stored, existing);
            let registry = load_registry(&registry_root).unwrap();
            assert_eq!(registry.workspaces[0].project_id, Some(existing));
        });
    }

    #[test]
    fn each_workspace_gets_its_own_port_block() {
        let root = tempfile::tempdir().unwrap();
        let first = create_workspace(root.path(), "one", &[dir(root.path(), "alpha")]).unwrap();
        let second = create_workspace(root.path(), "two", &[dir(root.path(), "beta")]).unwrap();

        assert_eq!(first.port_base, DEFAULT_PORT_BASE);
        assert_eq!(second.port_base, DEFAULT_PORT_BASE + PORT_BLOCK_SIZE);
        assert!(
            first.port_base > 20_253,
            "teshi web's default port stays free"
        );
    }

    #[test]
    fn archived_slots_are_reused() {
        let root = tempfile::tempdir().unwrap();
        let first = dir(root.path(), "alpha");
        let second = dir(root.path(), "beta");
        let third = dir(root.path(), "gamma");
        create_workspace(root.path(), "demo", &[first, second, third]).unwrap();
        archive_member(root.path(), Some("demo"), "beta", false).unwrap();

        let workspace =
            attach_member(root.path(), Some("demo"), &dir(root.path(), "delta")).unwrap();

        let delta = workspace
            .members
            .iter()
            .find(|member| member.name == "delta")
            .unwrap();
        assert_eq!(delta.slot, 1);
    }

    #[test]
    fn empty_name_is_rejected() {
        let root = tempfile::tempdir().unwrap();
        let member = dir(root.path(), "alpha");

        let error = create_workspace(root.path(), "   ", &[member]).unwrap_err();
        assert!(error.to_string().contains("must not be empty"), "{error}");
    }

    #[test]
    fn agent_env_describes_the_workspace() {
        let root = tempfile::tempdir().unwrap();
        let first = dir(root.path(), "alpha");
        let second = dir(root.path(), "beta");
        let workspace = create_workspace(root.path(), "demo", &[first, second.clone()]).unwrap();

        let env = agent_env_at(root.path(), &second)
            .unwrap()
            .expect("member env");

        assert_eq!(env["TESHI_WORKSPACE_ID"], workspace.id);
        assert_eq!(env["TESHI_WORKSPACE_NAME"], "demo");
        assert_eq!(env["TESHI_WORKTREE_NAME"], "beta");
        assert_eq!(
            env["TESHI_WORKSPACE_PORT"],
            (u32::from(DEFAULT_PORT_BASE) + 1).to_string()
        );
        assert_eq!(
            env["TESHI_WORKSPACE_STATE_DIR"],
            root.path().join(&workspace.id).display().to_string()
        );
        let members: serde_json::Value =
            serde_json::from_str(&env["TESHI_WORKSPACE_MEMBERS"]).unwrap();
        assert_eq!(members.as_array().unwrap().len(), 2);
        assert_eq!(members[1]["name"], "beta");
        let refs: serde_json::Value =
            serde_json::from_str(&env["TESHI_WORKSPACE_REF_DIRS"]).unwrap();
        assert_eq!(refs.as_array().unwrap().len(), 0);
    }

    #[test]
    fn agent_env_lists_reference_directories_and_skips_them_as_siblings() {
        let root = tempfile::tempdir().unwrap();
        let first = dir(root.path(), "alpha");
        let docs = dir(root.path(), "docs");
        let workspace =
            create_workspace(root.path(), "demo", std::slice::from_ref(&first)).unwrap();
        add_reference_dir(root.path(), Some("demo"), &docs, Some("specs"), None).unwrap();

        let env = agent_env_at(root.path(), &first)
            .unwrap()
            .expect("member env");
        let refs: serde_json::Value =
            serde_json::from_str(&env["TESHI_WORKSPACE_REF_DIRS"]).unwrap();
        assert_eq!(refs.as_array().unwrap().len(), 1);
        assert_eq!(refs[0]["label"], "specs");
        assert_eq!(refs[0]["available"], true);

        let (extra, missing) =
            acp_additional_directories(&load_registry(root.path()).unwrap().workspaces[0], &first);
        assert_eq!(extra, vec![dunce::canonicalize(&docs).unwrap()]);
        assert!(missing.is_empty());
        assert_eq!(workspace.name, "demo");
    }

    #[test]
    fn additional_directories_exclude_cwd_and_report_missing_refs() {
        let root = tempfile::tempdir().unwrap();
        let first = dir(root.path(), "alpha");
        let docs = dir(root.path(), "docs");
        create_workspace(root.path(), "demo", std::slice::from_ref(&first)).unwrap();
        add_reference_dir(root.path(), Some("demo"), &docs, Some("specs"), None).unwrap();

        let gone = root.path().join("gone");
        std::fs::create_dir_all(&gone).unwrap();
        add_reference_dir(root.path(), Some("demo"), &gone, Some("old"), None).unwrap();
        std::fs::remove_dir_all(&gone).unwrap();

        let workspace = load_registry(root.path()).unwrap().workspaces.remove(0);
        let (extra, missing) = acp_additional_directories(&workspace, &first);
        assert_eq!(extra, vec![dunce::canonicalize(&docs).unwrap()]);
        assert!(acp_additional_directories(&workspace, &docs).0.is_empty());
        assert_eq!(missing.len(), 1);
        assert!(format_workspace_info(&workspace, &first, &first, root.path()).contains("MISSING"));
        assert!(format_agent_prompt_summary(&workspace, &first).contains("old"));
    }

    #[test]
    fn context_reports_member_and_siblings() {
        let root = tempfile::tempdir().unwrap();
        let first = dir(root.path(), "alpha");
        let second = dir(root.path(), "beta");
        create_workspace(root.path(), "demo", &[first, second.clone()]).unwrap();

        let context = context_at(root.path(), &second)
            .unwrap()
            .expect("member context");

        assert_eq!(context.workspace_name, "demo");
        assert_eq!(context.member_name, "beta");
        assert_eq!(context.member_path, paths::absolute(&second).unwrap());
        assert_eq!(context.slot, 1);
        assert_eq!(context.member_count, 2);
        assert_eq!(context.badge(), "beta");
    }

    #[test]
    fn badge_includes_the_branch_when_known() {
        let context = WorkspaceContext {
            workspace_name: "demo".to_owned(),
            workspace_id: "id".to_owned(),
            member_name: "beta".to_owned(),
            member_path: PathBuf::from("/tmp/beta"),
            branch: Some("dev/x".to_owned()),
            slot: 0,
            member_count: 2,
        };

        assert_eq!(context.badge(), "beta @ dev/x");
    }

    #[test]
    fn non_cargo_workspace_has_no_default_target_dir() {
        let root = tempfile::tempdir().unwrap();
        let first = dir(root.path(), "alpha");

        let workspace =
            create_workspace(root.path(), "demo", std::slice::from_ref(&first)).unwrap();

        assert_eq!(workspace.target_dir, None);
        let env = agent_env_at(root.path(), &first)
            .unwrap()
            .expect("member env");
        assert!(!env.contains_key("CARGO_TARGET_DIR"));
    }

    #[test]
    fn shared_target_dir_defaults_to_first_member() {
        let root = tempfile::tempdir().unwrap();
        let first = dir(root.path(), "alpha");
        std::fs::write(first.join("Cargo.toml"), "[workspace]\n").unwrap();
        let second = dir(root.path(), "beta");
        let workspace =
            create_workspace(root.path(), "demo", &[first.clone(), second.clone()]).unwrap();

        let expected = dunce::canonicalize(&first).unwrap().join("target");
        assert_eq!(workspace.target_dir, Some(expected.clone()));

        let env = agent_env_at(root.path(), &second)
            .unwrap()
            .expect("member env");
        assert_eq!(env["CARGO_TARGET_DIR"], expected.display().to_string());
        assert_eq!(
            env["TESHI_WORKSPACE_TARGET_DIR"],
            expected.display().to_string()
        );
    }

    #[test]
    fn explicit_target_dir_overrides_the_default() {
        let root = tempfile::tempdir().unwrap();
        let first = dir(root.path(), "alpha");
        let shared = root.path().join("shared-target");

        let workspace = create_workspace_with_target(
            root.path(),
            "demo",
            std::slice::from_ref(&first),
            Some(shared.clone()),
        )
        .unwrap();

        assert_eq!(workspace.target_dir, Some(shared));
    }

    #[test]
    fn agent_env_is_absent_for_unregistered_directory() {
        let root = tempfile::tempdir().unwrap();
        let outside = dir(root.path(), "outside");

        assert!(agent_env_at(root.path(), &outside).unwrap().is_none());
    }

    fn git(dir: &Path, args: &[&str]) {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn git_repo(root: &Path) -> PathBuf {
        let repo = root.join("repo");
        std::fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-b", "main"]);
        git(&repo, &["config", "user.email", "teshi@example.com"]);
        git(&repo, &["config", "user.name", "Teshi Test"]);
        std::fs::write(repo.join("README.md"), "fixture\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-m", "init"]);
        repo
    }

    #[test]
    fn archive_unregisters_plain_directories_without_deleting_them() {
        let root = tempfile::tempdir().unwrap();
        let first = dir(root.path(), "alpha");
        let second = dir(root.path(), "beta");
        create_workspace(root.path(), "demo", &[first, second.clone()]).unwrap();

        let report = archive_member(root.path(), Some("demo"), "beta", false).unwrap();

        assert_eq!(report.member.name, "beta");
        assert!(!report.worktree_removed);
        assert!(second.is_dir(), "plain directories are never deleted");
        let registry = load_registry(root.path()).unwrap();
        assert_eq!(registry.workspaces[0].members.len(), 1);
    }

    #[test]
    fn archive_rejects_the_last_member() {
        let root = tempfile::tempdir().unwrap();
        let only = dir(root.path(), "alpha");
        create_workspace(root.path(), "demo", std::slice::from_ref(&only)).unwrap();

        let error = archive_member(root.path(), Some("demo"), "alpha", false).unwrap_err();
        assert!(error.to_string().contains("only one directory"), "{error}");
    }

    #[test]
    fn archive_removes_linked_worktrees_and_keeps_the_branch() {
        let root = tempfile::tempdir().unwrap();
        let repo = git_repo(root.path());
        let worktree = root.path().join("wt");
        git(
            &repo,
            &[
                "worktree",
                "add",
                "-b",
                "feat/x",
                worktree.to_str().unwrap(),
                "main",
            ],
        );
        create_workspace(root.path(), "demo", &[repo.clone(), worktree.clone()]).unwrap();

        let report = archive_member(root.path(), Some("demo"), "wt", false).unwrap();

        assert!(report.worktree_removed);
        assert!(!worktree.exists());
        let branches = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["branch", "--list", "feat/x"])
            .output()
            .unwrap();
        assert!(String::from_utf8_lossy(&branches.stdout).contains("feat/x"));
        let registry = load_registry(root.path()).unwrap();
        assert_eq!(registry.workspaces[0].members.len(), 1);
    }

    #[test]
    fn archive_refuses_dirty_worktrees_without_force() {
        let root = tempfile::tempdir().unwrap();
        let repo = git_repo(root.path());
        let worktree = root.path().join("wt");
        git(
            &repo,
            &[
                "worktree",
                "add",
                "-b",
                "feat/x",
                worktree.to_str().unwrap(),
                "main",
            ],
        );
        std::fs::write(worktree.join("scratch.txt"), "uncommitted").unwrap();
        create_workspace(root.path(), "demo", &[repo, worktree.clone()]).unwrap();

        let error = archive_member(root.path(), Some("demo"), "wt", false).unwrap_err();
        assert!(error.to_string().contains("uncommitted changes"), "{error}");

        let report = archive_member(root.path(), Some("demo"), "wt", true).unwrap();
        assert!(report.worktree_removed);
        assert!(!worktree.exists());
    }

    #[test]
    fn archive_protects_a_shared_build_directory_inside_the_worktree() {
        let root = tempfile::tempdir().unwrap();
        let repo = git_repo(root.path());
        let worktree = root.path().join("wt");
        git(
            &repo,
            &[
                "worktree",
                "add",
                "-b",
                "feat/x",
                worktree.to_str().unwrap(),
                "main",
            ],
        );
        std::fs::write(worktree.join("Cargo.toml"), "[workspace]\n").unwrap();
        git(&worktree, &["add", "Cargo.toml"]);
        git(&worktree, &["commit", "-m", "cargo"]);
        // The linked worktree leads, so the default shared build dir lives in it.
        let workspace = create_workspace(root.path(), "demo", &[worktree.clone(), repo]).unwrap();
        assert!(workspace.target_dir.is_some());

        let error = archive_member(root.path(), Some("demo"), "wt", false).unwrap_err();
        assert!(
            error.to_string().contains("shared build directory"),
            "{error}"
        );
        assert!(worktree.exists(), "a refused archive deletes nothing");

        let report = archive_member(root.path(), Some("demo"), "wt", true).unwrap();
        assert!(report.worktree_removed);
        assert!(report.target_dir_cleared);
        assert_eq!(report.workspace.target_dir, None);
        let registry = load_registry(root.path()).unwrap();
        assert_eq!(registry.workspaces[0].target_dir, None);
    }

    #[test]
    fn relative_target_dir_is_stored_as_absolute() {
        let root = tempfile::tempdir().unwrap();
        let first = dir(root.path(), "alpha");

        let workspace = create_workspace_with_target(
            root.path(),
            "demo",
            std::slice::from_ref(&first),
            Some(PathBuf::from("shared-target")),
        )
        .unwrap();

        let stored = workspace.target_dir.expect("explicit target dir");
        assert!(stored.is_absolute(), "{}", stored.display());
    }

    #[test]
    fn legacy_index_json_loads_with_default_new_fields() {
        let root = tempfile::tempdir().unwrap();
        let member = dunce::canonicalize(dir(root.path(), "alpha")).unwrap();
        let index = root.path().join(REGISTRY_FILE);
        std::fs::write(
            &index,
            serde_json::json!({
                "version": 1,
                "workspaces": [{
                    "id": "legacy-id",
                    "name": "legacy",
                    "port_base": DEFAULT_PORT_BASE,
                    "created_at": "2024-01-01T00:00:00Z",
                    "members": [{
                        "name": "alpha",
                        "path": member,
                        "slot": 0
                    }]
                }]
            })
            .to_string(),
        )
        .unwrap();

        let registry = load_registry(root.path()).unwrap();
        let workspace = &registry.workspaces[0];
        assert_eq!(workspace.id, "legacy-id");
        assert_eq!(workspace.revision, 0);
        assert!(workspace.last_used_at.is_none());
        assert!(workspace.reference_dirs.is_empty());
        assert_eq!(workspace.members.len(), 1);
    }

    #[test]
    fn rejects_reserved_and_case_insensitive_duplicate_names() {
        let root = tempfile::tempdir().unwrap();
        let first = dir(root.path(), "alpha");
        let error =
            create_workspace(root.path(), "Unspecified", std::slice::from_ref(&first)).unwrap_err();
        assert!(error.to_string().contains("reserved"), "{error}");

        create_workspace(root.path(), "Demo", &[first]).unwrap();
        let second = dir(root.path(), "beta");
        let error = create_workspace(root.path(), "demo", &[second]).unwrap_err();
        assert!(error.to_string().contains("already exists"), "{error}");
    }

    #[test]
    fn resolve_workspace_ref_matches_id_name_and_unique_prefix() {
        let root = tempfile::tempdir().unwrap();
        let workspace =
            create_workspace(root.path(), "Demo", &[dir(root.path(), "alpha")]).unwrap();
        let registry = load_registry(root.path()).unwrap();

        assert_eq!(
            resolve_workspace_ref(&registry, &workspace.id).unwrap().id,
            workspace.id
        );
        assert_eq!(
            resolve_workspace_ref(&registry, "demo").unwrap().id,
            workspace.id
        );
        let prefix: String = workspace.id.chars().take(8).collect();
        assert_eq!(
            resolve_workspace_ref(&registry, &prefix).unwrap().id,
            workspace.id
        );
        let error = resolve_workspace_ref(&registry, "missing").unwrap_err();
        assert!(error.to_string().contains("unknown workspace"), "{error}");
    }

    #[test]
    fn resolve_workspace_ref_reports_ambiguous_id_prefix() {
        let registry = WorkspaceRegistry {
            version: REGISTRY_VERSION,
            workspaces: vec![
                stub_workspace("aaaa-1111", "one"),
                stub_workspace("aaaa-2222", "two"),
            ],
        };
        let error = resolve_workspace_ref(&registry, "aaaa").unwrap_err();
        assert!(error.to_string().contains("ambiguous"), "{error}");
        assert_eq!(
            resolve_workspace_ref(&registry, "aaaa-1111").unwrap().name,
            "one"
        );
    }

    #[test]
    fn missing_member_directory_still_resolves_the_workspace() {
        let root = tempfile::tempdir().unwrap();
        let member = dir(root.path(), "alpha");
        let workspace =
            create_workspace(root.path(), "demo", std::slice::from_ref(&member)).unwrap();
        std::fs::remove_dir_all(&member).unwrap();

        let registry = load_registry(root.path()).unwrap();
        let found = workspace_for_path(&registry, &member).expect("missing member still matches");
        assert_eq!(found.id, workspace.id);
        let resolved = resolve_workspace_paths(found);
        assert_eq!(resolved.missing_members.len(), 1);
        assert!(resolved.available_members.is_empty());
        let error = launch_dir(found).unwrap_err();
        assert!(
            error.to_string().contains("primary directory is missing"),
            "{error}"
        );
    }

    #[test]
    fn reference_dir_rejects_overlap_and_survives_deletion() {
        let root = tempfile::tempdir().unwrap();
        let member = dir(root.path(), "alpha");
        let docs = dir(root.path(), "docs");
        let nested = dir(&docs, "api");
        let workspace =
            create_workspace(root.path(), "demo", std::slice::from_ref(&member)).unwrap();

        let error = add_reference_dir(root.path(), Some("demo"), &member, None, None).unwrap_err();
        assert!(error.to_string().contains("overlaps directory"), "{error}");

        add_reference_dir(root.path(), Some("demo"), &docs, Some("specs"), None).unwrap();
        let error = add_reference_dir(root.path(), Some("demo"), &nested, None, None).unwrap_err();
        assert!(error.to_string().contains("overlaps reference"), "{error}");

        std::fs::remove_dir_all(&docs).unwrap();
        let registry = load_registry(root.path()).unwrap();
        let resolved = resolve_workspace_paths(&registry.workspaces[0]);
        assert_eq!(resolved.missing_refs.len(), 1);
        assert_eq!(resolved.missing_refs[0].display_label(), "specs");

        let updated = remove_reference_dir(root.path(), Some("demo"), "specs", None).unwrap();
        assert!(updated.reference_dirs.is_empty());
        assert_eq!(updated.revision, workspace.revision + 2);
    }

    #[test]
    fn reference_dirs_can_be_shared_across_workspaces() {
        let root = tempfile::tempdir().unwrap();
        let docs = dir(root.path(), "docs");
        create_workspace(root.path(), "one", &[dir(root.path(), "alpha")]).unwrap();
        create_workspace(root.path(), "two", &[dir(root.path(), "beta")]).unwrap();

        add_reference_dir(root.path(), Some("one"), &docs, None, None).unwrap();
        add_reference_dir(root.path(), Some("two"), &docs, None, None).unwrap();

        let registry = load_registry(root.path()).unwrap();
        assert_eq!(registry.workspaces[0].reference_dirs.len(), 1);
        assert_eq!(registry.workspaces[1].reference_dirs.len(), 1);
    }

    #[test]
    fn rename_and_delete_honor_optimistic_lock() {
        let root = tempfile::tempdir().unwrap();
        let workspace =
            create_workspace(root.path(), "demo", &[dir(root.path(), "alpha")]).unwrap();
        assert_eq!(workspace.revision, 0);

        let renamed = rename_workspace(root.path(), "demo", "renamed", Some(0)).unwrap();
        assert_eq!(renamed.name, "renamed");
        assert_eq!(renamed.revision, 1);

        let error = rename_workspace(root.path(), "renamed", "again", Some(0)).unwrap_err();
        assert!(error.to_string().contains("was modified"), "{error}");

        let error = delete_workspace(root.path(), "renamed", Some(0)).unwrap_err();
        assert!(error.to_string().contains("was modified"), "{error}");

        let deleted = delete_workspace(root.path(), "renamed", Some(1)).unwrap();
        assert_eq!(deleted.id, workspace.id);
        assert!(load_registry(root.path()).unwrap().workspaces.is_empty());
        assert!(!root.path().join(&workspace.id).exists());
    }

    #[test]
    fn touch_last_used_does_not_bump_revision() {
        let root = tempfile::tempdir().unwrap();
        let workspace =
            create_workspace(root.path(), "demo", &[dir(root.path(), "alpha")]).unwrap();
        let before = workspace.last_used_at.clone();

        touch_last_used(root.path(), &workspace.id).unwrap();

        let reloaded = load_registry(root.path()).unwrap();
        assert_eq!(reloaded.workspaces[0].revision, 0);
        assert_ne!(reloaded.workspaces[0].last_used_at, before);
    }

    #[test]
    fn delete_workspace_does_not_traverse_unsafe_id() {
        let root = tempfile::tempdir().unwrap();
        let victim = dir(root.path(), "keep-me");
        let registry = WorkspaceRegistry {
            version: REGISTRY_VERSION,
            workspaces: vec![stub_workspace("..", "bad")],
        };
        write_json_unlocked(&registry_path(root.path()), &registry).unwrap();

        delete_workspace(root.path(), "bad", None).unwrap();
        assert!(
            victim.is_dir(),
            "unsafe workspace id must not delete parent"
        );
    }

    #[test]
    fn attach_member_rejects_overlap_with_reference_dir() {
        let root = tempfile::tempdir().unwrap();
        let member = dir(root.path(), "alpha");
        let docs = dir(root.path(), "docs");
        let nested = dir(&docs, "api");
        create_workspace(root.path(), "demo", &[member]).unwrap();
        add_reference_dir(root.path(), Some("demo"), &docs, Some("docs"), None).unwrap();

        let error = attach_member(root.path(), Some("demo"), &nested).unwrap_err();
        assert!(error.to_string().contains("overlaps reference"), "{error}");
    }

    #[test]
    fn reference_dir_rejects_duplicate_label_and_matches_display_label() {
        let root = tempfile::tempdir().unwrap();
        let member = dir(root.path(), "alpha");
        let docs_a = dir(root.path(), "docs-a");
        let docs_b = dir(root.path(), "docs-b");
        create_workspace(root.path(), "demo", &[member]).unwrap();

        add_reference_dir(root.path(), Some("demo"), &docs_a, Some("specs"), None).unwrap();
        let error =
            add_reference_dir(root.path(), Some("demo"), &docs_b, Some("specs"), None).unwrap_err();
        assert!(error.to_string().contains("already exists"), "{error}");

        add_reference_dir(root.path(), Some("demo"), &docs_b, None, None).unwrap();
        let updated = remove_reference_dir(root.path(), Some("demo"), "docs-b", None).unwrap();
        assert_eq!(updated.reference_dirs.len(), 1);

        let updated =
            remove_reference_dir_by_path(root.path(), Some("demo"), &docs_a, None).unwrap();
        assert!(updated.reference_dirs.is_empty());
    }

    #[test]
    fn touch_last_used_ignores_newer_registry_version() {
        let root = tempfile::tempdir().unwrap();
        let raw = r#"{"version": 99, "workspaces": []}"#;
        std::fs::write(registry_path(root.path()), raw).unwrap();
        touch_last_used(root.path(), "ws-1").unwrap();
        assert_eq!(
            std::fs::read_to_string(registry_path(root.path())).unwrap(),
            raw
        );
    }

    #[test]
    fn is_safe_workspace_id_rejects_trailing_separators_and_dot_segments() {
        assert!(is_safe_workspace_id("ws-1"));
        assert!(!is_safe_workspace_id(""));
        assert!(!is_safe_workspace_id("."));
        assert!(!is_safe_workspace_id(".."));
        assert!(!is_safe_workspace_id("foo/"));
        assert!(!is_safe_workspace_id("foo/."));
        assert!(!is_safe_workspace_id("foo\\bar"));
        assert!(!is_safe_workspace_id("foo\0bar"));
    }

    #[cfg(unix)]
    #[test]
    fn delete_workspace_does_not_follow_symlink_via_trailing_slash_id() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let sentinel = outside.path().join("keep.txt");
        std::fs::write(&sentinel, "important").unwrap();
        std::os::unix::fs::symlink(outside.path(), root.path().join("victim")).unwrap();

        let mut registry = WorkspaceRegistry::default();
        registry
            .workspaces
            .push(stub_workspace("victim/", "tampered"));
        save_registry(root.path(), &registry).unwrap();

        let deleted = delete_workspace(root.path(), "tampered", None).unwrap();
        assert_eq!(deleted.id, "victim/");
        assert!(
            sentinel.exists(),
            "symlink target contents must remain untouched"
        );
    }

    #[test]
    fn load_registry_reads_consistent_data_under_shared_lock() {
        let root = tempfile::tempdir().unwrap();
        let member = dir(root.path(), "alpha");
        create_workspace(root.path(), "demo", &[member]).unwrap();
        let loaded = load_registry(root.path()).unwrap();
        assert_eq!(loaded.workspaces.len(), 1);
        assert!(registry_path(root.path()).with_extension("lock").exists());
    }

    fn stub_workspace(id: &str, name: &str) -> Workspace {
        Workspace {
            id: id.to_owned(),
            name: name.to_owned(),
            project_id: None,
            port_base: DEFAULT_PORT_BASE,
            target_dir: None,
            created_at: "2024-01-01T00:00:00Z".to_owned(),
            last_used_at: None,
            revision: 0,
            members: Vec::new(),
            reference_dirs: Vec::new(),
        }
    }
}
