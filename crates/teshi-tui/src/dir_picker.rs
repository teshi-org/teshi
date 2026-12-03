//! Lightweight directory picker opened from the AI composer's top-left border.
//!
//! Selecting a directory changes only the conversation's working directory
//! (or opens a new conversation in that directory when the active one already
//! has history), leaving the workspace and existing chat transcripts intact.

use std::path::{Path, PathBuf};

use teshi_engine::RecentProjectEntry;
use teshi_engine::workspace::{Workspace, WorkspaceMember, path_matches, require_existing_dir};

use crate::authoring_tab::{CursorMotion, LineInput};

/// Active view of the lightweight directory picker overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DirPickerView {
    /// Overlay is hidden.
    #[default]
    Closed,
    /// Select from workspace members, current directory, or recent directories.
    List,
    /// Enter any local directory path manually.
    InputPath,
}

/// One candidate directory row in [`DirPickerState`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirPickerEntry {
    /// Short display title (member label, folder name, or unassigned label).
    pub title: String,
    /// Canonical or recorded directory path (empty when `is_unassigned`).
    pub path: PathBuf,
    /// True when this directory is a member of the active workspace.
    pub is_member: bool,
    /// True when this row represents an unassigned / project-free conversation.
    pub is_unassigned: bool,
    /// True when this directory matches the selected conversation's directory.
    pub is_current: bool,
}

/// Overlay state for the composer directory picker.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DirPickerState {
    /// Visible card, or [`DirPickerView::Closed`].
    pub view: DirPickerView,
    /// Candidate directories shown in [`DirPickerView::List`].
    pub entries: Vec<DirPickerEntry>,
    /// Highlighted row in [`DirPickerView::List`].
    pub selection: usize,
    /// Custom path input buffer for [`DirPickerView::InputPath`].
    pub path_input: LineInput,
    /// Validation error displayed inside the input form.
    pub form_error: Option<String>,
}

impl DirPickerState {
    /// Whether the directory picker currently owns input.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.view != DirPickerView::Closed
    }

    /// Whether the manual path input field currently captures typing.
    #[must_use]
    pub fn is_form(&self) -> bool {
        self.view == DirPickerView::InputPath
    }

    /// Populate candidate directories and open the picker list.
    pub fn open(
        &mut self,
        current_agent_dir: &Path,
        current_unassigned: bool,
        project_root: &Path,
        workspace: Option<&Workspace>,
        recent: Vec<RecentProjectEntry>,
    ) {
        self.form_error = None;
        self.path_input = LineInput::new("");
        self.entries.clear();

        if let Some(ws) = workspace {
            for member in &ws.members {
                if member.path.is_dir() {
                    self.push_unique(
                        member_label(member),
                        member.path.clone(),
                        true,
                        current_agent_dir,
                        current_unassigned,
                    );
                }
            }
        }

        if !current_unassigned && current_agent_dir.is_dir() {
            self.push_unique(
                dir_display_name(current_agent_dir),
                current_agent_dir.to_path_buf(),
                false,
                current_agent_dir,
                current_unassigned,
            );
        }

        if project_root.is_dir() {
            self.push_unique(
                dir_display_name(project_root),
                project_root.to_path_buf(),
                false,
                current_agent_dir,
                current_unassigned,
            );
        }

        for entry in recent {
            let path = PathBuf::from(&entry.root);
            if path.is_dir() {
                self.push_unique(
                    entry.display_name,
                    path,
                    false,
                    current_agent_dir,
                    current_unassigned,
                );
            }
        }

        self.entries.push(DirPickerEntry {
            title: crate::i18n::t("workspace.sidebar.unspecified").to_string(),
            path: PathBuf::new(),
            is_member: false,
            is_unassigned: true,
            is_current: current_unassigned,
        });

        self.selection = self
            .entries
            .iter()
            .position(|entry| entry.is_current)
            .unwrap_or(0);
        self.view = DirPickerView::List;
    }

    fn push_unique(
        &mut self,
        title: String,
        path: PathBuf,
        is_member: bool,
        current_agent_dir: &Path,
        current_unassigned: bool,
    ) {
        if self
            .entries
            .iter()
            .any(|existing| !existing.is_unassigned && path_matches(&existing.path, &path))
        {
            return;
        }
        let is_current = !current_unassigned && path_matches(&path, current_agent_dir);
        self.entries.push(DirPickerEntry {
            title,
            path,
            is_member,
            is_unassigned: false,
            is_current,
        });
    }

    /// Hide the overlay and reset transient drafts.
    pub fn close(&mut self) {
        *self = Self::default();
    }

    /// Move the highlighted row by `delta`, clamped to the list bounds.
    pub fn move_selection(&mut self, delta: isize) {
        if self.entries.is_empty() {
            self.selection = 0;
            return;
        }
        self.selection = if delta.is_negative() {
            self.selection.saturating_sub(delta.unsigned_abs())
        } else {
            self.selection
                .saturating_add(delta as usize)
                .min(self.entries.len() - 1)
        };
    }

    /// Highlight row `index`, clamped to the list bounds.
    pub fn select(&mut self, index: usize) {
        self.selection = if self.entries.is_empty() {
            0
        } else {
            index.min(self.entries.len() - 1)
        };
    }

    /// Currently highlighted entry in [`DirPickerView::List`].
    #[must_use]
    pub fn selected_entry(&self) -> Option<&DirPickerEntry> {
        self.entries.get(self.selection)
    }

    /// Switch to manual directory path input.
    pub fn begin_input_path(&mut self) {
        self.form_error = None;
        self.path_input = LineInput::new("");
        self.view = DirPickerView::InputPath;
    }

    /// Return from manual path input to the directory list.
    pub fn cancel_input_path(&mut self) {
        self.form_error = None;
        self.path_input = LineInput::new("");
        self.view = DirPickerView::List;
    }

    /// Insert `ch` into the path field.
    pub fn insert_char(&mut self, ch: char) {
        self.form_error = None;
        self.path_input.insert(ch);
    }

    /// Delete the character before the caret.
    pub fn backspace(&mut self) {
        self.form_error = None;
        self.path_input.backspace();
    }

    /// Delete the character at the caret.
    pub fn delete_char(&mut self) {
        self.form_error = None;
        self.path_input.delete();
    }

    /// Clear the entire path field (`Ctrl+U`).
    pub fn clear_input(&mut self) {
        self.form_error = None;
        self.path_input = LineInput::new("");
    }

    /// Delete the word before the caret (`Ctrl+W`).
    pub fn delete_word_back(&mut self) {
        self.form_error = None;
        self.path_input.delete_word_back();
    }

    /// Move the caret inside the path field.
    pub fn move_cursor(&mut self, motion: CursorMotion) {
        self.path_input.move_cursor(motion);
    }

    /// Validate and canonicalize the typed directory path relative to `base_dir`.
    pub fn resolve_input_path(&self, base_dir: &Path) -> Result<PathBuf, String> {
        let trimmed = self.path_input.text().trim();
        if trimmed.is_empty() {
            return Err(crate::i18n::t("dir.picker.error.empty").to_string());
        }
        let raw = Path::new(trimmed);
        let candidate = if trimmed.starts_with('~') || raw.is_absolute() {
            raw.to_path_buf()
        } else {
            base_dir.join(raw)
        };
        require_existing_dir(&candidate).map_err(|error| {
            crate::i18n::fill(
                crate::i18n::t("dir.picker.error.invalid"),
                &[("error", &error.to_string())],
            )
        })
    }
}

/// Short display name for a directory path.
#[must_use]
pub fn dir_display_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| path.display().to_string())
}

fn member_label(member: &WorkspaceMember) -> String {
    match &member.branch {
        Some(branch) => format!("{} @ {branch}", member.name),
        None => member.name.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use teshi_engine::workspace::create_workspace;

    #[test]
    fn open_lists_workspace_members_then_recent_without_duplicates() {
        let root = tempfile::tempdir().unwrap();
        let member_a = root.path().join("alpha");
        let member_b = root.path().join("beta");
        let other = root.path().join("gamma");
        std::fs::create_dir_all(&member_a).unwrap();
        std::fs::create_dir_all(&member_b).unwrap();
        std::fs::create_dir_all(&other).unwrap();

        let ws_root = root.path().join("ws");
        let ws = create_workspace(&ws_root, "demo", &[member_a.clone(), member_b.clone()]).unwrap();

        let recent = vec![
            RecentProjectEntry {
                root: member_b.display().to_string(),
                display_name: "beta".into(),
                last_opened_ms: 1,
            },
            RecentProjectEntry {
                root: other.display().to_string(),
                display_name: "gamma".into(),
                last_opened_ms: 2,
            },
        ];

        let mut picker = DirPickerState::default();
        picker.open(&member_b, false, &member_a, Some(&ws), recent);

        assert_eq!(picker.entries.len(), 4);
        assert!(picker.entries[0].is_member);
        assert!(picker.entries[1].is_member);
        assert!(picker.entries[1].is_current);
        assert_eq!(picker.selection, 1);
        assert!(!picker.entries[2].is_member);
        assert_eq!(picker.entries[2].title, "gamma");
        assert!(picker.entries[3].is_unassigned);
    }

    #[test]
    fn resolve_input_path_supports_relative_and_rejects_missing_dir() {
        let root = tempfile::tempdir().unwrap();
        let sub = root.path().join("sub");
        std::fs::create_dir_all(&sub).unwrap();

        let mut picker = DirPickerState::default();
        picker.begin_input_path();
        picker.path_input = LineInput::new("sub");
        let resolved = picker.resolve_input_path(root.path()).unwrap();
        assert!(path_matches(&resolved, &sub));

        picker.path_input = LineInput::new("does-not-exist");
        assert!(picker.resolve_input_path(root.path()).is_err());
    }
}
