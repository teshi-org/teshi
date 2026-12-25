//! TUI workspace inspector opened by `/workspace`.
//!
//! Browse lists every registered workspace. Detail lists that workspace's
//! directories and reference directories so the user can switch, rename, add a
//! reference, or unregister without leaving the AI tab.

#[cfg(not(test))]
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
#[cfg(not(test))]
use std::time::{Duration, Instant};

use teshi_engine::workspace::{
    ReferenceDir, ResolvedWorkspacePaths, Workspace, WorkspaceMember, WorkspaceRegistry,
    comparable_path, path_matches, resolve_workspace_paths,
};

use crate::authoring_tab::{CursorMotion, LineInput};

/// Which card the workspace overlay is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorkspacePanelView {
    /// Overlay is hidden.
    #[default]
    Closed,
    /// All workspaces, sorted like the project picker.
    Browse,
    /// Directories then reference directories of one workspace.
    Detail,
    /// Create a new workspace with name and primary directory.
    Create,
    /// Add a directory to the inspected workspace.
    AddMember,
    /// Create a linked git worktree and enter it.
    CreateWorktree,
    /// Rename the workspace shown in detail, or the browse selection.
    Rename,
    /// Path + optional label for a new reference directory.
    AddRef,
    /// Confirm unregistering the selected workspace.
    ConfirmDelete,
    /// Confirm removing the selected reference directory.
    ConfirmRemoveRef,
    /// Confirm archiving/removing the selected directory.
    ConfirmArchiveMember,
}

/// One selectable row on the detail card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DetailRow {
    /// A writable workspace directory.
    Member {
        /// Index into [`Workspace::members`].
        index: usize,
        /// Whether the directory is missing on disk.
        missing: bool,
    },
    /// A read-only reference directory.
    Reference {
        /// Index into [`Workspace::reference_dirs`].
        index: usize,
        /// Whether the directory is missing on disk.
        missing: bool,
    },
}

impl DetailRow {
    /// True when this row is a reference directory.
    #[must_use]
    pub fn is_reference(&self) -> bool {
        matches!(self, Self::Reference { .. })
    }
}

/// Overlay state for `/workspace`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspacePanelState {
    /// Visible card, or [`WorkspacePanelView::Closed`].
    pub view: WorkspacePanelView,
    /// Workspaces in picker order (current first, then last used).
    pub workspaces: Vec<Workspace>,
    /// Workspace owning the TUI project, when any.
    pub current_id: Option<String>,
    /// Highlighted row in browse or detail.
    pub selection: usize,
    /// Workspace shown on the detail card.
    pub detail_id: Option<String>,
    /// New workspace name draft.
    pub create_name: LineInput,
    /// New workspace primary directory draft.
    pub create_dir: LineInput,
    /// Focused create field: 0 = name, 1 = directory.
    pub create_focus: usize,
    /// Member directory path draft for `AddMember`.
    pub member_path: LineInput,
    /// Source repository directory for `CreateWorktree`.
    pub worktree_repo_dir: PathBuf,
    /// New branch name draft for `CreateWorktree`.
    pub worktree_branch: LineInput,
    /// Optional base branch/revision draft for `CreateWorktree`.
    pub worktree_base: LineInput,
    /// Target worktree directory draft for `CreateWorktree`.
    pub worktree_path: LineInput,
    /// Focused worktree field: 0 = branch, 1 = base, 2 = path.
    pub worktree_focus: usize,
    /// Whether the user edited `worktree_path` manually.
    pub worktree_path_customized: bool,
    /// Whether canceling `CreateWorktree` should return to the workspace overlay.
    pub worktree_return_to_panel: bool,
    /// Rename draft.
    pub rename: LineInput,
    /// Reference-directory path draft.
    pub add_path: LineInput,
    /// Optional reference-directory label draft.
    pub add_label: LineInput,
    /// Focused add-ref field: 0 = path, 1 = label.
    pub add_focus: usize,
    /// Validation or persistence error shown inside the active form.
    pub form_error: Option<String>,
    /// Workspace id pinned by an open rename or delete flow.
    pub action_workspace_id: Option<String>,
    /// Member name pinned by an open archive-member confirmation.
    pub archive_member_name: Option<String>,
    /// Reference path pinned by an open remove-reference confirmation.
    pub remove_ref_path: Option<PathBuf>,
    /// Cached worktree check for the member pending archive confirmation.
    pub archive_member_is_worktree: bool,
    /// Cached path resolution per workspace id, populated on open/refresh.
    pub resolved: HashMap<String, ResolvedWorkspacePaths>,
}

impl Default for WorkspacePanelState {
    fn default() -> Self {
        Self {
            view: WorkspacePanelView::Closed,
            workspaces: Vec::new(),
            current_id: None,
            selection: 0,
            detail_id: None,
            create_name: LineInput::new(""),
            create_dir: LineInput::new(""),
            create_focus: 0,
            member_path: LineInput::new(""),
            worktree_repo_dir: PathBuf::new(),
            worktree_branch: LineInput::new(""),
            worktree_base: LineInput::new(""),
            worktree_path: LineInput::new(""),
            worktree_focus: 0,
            worktree_path_customized: false,
            worktree_return_to_panel: false,
            rename: LineInput::new(""),
            add_path: LineInput::new(""),
            add_label: LineInput::new(""),
            add_focus: 0,
            form_error: None,
            action_workspace_id: None,
            archive_member_name: None,
            remove_ref_path: None,
            archive_member_is_worktree: false,
            resolved: HashMap::new(),
        }
    }
}

impl WorkspacePanelState {
    /// Whether the overlay owns keyboard input.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.view != WorkspacePanelView::Closed
    }

    /// Whether a text field currently captures typing, including `j`/`k`.
    #[must_use]
    pub fn is_form(&self) -> bool {
        matches!(
            self.view,
            WorkspacePanelView::Create
                | WorkspacePanelView::AddMember
                | WorkspacePanelView::CreateWorktree
                | WorkspacePanelView::Rename
                | WorkspacePanelView::AddRef
        )
    }

    /// Whether a destructive confirmation dialog is currently shown.
    #[must_use]
    pub fn is_confirmation(&self) -> bool {
        matches!(
            self.view,
            WorkspacePanelView::ConfirmDelete
                | WorkspacePanelView::ConfirmRemoveRef
                | WorkspacePanelView::ConfirmArchiveMember
        )
    }

    /// Load `registry` and highlight the current workspace or its matching directory.
    pub fn open(&mut self, registry: &WorkspaceRegistry, current: &Path, prefer_detail: bool) {
        self.form_error = None;
        self.clear_action_targets();
        self.replace_registry(registry, current);
        if prefer_detail && self.current_id.is_some() {
            self.detail_id = self.current_id.clone();
            self.view = WorkspacePanelView::Detail;
            self.selection = self
                .detail_workspace()
                .and_then(|workspace| {
                    // Member rows precede reference rows in workspace order.
                    workspace
                        .members
                        .iter()
                        .position(|member| path_matches(current, &member.path))
                })
                .unwrap_or(0);
        } else {
            self.detail_id = None;
            self.view = WorkspacePanelView::Browse;
            self.selection = 0;
        }
    }

    /// Refresh the cached list after a registry write without changing the view.
    pub fn replace_registry(&mut self, registry: &WorkspaceRegistry, current: &Path) {
        self.current_id = teshi_engine::workspace::workspace_for_path(registry, current)
            .map(|workspace| workspace.id.clone());
        self.workspaces = sorted_workspaces(&registry.workspaces, self.current_id.as_deref());
        self.resolved = self
            .workspaces
            .iter()
            .map(|workspace| (workspace.id.clone(), resolve_workspace_paths(workspace)))
            .collect();
        self.clamp_selection();
    }

    /// Hide the overlay.
    pub fn close(&mut self) {
        *self = Self::default();
    }

    /// Move the highlighted row by `delta`, clamped to the visible list.
    pub fn move_selection(&mut self, delta: isize) {
        self.form_error = None;
        let count = self.row_count();
        if count == 0 {
            self.selection = 0;
            return;
        }
        self.selection = if delta.is_negative() {
            self.selection.saturating_sub(delta.unsigned_abs())
        } else {
            self.selection.saturating_add(delta as usize).min(count - 1)
        };
    }

    /// Highlight `index` when it is on the current list.
    pub fn select(&mut self, index: usize) {
        self.form_error = None;
        let count = self.row_count();
        self.selection = if count == 0 { 0 } else { index.min(count - 1) };
    }

    /// Clear pinned targets for in-progress form or confirmation flows.
    pub fn clear_action_targets(&mut self) {
        self.action_workspace_id = None;
        self.archive_member_name = None;
        self.remove_ref_path = None;
        self.archive_member_is_worktree = false;
        self.worktree_path_customized = false;
        self.worktree_return_to_panel = false;
    }

    /// Open detail for the browse selection.
    pub fn inspect_selected(&mut self) {
        let Some(workspace) = self.selected_workspace().cloned() else {
            return;
        };
        self.form_error = None;
        self.clear_action_targets();
        self.detail_id = Some(workspace.id);
        self.view = WorkspacePanelView::Detail;
        self.selection = 0;
    }

    /// Return from detail, rename, add-ref, or a confirmation to browse.
    pub fn back_to_browse(&mut self) {
        self.form_error = None;
        self.clear_action_targets();
        let id = self.detail_id.take();
        self.view = WorkspacePanelView::Browse;
        self.selection = id
            .and_then(|id| {
                self.workspaces
                    .iter()
                    .position(|workspace| workspace.id == id)
            })
            .unwrap_or(0);
    }

    /// Start creating a new workspace, optionally pre-filled with a name and directory.
    pub fn begin_create(&mut self, default_name: &str, default_dir: &str) {
        self.create_name = LineInput::new(default_name);
        self.create_dir = LineInput::new(default_dir);
        self.create_focus = 0;
        self.form_error = None;
        self.clear_action_targets();
        self.view = WorkspacePanelView::Create;
    }

    /// Start attaching a directory to the detail workspace.
    pub fn begin_add_member(&mut self) {
        if self.detail_workspace().is_none() {
            return;
        }
        self.member_path = LineInput::new("");
        self.form_error = None;
        self.clear_action_targets();
        self.view = WorkspacePanelView::AddMember;
    }

    /// Start creating a linked git worktree from `repo_dir`.
    pub fn begin_create_worktree(
        &mut self,
        repo_dir: PathBuf,
        default_base: Option<&str>,
        initial_branch: Option<&str>,
        initial_path: Option<&Path>,
        return_to_panel: bool,
    ) {
        self.form_error = None;
        self.clear_action_targets();
        self.worktree_repo_dir = repo_dir;
        self.worktree_branch = LineInput::new(initial_branch.unwrap_or(""));
        self.worktree_base = LineInput::new(default_base.unwrap_or(""));
        self.worktree_focus = 0;
        self.worktree_return_to_panel = return_to_panel;
        if let Some(path) = initial_path {
            self.worktree_path = LineInput::new(path.display().to_string());
            self.worktree_path_customized = true;
        } else {
            self.worktree_path_customized = false;
            self.sync_worktree_default_path();
        }
        self.view = WorkspacePanelView::CreateWorktree;
    }

    /// Update the previewed worktree path when the branch changes and the path is not customized.
    fn sync_worktree_default_path(&mut self) {
        if self.worktree_path_customized {
            return;
        }
        let branch = self.worktree_branch.text().trim();
        let next = if branch.is_empty() {
            String::new()
        } else {
            default_worktree_path(&self.worktree_repo_dir, branch)
                .map(|path| path.display().to_string())
                .unwrap_or_default()
        };
        self.worktree_path = LineInput::new(next);
    }

    /// Start renaming the workspace that browse or detail is focused on.
    pub fn begin_rename(&mut self) {
        let Some(workspace) = self.target_workspace().cloned() else {
            return;
        };
        self.rename = LineInput::new(workspace.name);
        self.form_error = None;
        self.clear_action_targets();
        self.action_workspace_id = Some(workspace.id);
        self.view = WorkspacePanelView::Rename;
    }

    /// Start the add-reference form for the detail workspace.
    pub fn begin_add_ref(&mut self) {
        if self.detail_workspace().is_none() {
            return;
        }
        self.add_path = LineInput::new("");
        self.add_label = LineInput::new("");
        self.add_focus = 0;
        self.form_error = None;
        self.clear_action_targets();
        self.view = WorkspacePanelView::AddRef;
    }

    /// Ask before unregistering the focused workspace.
    pub fn begin_delete(&mut self) {
        if let Some(workspace) = self.target_workspace().cloned() {
            self.form_error = None;
            self.clear_action_targets();
            self.action_workspace_id = Some(workspace.id);
            self.view = WorkspacePanelView::ConfirmDelete;
        }
    }

    /// Ask before removing the highlighted reference directory.
    pub fn begin_remove_ref(&mut self) {
        let ref_path = match self.selected_detail_row() {
            Some(DetailRow::Reference { index, .. }) => self
                .detail_workspace()
                .and_then(|workspace| workspace.reference_dirs.get(index))
                .map(|reference| reference.path.clone()),
            _ => None,
        };
        if let Some(path) = ref_path {
            self.form_error = None;
            self.clear_action_targets();
            self.remove_ref_path = Some(path);
            self.view = WorkspacePanelView::ConfirmRemoveRef;
        }
    }

    /// Ask before archiving the highlighted directory.
    pub fn begin_archive_member(&mut self) {
        let member = match self.selected_detail_row() {
            Some(DetailRow::Member { index, .. }) => self
                .detail_workspace()
                .filter(|workspace| workspace.members.len() > 1)
                .and_then(|workspace| workspace.members.get(index))
                .map(|member| (member.name.clone(), member.path.clone())),
            _ => None,
        };
        if let Some((name, path)) = member {
            self.form_error = None;
            self.clear_action_targets();
            self.archive_member_name = Some(name);
            self.archive_member_is_worktree =
                teshi_engine::workspace::worktree::linked_worktree_common_dir(&path).is_some();
            self.view = WorkspacePanelView::ConfirmArchiveMember;
        }
    }

    /// Cycle the focused field inside multi-field forms.
    pub fn focus_next_field(&mut self) {
        match self.view {
            WorkspacePanelView::Create => self.create_focus = 1 - self.create_focus,
            WorkspacePanelView::AddRef => self.add_focus = 1 - self.add_focus,
            WorkspacePanelView::CreateWorktree => {
                self.worktree_focus = (self.worktree_focus + 1) % 3;
            }
            _ => {}
        }
    }

    /// Cycle backward through fields inside multi-field forms.
    pub fn focus_prev_field(&mut self) {
        match self.view {
            WorkspacePanelView::Create => self.create_focus = 1 - self.create_focus,
            WorkspacePanelView::AddRef => self.add_focus = 1 - self.add_focus,
            WorkspacePanelView::CreateWorktree => {
                self.worktree_focus = (self.worktree_focus + 2) % 3;
            }
            _ => {}
        }
    }

    /// Focus a specific field row inside multi-field forms (e.g. from mouse click).
    pub fn focus_field(&mut self, index: usize) {
        match self.view {
            WorkspacePanelView::Create => self.create_focus = index.min(1),
            WorkspacePanelView::AddRef => self.add_focus = index.min(1),
            WorkspacePanelView::CreateWorktree => self.worktree_focus = index.min(2),
            _ => {}
        }
    }

    /// Insert `ch` into the active form field.
    pub fn insert_char(&mut self, ch: char) {
        self.form_error = None;
        match self.view {
            WorkspacePanelView::Create if self.create_focus == 0 => self.create_name.insert(ch),
            WorkspacePanelView::Create => self.create_dir.insert(ch),
            WorkspacePanelView::AddMember => self.member_path.insert(ch),
            WorkspacePanelView::CreateWorktree if self.worktree_focus == 0 => {
                self.worktree_branch.insert(ch);
                self.sync_worktree_default_path();
            }
            WorkspacePanelView::CreateWorktree if self.worktree_focus == 1 => {
                self.worktree_base.insert(ch);
            }
            WorkspacePanelView::CreateWorktree => {
                self.worktree_path_customized = true;
                self.worktree_path.insert(ch);
            }
            WorkspacePanelView::Rename => self.rename.insert(ch),
            WorkspacePanelView::AddRef if self.add_focus == 0 => self.add_path.insert(ch),
            WorkspacePanelView::AddRef => self.add_label.insert(ch),
            _ => {}
        }
    }

    /// Delete the character before the caret in the active form field.
    pub fn backspace(&mut self) {
        self.form_error = None;
        match self.view {
            WorkspacePanelView::Create if self.create_focus == 0 => self.create_name.backspace(),
            WorkspacePanelView::Create => self.create_dir.backspace(),
            WorkspacePanelView::AddMember => self.member_path.backspace(),
            WorkspacePanelView::CreateWorktree if self.worktree_focus == 0 => {
                self.worktree_branch.backspace();
                self.sync_worktree_default_path();
            }
            WorkspacePanelView::CreateWorktree if self.worktree_focus == 1 => {
                self.worktree_base.backspace();
            }
            WorkspacePanelView::CreateWorktree => {
                self.worktree_path_customized = true;
                self.worktree_path.backspace();
            }
            WorkspacePanelView::Rename => self.rename.backspace(),
            WorkspacePanelView::AddRef if self.add_focus == 0 => self.add_path.backspace(),
            WorkspacePanelView::AddRef => self.add_label.backspace(),
            _ => {}
        }
    }

    /// Workspace highlighted on the browse list.
    #[must_use]
    pub fn selected_workspace(&self) -> Option<&Workspace> {
        self.workspaces.get(self.selection)
    }

    /// Workspace the detail card is inspecting.
    #[must_use]
    pub fn detail_workspace(&self) -> Option<&Workspace> {
        let id = self.detail_id.as_deref()?;
        self.workspaces.iter().find(|workspace| workspace.id == id)
    }

    /// Workspace rename/delete act on: pinned target when set, then detail, otherwise browse selection.
    #[must_use]
    pub fn target_workspace(&self) -> Option<&Workspace> {
        match self.view {
            WorkspacePanelView::Browse => self.selected_workspace(),
            WorkspacePanelView::Rename | WorkspacePanelView::ConfirmDelete => {
                if let Some(id) = self.action_workspace_id.as_deref() {
                    self.workspaces.iter().find(|workspace| workspace.id == id)
                } else {
                    self.detail_workspace()
                        .or_else(|| self.selected_workspace())
                }
            }
            _ => self
                .detail_workspace()
                .or_else(|| self.selected_workspace()),
        }
    }

    /// Member pinned for archive confirmation in the active detail workspace.
    #[must_use]
    pub fn pending_archive_member(&self) -> Option<&WorkspaceMember> {
        let workspace = self.detail_workspace()?;
        if let Some(name) = self.archive_member_name.as_deref() {
            workspace.members.iter().find(|member| member.name == name)
        } else if let Some(DetailRow::Member { index, .. }) = self.selected_detail_row() {
            workspace.members.get(index)
        } else {
            None
        }
    }

    /// Reference directory pinned for removal confirmation in the active detail workspace.
    #[must_use]
    pub fn pending_remove_ref(&self) -> Option<&ReferenceDir> {
        let workspace = self.detail_workspace()?;
        if let Some(path) = self.remove_ref_path.as_deref() {
            workspace
                .reference_dirs
                .iter()
                .find(|reference| path_matches(&reference.path, path))
        } else if let Some(DetailRow::Reference { index, .. }) = self.selected_detail_row() {
            workspace.reference_dirs.get(index)
        } else {
            None
        }
    }

    /// Detail rows for the inspected workspace, using cached path resolution when available.
    #[must_use]
    pub fn detail_rows(&self) -> Vec<DetailRow> {
        let Some(workspace) = self.detail_workspace() else {
            return Vec::new();
        };
        if let Some(resolved) = self.resolved.get(&workspace.id) {
            detail_rows_from_resolved(workspace, resolved)
        } else {
            detail_rows(workspace)
        }
    }

    /// Secondary browse line using cached path resolution when available.
    #[must_use]
    pub fn browse_detail_for(&self, workspace: &Workspace) -> String {
        if let Some(resolved) = self.resolved.get(&workspace.id) {
            browse_detail_from_resolved(workspace, resolved)
        } else {
            browse_detail(workspace)
        }
    }

    /// Highlighted detail row.
    #[must_use]
    pub fn selected_detail_row(&self) -> Option<DetailRow> {
        self.detail_rows().into_iter().nth(self.selection)
    }

    /// Move the caret in the active form field.
    pub fn move_cursor(&mut self, motion: CursorMotion) {
        match self.view {
            WorkspacePanelView::Create if self.create_focus == 0 => {
                self.create_name.move_cursor(motion);
            }
            WorkspacePanelView::Create => self.create_dir.move_cursor(motion),
            WorkspacePanelView::AddMember => self.member_path.move_cursor(motion),
            WorkspacePanelView::CreateWorktree if self.worktree_focus == 0 => {
                self.worktree_branch.move_cursor(motion);
            }
            WorkspacePanelView::CreateWorktree if self.worktree_focus == 1 => {
                self.worktree_base.move_cursor(motion);
            }
            WorkspacePanelView::CreateWorktree => self.worktree_path.move_cursor(motion),
            WorkspacePanelView::Rename => self.rename.move_cursor(motion),
            WorkspacePanelView::AddRef if self.add_focus == 0 => {
                self.add_path.move_cursor(motion);
            }
            WorkspacePanelView::AddRef => self.add_label.move_cursor(motion),
            _ => {}
        }
    }

    /// Delete the character at the caret in the active form field.
    pub fn delete_char(&mut self) {
        self.form_error = None;
        let is_wt_branch =
            self.view == WorkspacePanelView::CreateWorktree && self.worktree_focus == 0;
        let is_wt_path =
            self.view == WorkspacePanelView::CreateWorktree && self.worktree_focus == 2;
        if is_wt_path {
            self.worktree_path_customized = true;
        }
        if let Some(input) = self.active_input_mut() {
            input.delete();
        }
        if is_wt_branch {
            self.sync_worktree_default_path();
        }
    }

    /// Clear all text in the active form field (`Ctrl+U`).
    pub fn clear_active_field(&mut self) {
        self.form_error = None;
        let is_wt_branch =
            self.view == WorkspacePanelView::CreateWorktree && self.worktree_focus == 0;
        let is_wt_path =
            self.view == WorkspacePanelView::CreateWorktree && self.worktree_focus == 2;
        if is_wt_path {
            self.worktree_path_customized = true;
        }
        if let Some(input) = self.active_input_mut() {
            *input = LineInput::new("");
        }
        if is_wt_branch {
            self.sync_worktree_default_path();
        }
    }

    /// Delete the word before the caret in the active form field (`Ctrl+W`).
    pub fn delete_word_back(&mut self) {
        self.form_error = None;
        let is_wt_branch =
            self.view == WorkspacePanelView::CreateWorktree && self.worktree_focus == 0;
        let is_wt_path =
            self.view == WorkspacePanelView::CreateWorktree && self.worktree_focus == 2;
        if is_wt_path {
            self.worktree_path_customized = true;
        }
        if let Some(input) = self.active_input_mut() {
            input.delete_word_back();
        }
        if is_wt_branch {
            self.sync_worktree_default_path();
        }
    }

    fn active_input_mut(&mut self) -> Option<&mut LineInput> {
        match self.view {
            WorkspacePanelView::Create if self.create_focus == 0 => Some(&mut self.create_name),
            WorkspacePanelView::Create => Some(&mut self.create_dir),
            WorkspacePanelView::AddMember => Some(&mut self.member_path),
            WorkspacePanelView::CreateWorktree if self.worktree_focus == 0 => {
                Some(&mut self.worktree_branch)
            }
            WorkspacePanelView::CreateWorktree if self.worktree_focus == 1 => {
                Some(&mut self.worktree_base)
            }
            WorkspacePanelView::CreateWorktree => Some(&mut self.worktree_path),
            WorkspacePanelView::Rename => Some(&mut self.rename),
            WorkspacePanelView::AddRef if self.add_focus == 0 => Some(&mut self.add_path),
            WorkspacePanelView::AddRef => Some(&mut self.add_label),
            _ => None,
        }
    }

    fn row_count(&self) -> usize {
        match self.view {
            WorkspacePanelView::Browse => self.workspaces.len(),
            WorkspacePanelView::Detail => self.detail_rows().len(),
            _ => 0,
        }
    }

    pub(crate) fn clamp_selection(&mut self) {
        if let Some(id) = &self.detail_id
            && !self.workspaces.iter().any(|workspace| workspace.id == *id)
        {
            self.detail_id = None;
            self.clear_action_targets();
            if !matches!(
                self.view,
                WorkspacePanelView::Closed | WorkspacePanelView::Browse
            ) {
                self.view = WorkspacePanelView::Browse;
            }
        }
        let target_missing = match self.view {
            WorkspacePanelView::Rename | WorkspacePanelView::ConfirmDelete => {
                self.target_workspace().is_none()
            }
            WorkspacePanelView::ConfirmArchiveMember => self.pending_archive_member().is_none(),
            WorkspacePanelView::ConfirmRemoveRef => self.pending_remove_ref().is_none(),
            _ => false,
        };
        if target_missing {
            self.clear_action_targets();
            self.view = if self.detail_id.is_some() {
                WorkspacePanelView::Detail
            } else {
                WorkspacePanelView::Browse
            };
        }
        let count = if self.detail_id.is_some() {
            self.detail_rows().len()
        } else {
            self.workspaces.len()
        };
        if count == 0 {
            self.selection = 0;
        } else {
            self.selection = self.selection.min(count - 1);
        }
    }
}

/// Browse order: the workspace of `current_id`, then last-used, then name.
#[must_use]
pub fn sorted_workspaces(workspaces: &[Workspace], current_id: Option<&str>) -> Vec<Workspace> {
    let mut items: Vec<(bool, Option<String>, Workspace)> = workspaces
        .iter()
        .cloned()
        .map(|workspace| {
            let is_current = current_id == Some(workspace.id.as_str());
            (is_current, workspace.last_used_at.clone(), workspace)
        })
        .collect();
    items.sort_by(|left, right| {
        right
            .0
            .cmp(&left.0)
            .then_with(|| right.1.cmp(&left.1))
            .then_with(|| left.2.name.cmp(&right.2.name))
    });
    items
        .into_iter()
        .map(|(_, _, workspace)| workspace)
        .collect()
}

/// Members then reference directories, each tagged when the path is missing.
#[must_use]
pub fn detail_rows(workspace: &Workspace) -> Vec<DetailRow> {
    let resolved = resolve_workspace_paths(workspace);
    detail_rows_from_resolved(workspace, &resolved)
}

fn detail_rows_from_resolved(
    workspace: &Workspace,
    resolved: &ResolvedWorkspacePaths,
) -> Vec<DetailRow> {
    let mut rows = Vec::with_capacity(workspace.members.len() + workspace.reference_dirs.len());
    for (index, member) in workspace.members.iter().enumerate() {
        let missing = resolved
            .missing_members
            .iter()
            .any(|missing| missing.path == member.path);
        rows.push(DetailRow::Member { index, missing });
    }
    for (index, reference) in workspace.reference_dirs.iter().enumerate() {
        let missing = resolved
            .missing_refs
            .iter()
            .any(|missing| missing.path == reference.path);
        rows.push(DetailRow::Reference { index, missing });
    }
    rows
}

/// Default maximum conversation cards shown per workspace group before a `+N more` toggle collapses the rest.
pub const DEFAULT_GROUP_VISIBLE_CARDS: usize = teshi_engine::DEFAULT_AI_SIDEBAR_GROUP_LIMIT;

/// One labeled cluster of conversation indices for the AI sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarGroup {
    /// Stable identity for collapse state and header actions.
    pub key: String,
    /// Header text shown above the group's conversations.
    pub label: String,
    /// Agent indices in this cluster, in the original relative order.
    pub indices: Vec<usize>,
    /// Whether this group belongs to the currently active workspace or project.
    pub is_active_workspace: bool,
    /// True for the shared group that is not tied to a directory.
    pub is_unspecified: bool,
    /// Directory a new conversation in this group should use.
    ///
    /// `None` when [`Self::is_unspecified`] is true.
    pub anchor_dir: Option<PathBuf>,
    /// Registry position used to keep a workspace's header color consistent across lists.
    pub workspace_color_index: Option<usize>,
}

#[cfg(not(windows))]
type MatchKey = PathBuf;
#[cfg(windows)]
type MatchKey = String;

fn to_match_key(comparable: &Path) -> MatchKey {
    #[cfg(not(windows))]
    {
        comparable.to_path_buf()
    }
    #[cfg(windows)]
    {
        comparable.to_string_lossy().to_ascii_lowercase()
    }
}

struct PathLookupCache {
    local_comparable: HashMap<PathBuf, PathBuf>,
    local_dir_keys: HashMap<PathBuf, String>,
}

impl PathLookupCache {
    fn new() -> Self {
        Self {
            local_comparable: HashMap::new(),
            local_dir_keys: HashMap::new(),
        }
    }

    fn comparable(&mut self, path: &Path) -> PathBuf {
        if let Some(cached) = self.local_comparable.get(path) {
            return cached.clone();
        }
        let resolved = cached_comparable_path(path);
        self.local_comparable
            .insert(path.to_path_buf(), resolved.clone());
        resolved
    }

    fn match_key(&mut self, path: &Path) -> Option<MatchKey> {
        if path.as_os_str().is_empty() {
            return None;
        }
        let resolved = self.comparable(path);
        (!resolved.as_os_str().is_empty()).then(|| to_match_key(&resolved))
    }

    fn directory_group_key(&mut self, path: &Path) -> String {
        if let Some(cached) = self.local_dir_keys.get(path) {
            return cached.clone();
        }
        let key = cached_directory_group_key(path);
        self.local_dir_keys.insert(path.to_path_buf(), key.clone());
        key
    }
}

#[cfg(not(test))]
const PATH_CACHE_TTL: Duration = Duration::from_millis(500);
#[cfg(not(test))]
const PATH_CACHE_MAX_ENTRIES: usize = 512;

#[cfg(not(test))]
thread_local! {
    static COMPARABLE_PATH_CACHE: RefCell<HashMap<PathBuf, (Instant, PathBuf)>> =
        RefCell::new(HashMap::new());
    static DIR_GROUP_KEY_CACHE: RefCell<HashMap<PathBuf, (Instant, String)>> =
        RefCell::new(HashMap::new());
}

fn cached_comparable_path(path: &Path) -> PathBuf {
    #[cfg(test)]
    {
        comparable_path(path)
    }
    #[cfg(not(test))]
    {
        let now = Instant::now();
        COMPARABLE_PATH_CACHE.with(|cache| {
            let mut map = cache.borrow_mut();
            if let Some((at, resolved)) = map.get(path)
                && now.duration_since(*at) < PATH_CACHE_TTL
            {
                return resolved.clone();
            }
            let resolved = comparable_path(path);
            if map.len() >= PATH_CACHE_MAX_ENTRIES {
                map.retain(|_, (at, _)| now.duration_since(*at) < PATH_CACHE_TTL);
            }
            map.insert(path.to_path_buf(), (now, resolved.clone()));
            resolved
        })
    }
}

/// Collapse identity for a directory-backed sidebar group.
///
/// Directory keys stay distinct from workspace ids so a folder never shares a
/// header with a registered workspace that happens to use the same text.
fn cached_directory_group_key(path: &Path) -> String {
    let compute = || {
        let normalized = teshi_engine::workspace::require_existing_dir(path)
            .or_else(|_| teshi_engine::workspace::normalize_literal_path(path))
            .unwrap_or_else(|_| path.to_path_buf());
        format!("dir:{}", normalized.display())
    };
    #[cfg(test)]
    {
        compute()
    }
    #[cfg(not(test))]
    {
        let now = Instant::now();
        DIR_GROUP_KEY_CACHE.with(|cache| {
            let mut map = cache.borrow_mut();
            if let Some((at, key)) = map.get(path)
                && now.duration_since(*at) < PATH_CACHE_TTL
            {
                return key.clone();
            }
            let key = compute();
            if map.len() >= PATH_CACHE_MAX_ENTRIES {
                map.retain(|_, (at, _)| now.duration_since(*at) < PATH_CACHE_TTL);
            }
            map.insert(path.to_path_buf(), (now, key.clone()));
            key
        })
    }
}

fn unspecified_group(label: &str) -> SidebarGroup {
    SidebarGroup {
        key: "unspecified".to_string(),
        label: label.to_string(),
        indices: Vec::new(),
        is_active_workspace: false,
        is_unspecified: true,
        anchor_dir: None,
        workspace_color_index: None,
    }
}

fn directory_group(
    key: String,
    path: PathBuf,
    label: String,
    indices: Vec<usize>,
    is_active_workspace: bool,
) -> SidebarGroup {
    SidebarGroup {
        key,
        label,
        indices,
        is_active_workspace,
        is_unspecified: false,
        anchor_dir: Some(path),
        workspace_color_index: None,
    }
}

/// Appends an empty unspecified group when `groups` does not already have one.
///
/// The active chat list uses this so a conversation can be started outside
/// every workspace even when none exist yet.
pub fn ensure_unspecified_sidebar_group(groups: &mut Vec<SidebarGroup>, unspecified: &str) {
    if !groups.iter().any(|group| group.is_unspecified) {
        groups.push(unspecified_group(unspecified));
    }
}

/// Groups `indices` with the active workspace (or active project) first,
/// followed by other registered workspaces aggregated by workspace name,
/// standalone directories, and globally unassigned conversations.
///
/// A workspace with several directories or worktrees stays one cluster
/// whether or not it is current. Headers stay visible so workspaces can
/// be told apart.
#[must_use]
pub fn group_sidebar_agents(
    indices: &[usize],
    member_dir_of: impl Fn(usize) -> Option<PathBuf>,
    is_unassigned: impl Fn(usize) -> bool,
    project_root: &Path,
    workspace: Option<&Workspace>,
    registry: Option<&WorkspaceRegistry>,
    unspecified: &str,
) -> Vec<SidebarGroup> {
    if indices.is_empty() {
        return Vec::new();
    }
    let mut path_cache = PathLookupCache::new();
    let project_key = path_cache.match_key(project_root);

    let mut active_member_keys: HashSet<MatchKey> = HashSet::new();
    if let Some(ws) = workspace {
        for member in &ws.members {
            if let Some(key) = path_cache.match_key(&member.path) {
                active_member_keys.insert(key);
            }
        }
    }

    // Map each non-active workspace member's canonical key to the first matching workspace.
    let mut other_ws_by_member: HashMap<MatchKey, (usize, &Workspace)> = HashMap::new();
    let mut active_workspace_color_index = None;
    if let Some(reg) = registry {
        for (index, ws) in reg.workspaces.iter().enumerate() {
            if workspace.is_some_and(|active| active.id == ws.id) {
                active_workspace_color_index = Some(index);
                continue;
            }
            for member in &ws.members {
                if let Some(key) = path_cache.match_key(&member.path) {
                    other_ws_by_member.entry(key).or_insert((index, ws));
                }
            }
        }
    }

    // key, label, anchor path, indices. The anchor is the directory a new
    // conversation in this cluster should run in: the open project when it
    // belongs to the workspace, otherwise the first member.
    let mut active_bucket: Option<(String, String, PathBuf, Vec<usize>)> = match workspace {
        Some(ws) => {
            let anchor = ws
                .members
                .iter()
                .find(|member| {
                    project_key.is_some() && path_cache.match_key(&member.path) == project_key
                })
                .or_else(|| ws.members.first())
                .map(|member| member.path.clone())
                .unwrap_or_else(|| project_root.to_path_buf());
            Some((format!("ws:{}", ws.id), ws.name.clone(), anchor, Vec::new()))
        }
        None => Some((
            path_cache.directory_group_key(project_root),
            crate::dir_picker::dir_display_name(project_root),
            project_root.to_path_buf(),
            Vec::new(),
        )),
    };
    let mut other_workspace_groups: Vec<SidebarGroup> = Vec::new();
    let mut other_ws_bucket_idx: HashMap<&str, usize> = HashMap::new();
    let mut extra_buckets: Vec<(PathBuf, String, Vec<usize>)> = Vec::new();
    let mut extra_bucket_idx: HashMap<MatchKey, usize> = HashMap::new();
    let mut unassigned_indices = Vec::new();

    for &index in indices {
        if is_unassigned(index) {
            unassigned_indices.push(index);
            continue;
        }
        let explicit = member_dir_of(index);
        let dir = explicit.unwrap_or_else(|| project_root.to_path_buf());
        let dir_key = path_cache.match_key(&dir);
        let in_active = match (&workspace, &dir_key) {
            (Some(_), Some(key)) => active_member_keys.contains(key),
            (None, Some(key)) => project_key.as_ref() == Some(key),
            _ => false,
        };
        if in_active {
            if let Some(bucket) = active_bucket.as_mut() {
                bucket.3.push(index);
            }
            continue;
        }
        if let Some((color_index, other_ws)) = dir_key
            .as_ref()
            .and_then(|key| other_ws_by_member.get(key).copied())
        {
            if let Some(&bucket_i) = other_ws_bucket_idx.get(other_ws.id.as_str()) {
                other_workspace_groups[bucket_i].indices.push(index);
            } else {
                other_ws_bucket_idx.insert(other_ws.id.as_str(), other_workspace_groups.len());
                other_workspace_groups.push(SidebarGroup {
                    key: format!("ws:{}", other_ws.id),
                    label: other_ws.name.clone(),
                    indices: vec![index],
                    is_active_workspace: false,
                    is_unspecified: false,
                    anchor_dir: Some(dir),
                    workspace_color_index: Some(color_index),
                });
            }
        } else if let Some(key) = dir_key {
            if let Some(&bucket_i) = extra_bucket_idx.get(&key) {
                extra_buckets[bucket_i].2.push(index);
            } else {
                let bucket_i = extra_buckets.len();
                extra_bucket_idx.insert(key, bucket_i);
                let label = crate::dir_picker::dir_display_name(&dir);
                extra_buckets.push((dir, label, vec![index]));
            }
        } else {
            let label = crate::dir_picker::dir_display_name(&dir);
            extra_buckets.push((dir, label, vec![index]));
        }
    }

    let mut groups: Vec<SidebarGroup> = Vec::new();
    if let Some((key, label, anchor, indices)) = active_bucket
        && !indices.is_empty()
    {
        groups.push(SidebarGroup {
            key,
            label,
            indices,
            is_active_workspace: true,
            is_unspecified: false,
            anchor_dir: Some(anchor),
            workspace_color_index: active_workspace_color_index,
        });
    }
    groups.extend(other_workspace_groups);
    for (path, label, indices) in extra_buckets {
        let key = path_cache.directory_group_key(&path);
        groups.push(directory_group(key, path, label, indices, false));
    }
    if !unassigned_indices.is_empty() {
        let mut group = unspecified_group(unspecified);
        group.indices = unassigned_indices;
        groups.push(group);
    }
    groups
}

/// Default location for a worktree made by `/worktree` or the Create Worktree modal.
///
/// Siblings the repository into `<repo>-worktrees/<branch>` so the checkout does
/// not land inside the repository it was cut from, where `git status` in either
/// directory would see the other one.
#[must_use]
pub(crate) fn default_worktree_path(dir: &Path, branch: &str) -> Option<PathBuf> {
    let repo = teshi_engine::workspace::worktree::repo_root(dir)?;
    let name = repo.file_name()?.to_string_lossy().into_owned();
    let parent = repo.parent()?;
    Some(
        parent
            .join(format!("{name}-worktrees"))
            .join(branch_dir_name(branch)),
    )
}

/// Turns a branch name into one path component (`dev/x` becomes `dev-x`).
fn branch_dir_name(branch: &str) -> String {
    let mapped: String = branch
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
                ch
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = mapped.trim_matches(['-', '.']);
    if trimmed.is_empty() {
        "worktree".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Title shown for a browse row.
#[must_use]
pub fn browse_title(workspace: &Workspace) -> String {
    workspace.name.clone()
}

/// Secondary browse line: primary path, counts, and a missing marker.
#[must_use]
pub fn browse_detail(workspace: &Workspace) -> String {
    let resolved = resolve_workspace_paths(workspace);
    browse_detail_from_resolved(workspace, &resolved)
}

fn browse_detail_from_resolved(workspace: &Workspace, resolved: &ResolvedWorkspacePaths) -> String {
    let missing = if workspace.members.is_empty() || resolved.primary_missing(workspace) {
        format!("  {}", crate::i18n::t("workspace.panel.missing"))
    } else {
        String::new()
    };
    let path = workspace
        .members
        .first()
        .map(|member| member.path.display().to_string())
        .unwrap_or_default();
    let counts = crate::i18n::fill(
        crate::i18n::t("workspace.panel.counts"),
        &[
            ("members", &workspace.members.len().to_string()),
            ("refs", &workspace.reference_dirs.len().to_string()),
        ],
    );
    format!("{path}  {counts}{missing}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use teshi_engine::workspace::{self, ReferenceDir, WorkspaceMember};

    fn member(name: &str, path: &Path) -> WorkspaceMember {
        WorkspaceMember {
            name: name.to_string(),
            path: path.to_path_buf(),
            branch: None,
            slot: 0,
        }
    }

    fn workspace(
        id: &str,
        name: &str,
        last_used_at: Option<&str>,
        members: Vec<WorkspaceMember>,
    ) -> Workspace {
        Workspace {
            id: id.to_string(),
            name: name.to_string(),
            project_id: None,
            port_base: 20_300,
            target_dir: None,
            created_at: "2026-01-01T00:00:00Z".into(),
            last_used_at: last_used_at.map(str::to_string),
            revision: 1,
            members,
            reference_dirs: Vec::new(),
        }
    }

    #[test]
    fn sorted_workspaces_puts_current_then_last_used() {
        let older = workspace("a", "alpha", Some("2026-01-01T00:00:00Z"), Vec::new());
        let newer = workspace("b", "beta", Some("2026-06-01T00:00:00Z"), Vec::new());
        let current = workspace("c", "gamma", Some("2025-01-01T00:00:00Z"), Vec::new());
        let ordered = sorted_workspaces(&[older, newer, current], Some("c"));
        let names: Vec<_> = ordered
            .iter()
            .map(|workspace| workspace.name.as_str())
            .collect();
        assert_eq!(names, ["gamma", "beta", "alpha"]);
    }

    #[test]
    fn group_sidebar_agents_keeps_multi_member_workspace_in_one_group() {
        let root = tempfile::tempdir().unwrap();
        let alpha = root.path().join("alpha");
        let beta = root.path().join("beta");
        std::fs::create_dir_all(&alpha).unwrap();
        std::fs::create_dir_all(&beta).unwrap();
        let ws = workspace(
            "w",
            "demo",
            None,
            vec![member("alpha", &alpha), member("beta", &beta)],
        );
        let dirs = [Some(beta.clone()), None, Some(alpha.clone())];
        let groups = group_sidebar_agents(
            &[0, 1, 2],
            |index| dirs[index].clone(),
            |_| false,
            &alpha,
            Some(&ws),
            None,
            "Unspecified",
        );
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].label, "demo");
        assert_eq!(groups[0].key, "ws:w");
        assert_eq!(groups[0].indices, vec![0, 1, 2]);
        assert!(groups[0].is_active_workspace);
        assert_eq!(groups[0].anchor_dir.as_deref(), Some(alpha.as_path()));
    }

    #[test]
    fn group_sidebar_agents_keeps_header_for_a_single_cluster() {
        let root = tempfile::tempdir().unwrap();
        let alpha = root.path().join("alpha");
        std::fs::create_dir_all(&alpha).unwrap();
        let ws = workspace("w", "demo", None, vec![member("alpha", &alpha)]);
        let groups = group_sidebar_agents(
            &[0, 1],
            |_| Some(alpha.clone()),
            |_| false,
            &alpha,
            Some(&ws),
            None,
            "Unspecified",
        );
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].label, "demo");
        assert_eq!(groups[0].indices, vec![0, 1]);
        assert!(groups[0].is_active_workspace);
        assert!(!groups[0].is_unspecified);
        assert_eq!(groups[0].anchor_dir.as_deref(), Some(alpha.as_path()));
    }

    #[test]
    fn group_sidebar_agents_is_flat_without_a_workspace() {
        let groups = group_sidebar_agents(
            &[2, 0],
            |_| None,
            |_| false,
            Path::new("/tmp"),
            None,
            None,
            "Unspecified",
        );
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].label, "tmp");
        assert_eq!(groups[0].indices, vec![2, 0]);
        assert!(groups[0].is_active_workspace);
        assert!(!groups[0].is_unspecified);
        assert_eq!(groups[0].anchor_dir.as_deref(), Some(Path::new("/tmp")));
    }

    #[test]
    fn group_sidebar_agents_separates_explicit_dirs_and_unassigned() {
        let root = tempfile::tempdir().unwrap();
        let main_dir = root.path().join("main-proj");
        let extra_dir = root.path().join("other-repo");
        std::fs::create_dir_all(&main_dir).unwrap();
        std::fs::create_dir_all(&extra_dir).unwrap();

        let dirs = [None, Some(extra_dir), None];
        let unassigned = [false, false, true];
        let groups = group_sidebar_agents(
            &[0, 1, 2],
            |idx| dirs[idx].clone(),
            |idx| unassigned[idx],
            &main_dir,
            None,
            None,
            "Unspecified",
        );
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].label, "main-proj");
        assert_eq!(groups[0].indices, vec![0]);
        assert!(groups[0].is_active_workspace);
        assert_eq!(groups[1].label, "other-repo");
        assert_eq!(groups[1].indices, vec![1]);
        assert!(!groups[1].is_active_workspace);
        assert_eq!(groups[2].label, "Unspecified");
        assert_eq!(groups[2].indices, vec![2]);
        assert!(!groups[2].is_active_workspace);
    }

    #[test]
    fn group_sidebar_agents_pins_active_workspace_first_and_aggregates_other_workspaces() {
        let root = tempfile::tempdir().unwrap();
        let alpha_dir = root.path().join("repo-alpha");
        let beta_m1 = root.path().join("repo-beta-1");
        let beta_m2 = root.path().join("repo-beta-2");
        std::fs::create_dir_all(&alpha_dir).unwrap();
        std::fs::create_dir_all(&beta_m1).unwrap();
        std::fs::create_dir_all(&beta_m2).unwrap();

        let ws_alpha = workspace(
            "a",
            "ws-alpha",
            None,
            vec![member("repo-alpha", &alpha_dir)],
        );
        let ws_beta = workspace(
            "b",
            "ws-beta",
            None,
            vec![member("beta-1", &beta_m1), member("beta-2", &beta_m2)],
        );
        let registry = WorkspaceRegistry {
            version: 1,
            workspaces: vec![ws_alpha.clone(), ws_beta],
        };

        let dirs = [
            Some(beta_m1.clone()),
            Some(alpha_dir.clone()),
            Some(beta_m2),
            None,
        ];
        let unassigned = [false, false, false, true];
        let groups = group_sidebar_agents(
            &[0, 1, 2, 3],
            |idx| dirs[idx].clone(),
            |idx| unassigned[idx],
            &alpha_dir,
            Some(&ws_alpha),
            Some(&registry),
            "Unspecified",
        );
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].label, "ws-alpha");
        assert_eq!(groups[0].key, "ws:a");
        assert_eq!(groups[0].indices, vec![1]);
        assert!(groups[0].is_active_workspace);
        assert_eq!(groups[1].label, "ws-beta");
        assert_eq!(groups[1].indices, vec![0, 2]);
        assert!(!groups[1].is_active_workspace);
        assert_eq!(groups[2].label, "Unspecified");
        assert_eq!(groups[2].indices, vec![3]);
        assert!(groups[2].is_unspecified);
        assert!(groups[2].anchor_dir.is_none());
        assert!(!groups[2].is_active_workspace);
        assert_eq!(groups[1].key, "ws:b");
        assert_eq!(groups[1].anchor_dir.as_deref(), Some(beta_m1.as_path()));

        // Switching to ws-beta keeps both workspace keys identical (`ws:a` /
        // `ws:b`) so collapse and "+N more" state survive workspace switches,
        // and ws-beta's two directories stay one cluster.
        let switched = group_sidebar_agents(
            &[0, 1, 2, 3],
            |idx| dirs[idx].clone(),
            |idx| unassigned[idx],
            &beta_m1,
            Some(&registry.workspaces[1]),
            Some(&registry),
            "Unspecified",
        );
        assert_eq!(switched.len(), 3);
        assert_eq!(switched[0].label, "ws-beta");
        assert_eq!(switched[0].key, "ws:b");
        assert_eq!(switched[0].indices, vec![0, 2]);
        assert!(switched[0].is_active_workspace);
        assert_eq!(switched[0].anchor_dir.as_deref(), Some(beta_m1.as_path()));
        let alpha_after_switch = switched
            .iter()
            .find(|group| group.label == "ws-alpha")
            .expect("inactive ws-alpha group");
        assert_eq!(alpha_after_switch.key, groups[0].key);
        assert_eq!(alpha_after_switch.indices, vec![1]);
        assert!(!alpha_after_switch.is_active_workspace);
    }

    #[test]
    fn group_sidebar_agents_always_offers_an_empty_unspecified_group() {
        let root = tempfile::tempdir().unwrap();
        let alpha = root.path().join("alpha");
        std::fs::create_dir_all(&alpha).unwrap();
        let ws = workspace("w", "demo", None, vec![member("alpha", &alpha)]);
        let mut groups = group_sidebar_agents(
            &[0],
            |_| Some(alpha.clone()),
            |_| false,
            &alpha,
            Some(&ws),
            None,
            "Unspecified",
        );
        ensure_unspecified_sidebar_group(&mut groups, "Unspecified");
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].label, "demo");
        assert!(!groups[0].is_unspecified);
        assert_eq!(groups[1].key, "unspecified");
        assert!(groups[1].indices.is_empty());
        assert!(groups[1].is_unspecified);
        assert!(groups[1].anchor_dir.is_none());
    }

    #[test]
    fn detail_rows_list_members_then_refs_and_mark_missing() {
        let root = tempfile::tempdir().unwrap();
        let member_dir = root.path().join("member");
        std::fs::create_dir_all(&member_dir).unwrap();
        let mut ws = workspace("w", "demo", None, vec![member("alpha", &member_dir)]);
        ws.reference_dirs.push(ReferenceDir {
            path: root.path().join("missing-docs"),
            label: Some("docs".into()),
        });
        let rows = detail_rows(&ws);
        assert_eq!(
            rows,
            vec![
                DetailRow::Member {
                    index: 0,
                    missing: false
                },
                DetailRow::Reference {
                    index: 0,
                    missing: true
                },
            ]
        );
    }

    #[test]
    fn inspect_selected_opens_detail_and_back_restores_browse_selection() {
        let mut panel = WorkspacePanelState {
            view: WorkspacePanelView::Browse,
            workspaces: vec![
                workspace("a", "alpha", None, Vec::new()),
                workspace("b", "beta", None, Vec::new()),
            ],
            selection: 1,
            ..WorkspacePanelState::default()
        };
        panel.inspect_selected();
        assert_eq!(panel.view, WorkspacePanelView::Detail);
        assert_eq!(panel.detail_id.as_deref(), Some("b"));
        panel.back_to_browse();
        assert_eq!(panel.view, WorkspacePanelView::Browse);
        assert_eq!(panel.selection, 1);
    }

    #[test]
    fn create_workspace_roundtrip_keeps_sorted_helper_aligned_with_engine() {
        let root = tempfile::tempdir().unwrap();
        let member = root.path().join("app");
        std::fs::create_dir_all(&member).unwrap();
        let registry_root = root.path().join("registry");
        workspace::create_workspace(&registry_root, "demo", std::slice::from_ref(&member)).unwrap();
        let registry = workspace::load_registry(&registry_root).unwrap();
        let ordered = sorted_workspaces(&registry.workspaces, None);
        assert_eq!(ordered[0].name, "demo");
        assert!(path_matches(&member, &ordered[0].members[0].path));
    }

    #[test]
    fn back_to_browse_clears_detail_id_so_browse_targets_selected_workspace() {
        let mut panel = WorkspacePanelState {
            view: WorkspacePanelView::Detail,
            workspaces: vec![
                workspace("a", "alpha", None, Vec::new()),
                workspace("b", "beta", None, Vec::new()),
            ],
            detail_id: Some("a".into()),
            ..WorkspacePanelState::default()
        };
        panel.back_to_browse();
        assert!(panel.detail_id.is_none());
        panel.select(1);
        assert_eq!(panel.target_workspace().map(|ws| ws.id.as_str()), Some("b"));
        panel.begin_delete();
        assert_eq!(panel.target_workspace().map(|ws| ws.id.as_str()), Some("b"));
    }

    #[test]
    fn clamp_selection_exits_form_when_inspected_workspace_vanishes() {
        let mut panel = WorkspacePanelState {
            view: WorkspacePanelView::ConfirmDelete,
            workspaces: vec![workspace("b", "beta", None, Vec::new())],
            detail_id: Some("gone".into()),
            ..WorkspacePanelState::default()
        };
        panel.clamp_selection();
        assert!(panel.detail_id.is_none());
        assert_eq!(panel.view, WorkspacePanelView::Browse);
    }

    #[test]
    fn create_and_add_member_forms_edit_and_switch_fields_cleanly() {
        let mut panel = WorkspacePanelState {
            view: WorkspacePanelView::Detail,
            workspaces: vec![workspace("a", "alpha", None, Vec::new())],
            detail_id: Some("a".into()),
            ..WorkspacePanelState::default()
        };
        panel.begin_create("demo", "/tmp/demo");
        assert!(panel.is_form());
        assert_eq!(panel.create_focus, 0);
        panel.insert_char('2');
        assert_eq!(panel.create_name.text(), "demo2");
        panel.focus_next_field();
        assert_eq!(panel.create_focus, 1);
        panel.insert_char('x');
        assert_eq!(panel.create_dir.text(), "/tmp/demox");
        panel.backspace();
        assert_eq!(panel.create_dir.text(), "/tmp/demo");
        panel.clear_active_field();
        assert_eq!(panel.create_dir.text(), "");
        for ch in "alpha beta".chars() {
            panel.insert_char(ch);
        }
        panel.delete_word_back();
        assert_eq!(panel.create_dir.text(), "alpha ");

        panel.detail_id = Some("a".into());
        panel.begin_add_member();
        assert_eq!(panel.view, WorkspacePanelView::AddMember);
        assert!(panel.is_form());
        panel.form_error = Some("bad path".into());
        panel.insert_char('/');
        assert!(panel.form_error.is_none());
        assert_eq!(panel.member_path.text(), "/");
    }

    #[test]
    fn failed_browse_rename_preserves_selection_and_pinned_target_workspace() {
        let root = tempfile::tempdir().unwrap();
        let alpha_dir = root.path().join("alpha");
        let beta_dir = root.path().join("beta");
        std::fs::create_dir_all(&alpha_dir).unwrap();
        std::fs::create_dir_all(&beta_dir).unwrap();

        let registry = WorkspaceRegistry {
            version: 1,
            workspaces: vec![
                workspace("a", "alpha", None, vec![member("alpha", &alpha_dir)]),
                workspace("b", "beta", None, vec![member("beta", &beta_dir)]),
            ],
        };
        let mut panel = WorkspacePanelState::default();
        panel.open(&registry, root.path(), false);
        panel.select(1);
        assert_eq!(panel.target_workspace().map(|ws| ws.id.as_str()), Some("b"));

        panel.begin_rename();
        assert_eq!(panel.view, WorkspacePanelView::Rename);
        assert_eq!(panel.action_workspace_id.as_deref(), Some("b"));

        // Simulate a failed rename calling `replace_registry` -> `clamp_selection`.
        panel.replace_registry(&registry, root.path());
        assert_eq!(panel.view, WorkspacePanelView::Rename);
        assert_eq!(panel.selection, 1);
        assert_eq!(panel.target_workspace().map(|ws| ws.id.as_str()), Some("b"));

        // Even if an external update reorders `beta` to index 0, target stays pinned to `b`.
        let reordered = WorkspaceRegistry {
            version: 1,
            workspaces: vec![
                workspace("a", "alpha", None, vec![member("alpha", &alpha_dir)]),
                workspace(
                    "b",
                    "beta",
                    Some("2026-01-02T00:00:00Z"),
                    vec![member("beta", &beta_dir)],
                ),
            ],
        };
        panel.replace_registry(&reordered, root.path());
        assert_eq!(panel.workspaces[0].id, "b");
        assert_eq!(panel.target_workspace().map(|ws| ws.id.as_str()), Some("b"));

        // If the pinned workspace is externally deleted, the form exits back to Browse.
        let removed = WorkspaceRegistry {
            version: 1,
            workspaces: vec![workspace(
                "a",
                "alpha",
                None,
                vec![member("alpha", &alpha_dir)],
            )],
        };
        panel.replace_registry(&removed, root.path());
        assert_eq!(panel.view, WorkspacePanelView::Browse);
        assert!(panel.action_workspace_id.is_none());
    }

    #[test]
    fn detail_form_refresh_preserves_highlighted_detail_row() {
        let root = tempfile::tempdir().unwrap();
        let alpha_dir = root.path().join("alpha");
        let beta_dir = root.path().join("beta");
        std::fs::create_dir_all(&alpha_dir).unwrap();
        std::fs::create_dir_all(&beta_dir).unwrap();

        let registry = WorkspaceRegistry {
            version: 1,
            workspaces: vec![workspace(
                "a",
                "alpha",
                None,
                vec![member("alpha", &alpha_dir), member("beta", &beta_dir)],
            )],
        };
        let mut panel = WorkspacePanelState::default();
        panel.open(&registry, &alpha_dir, true);
        panel.select(1);
        assert_eq!(panel.selection, 1);

        panel.begin_add_ref();
        panel.replace_registry(&registry, &alpha_dir);
        assert_eq!(panel.view, WorkspacePanelView::AddRef);
        assert_eq!(panel.selection, 1);
    }

    #[test]
    fn create_worktree_form_tracks_default_path_and_cycles_three_fields() {
        let git_ok = std::process::Command::new("git")
            .arg("--version")
            .output()
            .is_ok_and(|out| out.status.success());
        if !git_ok {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let repo = root.path().join("demo");
        std::fs::create_dir_all(&repo).unwrap();
        let init = std::process::Command::new("git")
            .current_dir(&repo)
            .arg("init")
            .output()
            .unwrap();
        assert!(init.status.success());

        let mut panel = WorkspacePanelState::default();
        panel.begin_create_worktree(repo.clone(), Some("main"), None, None, false);
        assert_eq!(panel.view, WorkspacePanelView::CreateWorktree);
        assert!(panel.is_form());
        assert_eq!(panel.worktree_focus, 0);
        assert_eq!(panel.worktree_base.text(), "main");
        assert_eq!(panel.worktree_path.text(), "");

        for ch in "feat/login".chars() {
            panel.insert_char(ch);
        }
        let expected_default = default_worktree_path(&repo, "feat/login")
            .unwrap()
            .display()
            .to_string();
        assert_eq!(panel.worktree_path.text(), expected_default);

        panel.focus_next_field();
        assert_eq!(panel.worktree_focus, 1);
        panel.focus_next_field();
        assert_eq!(panel.worktree_focus, 2);
        panel.focus_next_field();
        assert_eq!(panel.worktree_focus, 0);
        panel.focus_prev_field();
        assert_eq!(panel.worktree_focus, 2);

        // Editing path locks it against branch-driven updates.
        panel.insert_char('2');
        assert!(panel.worktree_path_customized);
        let custom_path = panel.worktree_path.text().to_string();
        panel.focus_field(0);
        panel.insert_char('s');
        assert_eq!(panel.worktree_path.text(), custom_path);
    }
}
