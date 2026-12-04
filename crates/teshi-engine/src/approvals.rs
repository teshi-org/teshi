//! Persisted ACP permission grants, scoped by workspace or working directory.
//!
//! Teshi's in-process ACP policy is still Manual / Auto / Bypass. This store
//! remembers an explicit "allow in this workspace / folder" choice so a later
//! `session/request_permission` in the same scope can be answered without
//! another prompt. Grants do not follow the user into a different workspace.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::app_data::app_data_dir;
use crate::fs_util::{with_exclusive_lock, with_shared_lock, write_json_unlocked};
use crate::workspace::{self, path_matches};

/// File name under the Teshi app-data directory.
pub const STORE_FILE: &str = "approvals.json";

/// Schema version written to [`ApprovalStore::version`].
pub const STORE_VERSION: u32 = 1;

/// Capability recorded for ACP `session/request_permission` grants.
pub const ACP_PERMISSION: &str = "acp_permission";

/// Where a remembered ACP permission applies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ApprovalScope {
    /// Every member of this workspace.
    Workspace {
        /// Stable workspace identity from the registry.
        id: String,
    },
    /// One unregistered project directory.
    Workdir {
        /// Normalized absolute directory.
        path: PathBuf,
    },
}

impl ApprovalScope {
    /// Whether `other` is the same workspace or the same directory.
    #[must_use]
    pub fn matches(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Workspace { id: left }, Self::Workspace { id: right }) => {
                !left.trim().is_empty() && left == right
            }
            (Self::Workdir { path: left }, Self::Workdir { path: right }) => {
                path_matches(left, right)
            }
            _ => false,
        }
    }
}

/// One remembered ACP permission grant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalGrant {
    /// Workspace or standalone directory this grant covers.
    pub scope: ApprovalScope,
    /// RFC 3339 timestamp.
    pub created_at: String,
    /// Granted capability; currently always [`ACP_PERMISSION`].
    pub capability: String,
}

/// On-disk grant list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalStore {
    /// Schema version of the on-disk file.
    pub version: u32,
    /// Grants in insertion order.
    #[serde(default)]
    pub grants: Vec<ApprovalGrant>,
}

impl Default for ApprovalStore {
    fn default() -> Self {
        Self {
            version: STORE_VERSION,
            grants: Vec::new(),
        }
    }
}

/// Path of the user-level approvals file.
///
/// # Errors
///
/// Returns an error when the app-data directory cannot be resolved.
pub fn store_path() -> Result<PathBuf> {
    Ok(app_data_dir()?.join(STORE_FILE))
}

/// Scope used for ACP permission prompts started from `dir`.
///
/// A registered workspace directory becomes [`ApprovalScope::Workspace`]. Any other
/// directory becomes [`ApprovalScope::Workdir`].
#[must_use]
pub fn scope_for_dir(dir: &Path) -> ApprovalScope {
    workspace::workspaces_dir(None)
        .ok()
        .and_then(|root| workspace::load_registry(&root).ok())
        .and_then(|registry| {
            workspace::workspace_for_path(&registry, dir).map(|workspace| {
                ApprovalScope::Workspace {
                    id: workspace.id.clone(),
                }
            })
        })
        .unwrap_or_else(|| ApprovalScope::Workdir {
            path: workspace::paths::comparable_path(dir),
        })
}

fn normalize_scope(scope: ApprovalScope) -> Result<ApprovalScope> {
    match scope {
        ApprovalScope::Workspace { id } => {
            let trimmed = id.trim();
            if trimmed.is_empty() {
                bail!("approval workspace id cannot be empty");
            }
            Ok(ApprovalScope::Workspace {
                id: trimmed.to_owned(),
            })
        }
        ApprovalScope::Workdir { path } => {
            if path.as_os_str().is_empty() {
                bail!("approval workdir path cannot be empty");
            }
            let normalized = workspace::paths::comparable_path(&path);
            if normalized.as_os_str().is_empty() {
                bail!("approval workdir path cannot be empty");
            }
            Ok(ApprovalScope::Workdir { path: normalized })
        }
    }
}

fn load_store_unlocked(path: &Path) -> Result<ApprovalStore> {
    let data = match std::fs::read_to_string(path) {
        Ok(data) => data,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ApprovalStore::default());
        }
        Err(error) => return Err(error).with_context(|| format!("read {}", path.display())),
    };
    let store: ApprovalStore =
        serde_json::from_str(&data).with_context(|| format!("parse {}", path.display()))?;
    if store.version > STORE_VERSION {
        bail!(
            "approval store version {} is newer than the supported version {STORE_VERSION}",
            store.version
        );
    }
    Ok(store)
}

/// Loads the grant list, treating a missing file as empty.
///
/// # Errors
///
/// Returns an error when the file exists but cannot be locked, read, or parsed,
/// or when its schema version is newer than [`STORE_VERSION`].
pub fn load_store(path: &Path) -> Result<ApprovalStore> {
    if let Err(error) = std::fs::symlink_metadata(path) {
        if error.kind() == std::io::ErrorKind::NotFound {
            return Ok(ApprovalStore::default());
        }
    }
    with_shared_lock(path, || load_store_unlocked(path))
}

/// Grants currently stored at `path`.
///
/// # Errors
///
/// Returns an error when the store cannot be read.
pub fn list_grants(path: &Path) -> Result<Vec<ApprovalGrant>> {
    Ok(load_store(path)?.grants)
}

/// Whether `scope` already has an ACP permission grant.
///
/// # Errors
///
/// Returns an error when the store cannot be read.
pub fn has_grant(path: &Path, scope: &ApprovalScope, capability: &str) -> Result<bool> {
    if capability.trim().is_empty() {
        return Ok(false);
    }
    Ok(load_store(path)?
        .grants
        .iter()
        .any(|grant| grant.capability == capability && grant.scope.matches(scope)))
}

/// Convenience for [`has_grant`] against the user-level store and `dir`'s scope.
#[must_use]
pub fn has_acp_grant_for(dir: &Path) -> bool {
    if dir.as_os_str().is_empty() {
        return false;
    }
    store_path()
        .and_then(|path| has_grant(&path, &scope_for_dir(dir), ACP_PERMISSION))
        .unwrap_or(false)
}

/// Records an ACP permission grant for `scope`, ignoring duplicates.
///
/// # Errors
///
/// Returns an error when `scope` or `capability` is empty, or when the store
/// cannot be locked or written.
pub fn remember(path: &Path, scope: ApprovalScope, capability: &str) -> Result<ApprovalGrant> {
    if capability.trim().is_empty() {
        bail!("approval capability cannot be empty");
    }
    let scope = normalize_scope(scope)?;
    with_exclusive_lock(path, || {
        let mut store = load_store_unlocked(path)?;
        if let Some(existing) = store
            .grants
            .iter()
            .find(|grant| grant.capability == capability && grant.scope.matches(&scope))
            .cloned()
        {
            return Ok(existing);
        }
        let grant = ApprovalGrant {
            scope,
            created_at: chrono::Utc::now().to_rfc3339(),
            capability: capability.to_owned(),
        };
        store.version = STORE_VERSION;
        store.grants.push(grant.clone());
        write_json_unlocked(path, &store)?;
        Ok(grant)
    })
}

/// Records an ACP permission grant for the workspace or folder owning `dir`.
///
/// # Errors
///
/// Returns an error when `dir` is empty or the store cannot be resolved or written.
pub fn remember_acp_permission(dir: &Path) -> Result<ApprovalGrant> {
    if dir.as_os_str().is_empty() {
        bail!("approval directory path cannot be empty");
    }
    remember(&store_path()?, scope_for_dir(dir), ACP_PERMISSION)
}

/// Filter used by `teshi approval list|clear`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalFilter {
    /// Every stored grant.
    All,
    /// Grants whose workspace id matches.
    Workspace(String),
    /// Grants whose workdir matches `path`.
    Workdir(PathBuf),
}

impl ApprovalFilter {
    fn matches(&self, grant: &ApprovalGrant) -> bool {
        match self {
            Self::All => true,
            Self::Workspace(id) => matches!(
                &grant.scope,
                ApprovalScope::Workspace { id: grant_id } if grant_id == id
            ),
            Self::Workdir(path) => matches!(
                &grant.scope,
                ApprovalScope::Workdir { path: grant_path } if path_matches(path, grant_path)
            ),
        }
    }
}

/// Grants matching `filter`.
///
/// # Errors
///
/// Returns an error when the store cannot be read.
pub fn list_matching(path: &Path, filter: &ApprovalFilter) -> Result<Vec<ApprovalGrant>> {
    Ok(load_store(path)?
        .grants
        .into_iter()
        .filter(|grant| filter.matches(grant))
        .collect())
}

/// Removes grants matching `filter`. Returns how many were deleted.
///
/// # Errors
///
/// Returns an error when the store cannot be locked or written.
pub fn clear_matching(path: &Path, filter: &ApprovalFilter) -> Result<usize> {
    with_exclusive_lock(path, || {
        let mut store = load_store_unlocked(path)?;
        let before = store.grants.len();
        store.grants.retain(|grant| !filter.matches(grant));
        let removed = before - store.grants.len();
        if removed > 0 {
            store.version = STORE_VERSION;
            write_json_unlocked(path, &store)?;
        }
        Ok(removed)
    })
}

/// Resolves `--workspace` to a filter, requiring a unique workspace.
///
/// # Errors
///
/// Returns an error when the workspace cannot be resolved.
pub fn workspace_filter(reference: &str) -> Result<ApprovalFilter> {
    let root = workspace::workspaces_dir(None)?;
    let registry = workspace::load_registry(&root)?;
    let workspace = workspace::resolve_workspace_ref(&registry, reference)
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    Ok(ApprovalFilter::Workspace(workspace.id.clone()))
}

/// Resolves `--workspace` against the workspace registry, falling back to an
/// exact stored workspace id in `store_path` so grants orphaned by a deleted
/// workspace can still be listed or cleared individually.
///
/// # Errors
///
/// Returns an error when `reference` matches neither a registered workspace nor
/// a stored workspace grant id.
pub fn workspace_filter_for_store(store_path: &Path, reference: &str) -> Result<ApprovalFilter> {
    match workspace_filter(reference) {
        Ok(filter) => Ok(filter),
        Err(registry_error) => {
            let trimmed = reference.trim();
            if !trimmed.is_empty()
                && load_store(store_path)?.grants.iter().any(|grant| {
                    matches!(
                        &grant.scope,
                        ApprovalScope::Workspace { id } if id == trimmed
                    )
                })
            {
                return Ok(ApprovalFilter::Workspace(trimmed.to_owned()));
            }
            Err(registry_error)
        }
    }
}

/// Resolves `--workdir` to a filter.
///
/// # Errors
///
/// Returns an error when the path is empty or cannot be normalized.
pub fn workdir_filter(path: &Path) -> Result<ApprovalFilter> {
    if path.as_os_str().is_empty() {
        bail!("workdir path must not be empty");
    }
    let _ = workspace::normalize_literal_path(path)?;
    Ok(ApprovalFilter::Workdir(workspace::paths::comparable_path(
        path,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(STORE_FILE);
        (dir, path)
    }

    #[test]
    fn remember_is_idempotent_per_scope() {
        let (_dir, path) = temp_store();
        let scope = ApprovalScope::Workspace { id: "ws-1".into() };
        remember(&path, scope.clone(), ACP_PERMISSION).unwrap();
        remember(&path, scope.clone(), ACP_PERMISSION).unwrap();
        let grants = list_grants(&path).unwrap();
        assert_eq!(grants.len(), 1);
        assert!(has_grant(&path, &scope, ACP_PERMISSION).unwrap());
        assert!(!has_grant(
            &path,
            &ApprovalScope::Workspace { id: "other".into() },
            ACP_PERMISSION
        )
        .unwrap());
    }

    #[test]
    fn workspace_and_workdir_grants_do_not_overlap() {
        let (_dir, path) = temp_store();
        let folder = tempfile::tempdir().unwrap();
        remember(
            &path,
            ApprovalScope::Workspace { id: "ws-1".into() },
            ACP_PERMISSION,
        )
        .unwrap();
        remember(
            &path,
            ApprovalScope::Workdir {
                path: folder.path().to_path_buf(),
            },
            ACP_PERMISSION,
        )
        .unwrap();
        assert_eq!(list_grants(&path).unwrap().len(), 2);
        assert_eq!(
            clear_matching(&path, &ApprovalFilter::Workspace("ws-1".into())).unwrap(),
            1
        );
        assert_eq!(list_grants(&path).unwrap().len(), 1);
        assert_eq!(clear_matching(&path, &ApprovalFilter::All).unwrap(), 1);
        assert!(list_grants(&path).unwrap().is_empty());
    }

    #[test]
    fn missing_store_lists_as_empty() {
        let (_dir, path) = temp_store();
        assert!(list_grants(&path).unwrap().is_empty());
        assert!(!has_grant(
            &path,
            &ApprovalScope::Workspace {
                id: "missing".into()
            },
            ACP_PERMISSION
        )
        .unwrap());
    }

    #[test]
    fn workdir_filter_matches_canonical_and_literal_paths() {
        let (_dir, path) = temp_store();
        let folder = tempfile::tempdir().unwrap();
        let canonical = dunce::canonicalize(folder.path()).unwrap();
        remember(
            &path,
            ApprovalScope::Workdir {
                path: canonical.clone(),
            },
            ACP_PERMISSION,
        )
        .unwrap();
        assert_eq!(
            list_matching(&path, &ApprovalFilter::Workdir(folder.path().to_path_buf()))
                .unwrap()
                .len(),
            1
        );
        assert!(has_grant(
            &path,
            &ApprovalScope::Workdir { path: canonical },
            ACP_PERMISSION
        )
        .unwrap());
    }

    struct EnvRestore {
        key: &'static str,
        previous: Option<std::ffi::OsString>,
    }

    impl EnvRestore {
        fn set(key: &'static str, value: &Path) -> Self {
            let previous = std::env::var_os(key);
            // SAFETY: callers hold TEST_ENV_LOCK.
            unsafe { std::env::set_var(key, value) };
            Self { key, previous }
        }
    }

    impl Drop for EnvRestore {
        fn drop(&mut self) {
            match &self.previous {
                Some(value) => unsafe { std::env::set_var(self.key, value) },
                None => unsafe { std::env::remove_var(self.key) },
            }
        }
    }

    #[test]
    fn unknown_workspace_filter_fails() {
        let root = tempfile::tempdir().unwrap();
        let _guard = crate::app_data::test_env_lock();
        let _restore = EnvRestore::set(workspace::WORKSPACES_DIR_ENV, root.path());
        let error = workspace_filter("missing").unwrap_err();
        assert!(error.to_string().contains("unknown workspace"), "{error}");
    }

    #[test]
    fn future_store_version_is_rejected_without_overwriting() {
        let (_dir, path) = temp_store();
        let original = r#"{"version": 99, "grants": []}"#;
        std::fs::write(&path, original).unwrap();
        let error = remember(
            &path,
            ApprovalScope::Workspace { id: "ws-1".into() },
            ACP_PERMISSION,
        )
        .unwrap_err();
        assert!(error.to_string().contains("newer than"), "{error}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    }

    #[test]
    fn orphaned_workspace_grant_can_still_be_filtered_via_store() {
        let root = tempfile::tempdir().unwrap();
        let (_dir, path) = temp_store();
        remember(
            &path,
            ApprovalScope::Workspace {
                id: "deleted-ws-id".into(),
            },
            ACP_PERMISSION,
        )
        .unwrap();
        let _guard = crate::app_data::test_env_lock();
        let _restore = EnvRestore::set(workspace::WORKSPACES_DIR_ENV, root.path());
        let filter = workspace_filter_for_store(&path, "deleted-ws-id").unwrap();
        assert_eq!(clear_matching(&path, &filter).unwrap(), 1);
        assert!(list_grants(&path).unwrap().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn symlink_workdir_grant_matches_and_clears_symmetrically() {
        let (_dir, path) = temp_store();
        let root = tempfile::tempdir().unwrap();
        let real = root.path().join("real");
        std::fs::create_dir_all(&real).unwrap();
        let link = root.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        remember(
            &path,
            ApprovalScope::Workdir { path: link.clone() },
            ACP_PERMISSION,
        )
        .unwrap();
        assert!(has_grant(
            &path,
            &ApprovalScope::Workdir { path: real.clone() },
            ACP_PERMISSION
        )
        .unwrap());
        assert_eq!(
            clear_matching(&path, &ApprovalFilter::Workdir(real)).unwrap(),
            1
        );
    }

    #[test]
    fn empty_paths_ids_and_capabilities_are_rejected_and_never_match_cwd() {
        assert!(workspace::normalize_literal_path(Path::new("")).is_err());
        assert!(workspace::paths::comparable_path(Path::new(""))
            .as_os_str()
            .is_empty());

        let (_dir, path) = temp_store();
        assert!(remember(
            &path,
            ApprovalScope::Workdir {
                path: PathBuf::new()
            },
            ACP_PERMISSION
        )
        .is_err());
        assert!(remember(
            &path,
            ApprovalScope::Workspace { id: "   ".into() },
            ACP_PERMISSION
        )
        .is_err());
        assert!(remember(&path, ApprovalScope::Workspace { id: "ws-1".into() }, "").is_err());

        let cwd = std::env::current_dir().unwrap();
        remember(&path, ApprovalScope::Workdir { path: cwd }, ACP_PERMISSION).unwrap();
        assert!(!has_grant(
            &path,
            &ApprovalScope::Workdir {
                path: PathBuf::new()
            },
            ACP_PERMISSION
        )
        .unwrap());
        assert!(!has_acp_grant_for(Path::new("")));
        assert!(remember_acp_permission(Path::new("")).is_err());
    }
}
