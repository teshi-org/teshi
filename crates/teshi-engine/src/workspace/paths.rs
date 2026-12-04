//! Path comparison for workspace directories and reference directories.
//!
//! Member registration still requires a live directory. After that, a path may
//! disappear on disk; matching then falls back to a normalized literal so the
//! workspace can still be edited or deleted.

use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Context, Result};

use super::{ReferenceDir, Workspace, WorkspaceMember};

/// Members and reference directories classified by whether they currently exist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedWorkspacePaths {
    /// Members whose directories still exist.
    pub available_members: Vec<WorkspaceMember>,
    /// Members whose directories are missing or no longer directories.
    pub missing_members: Vec<WorkspaceMember>,
    /// Reference directories that still exist.
    pub available_refs: Vec<ReferenceDir>,
    /// Reference directories that are missing or no longer directories.
    pub missing_refs: Vec<ReferenceDir>,
}

impl ResolvedWorkspacePaths {
    /// Whether the first registered member is currently missing.
    #[must_use]
    pub fn primary_missing(&self, workspace: &Workspace) -> bool {
        workspace.members.first().is_some_and(|primary| {
            self.missing_members
                .iter()
                .any(|member| member.path == primary.path)
        })
    }
}

/// Expands a leading `~` to the current user's home directory.
///
/// Paths that do not start with `~` are returned unchanged. Home resolution
/// failures also leave the path unchanged so callers can still report a useful
/// "not a directory" error.
#[must_use]
pub fn expand_user_path(path: &Path) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path.to_path_buf();
    };
    if text == "~" {
        return dirs::home_dir().unwrap_or_else(|| path.to_path_buf());
    }
    let rest = text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\"));
    if let (Some(rest), Some(home)) = (rest, dirs::home_dir()) {
        let trimmed = rest.trim_start_matches(['/', '\\']);
        if trimmed.is_empty() {
            return home;
        }
        let has_absolute_prefix = Path::new(trimmed)
            .components()
            .any(|component| matches!(component, Component::RootDir | Component::Prefix(_)));
        if !has_absolute_prefix {
            return home.join(trimmed);
        }
    }
    path.to_path_buf()
}

/// Absolute path with `.` / `..` collapsed, without requiring the directory to exist.
///
/// # Errors
///
/// Returns an error when `path` is empty or the current directory cannot be
/// resolved for a relative path.
pub fn normalize_literal_path(path: &Path) -> Result<PathBuf> {
    if path.as_os_str().is_empty() {
        bail!("path cannot be empty");
    }
    let expanded = expand_user_path(path);
    Ok(collapse_dot_components(absolute(&expanded)?))
}

/// Canonicalizes an existing directory, expanding `~` first.
///
/// # Errors
///
/// Returns an error when the path cannot be resolved or is not a directory.
pub fn require_existing_dir(path: &Path) -> Result<PathBuf> {
    let expanded = expand_user_path(path);
    let canonical = dunce::canonicalize(&expanded)
        .with_context(|| format!("resolve directory {}", path.display()))?;
    if !canonical.is_dir() {
        bail!("not a directory: {}", path.display());
    }
    Ok(canonical)
}

/// True when `query` identifies the stored `candidate` path.
///
/// Both sides are normalized symmetrically: live paths match after
/// canonicalization, and missing paths canonicalize their longest existing
/// ancestor so deleted entries under symlinked parents (such as `/var` or
/// `/tmp`) still match. Empty paths never match.
#[must_use]
pub fn path_matches(query: &Path, candidate: &Path) -> bool {
    if query.as_os_str().is_empty() || candidate.as_os_str().is_empty() {
        return false;
    }
    let left = comparable_path(query);
    let right = comparable_path(candidate);
    paths_equal(&left, &right)
}

/// True when two directories are the same or one contains the other.
#[must_use]
pub fn paths_overlap(left: &Path, right: &Path) -> bool {
    if left.as_os_str().is_empty() || right.as_os_str().is_empty() {
        return false;
    }
    let left = comparable_path(left);
    let right = comparable_path(right);
    path_starts_with(&left, &right) || path_starts_with(&right, &left)
}

/// Classifies each member and reference directory as available or missing.
#[must_use]
pub fn resolve_workspace_paths(workspace: &Workspace) -> ResolvedWorkspacePaths {
    let mut available_members = Vec::new();
    let mut missing_members = Vec::new();
    for member in &workspace.members {
        if dir_exists(&member.path) {
            available_members.push(member.clone());
        } else {
            missing_members.push(member.clone());
        }
    }
    let mut available_refs = Vec::new();
    let mut missing_refs = Vec::new();
    for reference in &workspace.reference_dirs {
        if dir_exists(&reference.path) {
            available_refs.push(reference.clone());
        } else {
            missing_refs.push(reference.clone());
        }
    }
    ResolvedWorkspacePaths {
        available_members,
        missing_members,
        available_refs,
        missing_refs,
    }
}

/// First workspace directory that currently exists.
#[must_use]
pub fn first_available_member(workspace: &Workspace) -> Option<&WorkspaceMember> {
    workspace
        .members
        .iter()
        .find(|member| dir_exists(&member.path))
}

fn dir_exists(path: &Path) -> bool {
    dunce::canonicalize(path).is_ok_and(|canonical| canonical.is_dir())
}

/// Returns the canonical comparison key used by [`path_matches`].
#[must_use]
pub fn comparable_path(path: &Path) -> PathBuf {
    if path.as_os_str().is_empty() {
        return PathBuf::new();
    }
    let expanded = expand_user_path(path);
    if let Ok(canonical) = dunce::canonicalize(&expanded) {
        return canonical;
    }
    let literal = normalize_literal_path(&expanded).unwrap_or(expanded);
    canonicalize_longest_existing_ancestor(&literal)
}

fn canonicalize_longest_existing_ancestor(path: &Path) -> PathBuf {
    for ancestor in path.ancestors() {
        if ancestor.as_os_str().is_empty() {
            break;
        }
        if let Ok(canonical) = dunce::canonicalize(ancestor) {
            if let Ok(suffix) = path.strip_prefix(ancestor) {
                return if suffix.as_os_str().is_empty() {
                    canonical
                } else {
                    canonical.join(suffix)
                };
            }
        }
    }
    path.to_path_buf()
}

fn paths_equal(left: &Path, right: &Path) -> bool {
    #[cfg(windows)]
    {
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

fn path_starts_with(path: &Path, base: &Path) -> bool {
    #[cfg(windows)]
    {
        let mut path_components = path.components();
        for base_component in base.components() {
            let Some(path_component) = path_components.next() else {
                return false;
            };
            if !path_component
                .as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&base_component.as_os_str().to_string_lossy())
            {
                return false;
            }
        }
        true
    }
    #[cfg(not(windows))]
    {
        path.starts_with(base)
    }
}

pub(crate) fn absolute(path: &Path) -> Result<PathBuf> {
    if path.is_absolute() {
        return Ok(path.to_path_buf());
    }
    let cwd = std::env::current_dir().context("resolve current directory")?;
    Ok(cwd.join(path))
}

fn collapse_dot_components(path: PathBuf) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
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
    fn overlapping_parent_and_child_are_rejected() {
        let root = tempfile::tempdir().unwrap();
        let parent = dir(root.path(), "docs");
        let child = dir(&parent, "api");
        assert!(paths_overlap(&parent, &child));
        assert!(paths_overlap(&child, &parent));
    }

    #[test]
    fn sibling_directories_do_not_overlap() {
        let root = tempfile::tempdir().unwrap();
        let left = dir(root.path(), "alpha");
        let right = dir(root.path(), "beta");
        assert!(!paths_overlap(&left, &right));
    }

    #[test]
    fn prefix_name_does_not_count_as_overlap() {
        let root = tempfile::tempdir().unwrap();
        let foo = dir(root.path(), "foo");
        let foobar = dir(root.path(), "foobar");
        assert!(!paths_overlap(&foo, &foobar));
    }

    #[test]
    fn missing_path_matches_stored_literal() {
        let root = tempfile::tempdir().unwrap();
        let missing = root.path().join("gone");
        let query = missing.join(".").join("..").join("gone");
        assert!(path_matches(&query, &missing));
    }

    #[test]
    fn redundant_segments_match_an_existing_directory() {
        let root = tempfile::tempdir().unwrap();
        let member = dir(root.path(), "alpha");
        let query = member.join("..").join("alpha");
        assert!(path_matches(&query, &dunce::canonicalize(&member).unwrap()));
    }

    #[test]
    fn empty_path_never_matches_or_overlaps() {
        let cwd = std::env::current_dir().unwrap();
        assert!(!path_matches(Path::new(""), &cwd));
        assert!(!path_matches(&cwd, Path::new("")));
        assert!(!paths_overlap(Path::new(""), &cwd));
        assert!(!paths_overlap(&cwd, Path::new("")));
    }

    #[test]
    fn expand_user_path_prevents_double_slash_escape() {
        if let Some(home) = dirs::home_dir() {
            assert_eq!(expand_user_path(Path::new("~")), home);
            assert_eq!(
                expand_user_path(Path::new("~//etc/passwd")),
                home.join("etc/passwd")
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn path_matches_is_symmetric_for_symlinks_and_missing_children() {
        let root = tempfile::tempdir().unwrap();
        let real_parent = dir(root.path(), "real");
        let real_child = dir(&real_parent, "alpha");
        let link_parent = root.path().join("link");
        std::os::unix::fs::symlink(&real_parent, &link_parent).unwrap();
        let link_child = link_parent.join("alpha");

        assert!(path_matches(&real_child, &link_child));
        assert!(path_matches(&link_child, &real_child));

        std::fs::remove_dir_all(&real_child).unwrap();
        assert!(path_matches(&real_child, &link_child));
        assert!(path_matches(&link_child, &real_child));
    }
}
