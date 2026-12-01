//! TUI workspace inspector opened by `/workspace`.
//!
//! Browse lists every registered workspace. Detail lists that workspace's
//! members and reference directories so the user can switch, rename, add a
//! reference, or unregister without leaving the AI tab.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use teshi_engine::workspace::{
    ResolvedWorkspacePaths, Workspace, WorkspaceMember, WorkspaceRegistry, path_matches,
    resolve_workspace_paths,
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
    /// Members then reference directories of one workspace.
    Detail,
    /// Rename the workspace shown in detail, or the browse selection.
    Rename,
    /// Path + optional label for a new reference directory.
    AddRef,
    /// Confirm unregistering the selected workspace.
    ConfirmDelete,
    /// Confirm removing the selected reference directory.
    ConfirmRemoveRef,
}

/// One selectable row on the detail card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DetailRow {
    /// A writable member directory.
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
    /// Rename draft.
    pub rename: LineInput,
    /// Reference-directory path draft.
    pub add_path: LineInput,
    /// Optional reference-directory label draft.
    pub add_label: LineInput,
    /// Focused add-ref field: 0 = path, 1 = label.
    pub add_focus: usize,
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
            rename: LineInput::new(""),
            add_path: LineInput::new(""),
            add_label: LineInput::new(""),
            add_focus: 0,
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
            WorkspacePanelView::Rename | WorkspacePanelView::AddRef
        )
    }

    /// Load `registry` into browse or detail, keeping the current project highlighted.
    pub fn open(&mut self, registry: &WorkspaceRegistry, current: &Path, prefer_detail: bool) {
        self.replace_registry(registry, current);
        if prefer_detail && self.current_id.is_some() {
            self.detail_id = self.current_id.clone();
            self.view = WorkspacePanelView::Detail;
            self.selection = 0;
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
        let count = self.row_count();
        self.selection = if count == 0 { 0 } else { index.min(count - 1) };
    }

    /// Open detail for the browse selection.
    pub fn inspect_selected(&mut self) {
        let Some(workspace) = self.selected_workspace().cloned() else {
            return;
        };
        self.detail_id = Some(workspace.id);
        self.view = WorkspacePanelView::Detail;
        self.selection = 0;
    }

    /// Return from detail, rename, add-ref, or a confirmation to browse.
    pub fn back_to_browse(&mut self) {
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

    /// Start renaming the workspace that browse or detail is focused on.
    pub fn begin_rename(&mut self) {
        let Some(workspace) = self.target_workspace() else {
            return;
        };
        self.rename = LineInput::new(workspace.name.clone());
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
        self.view = WorkspacePanelView::AddRef;
    }

    /// Ask before unregistering the focused workspace.
    pub fn begin_delete(&mut self) {
        if self.target_workspace().is_some() {
            self.view = WorkspacePanelView::ConfirmDelete;
        }
    }

    /// Ask before removing the highlighted reference directory.
    pub fn begin_remove_ref(&mut self) {
        if self
            .selected_detail_row()
            .is_some_and(|row| row.is_reference())
        {
            self.view = WorkspacePanelView::ConfirmRemoveRef;
        }
    }

    /// Cycle the add-ref field focus.
    pub fn focus_next_field(&mut self) {
        if self.view == WorkspacePanelView::AddRef {
            self.add_focus = 1 - self.add_focus;
        }
    }

    /// Insert `ch` into the active form field.
    pub fn insert_char(&mut self, ch: char) {
        match self.view {
            WorkspacePanelView::Rename => self.rename.insert(ch),
            WorkspacePanelView::AddRef if self.add_focus == 0 => self.add_path.insert(ch),
            WorkspacePanelView::AddRef => self.add_label.insert(ch),
            _ => {}
        }
    }

    /// Delete the character before the caret in the active form field.
    pub fn backspace(&mut self) {
        match self.view {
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

    /// Workspace rename/delete act on: detail when open, otherwise browse selection.
    #[must_use]
    pub fn target_workspace(&self) -> Option<&Workspace> {
        match self.view {
            WorkspacePanelView::Browse => self.selected_workspace(),
            _ => self
                .detail_workspace()
                .or_else(|| self.selected_workspace()),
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
        match self.view {
            WorkspacePanelView::Rename => self.rename.delete(),
            WorkspacePanelView::AddRef if self.add_focus == 0 => self.add_path.delete(),
            WorkspacePanelView::AddRef => self.add_label.delete(),
            _ => {}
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
            if !matches!(
                self.view,
                WorkspacePanelView::Closed | WorkspacePanelView::Browse
            ) {
                self.view = WorkspacePanelView::Browse;
            }
        }
        let count = self.row_count();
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

/// One labeled cluster of conversation indices for the AI sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarGroup {
    /// Header text. Empty when the caller should omit the header.
    pub label: String,
    /// Agent indices in this cluster, in the original relative order.
    pub indices: Vec<usize>,
}

/// Groups `indices` by workspace member.
///
/// Conversations whose directory is not a member land in `unspecified`. A
/// single cluster keeps an empty label so the sidebar stays a flat list.
#[must_use]
pub fn group_sidebar_agents(
    indices: &[usize],
    member_dir_of: impl Fn(usize) -> Option<PathBuf>,
    project_root: &Path,
    workspace: Option<&Workspace>,
    unspecified: &str,
) -> Vec<SidebarGroup> {
    if indices.is_empty() {
        return Vec::new();
    }
    let Some(workspace) = workspace else {
        return vec![SidebarGroup {
            label: String::new(),
            indices: indices.to_vec(),
        }];
    };

    let mut buckets: Vec<(String, Vec<usize>)> = workspace
        .members
        .iter()
        .map(|member| (member_label(member), Vec::new()))
        .collect();
    let mut unspecified_indices = Vec::new();
    for &index in indices {
        let dir = member_dir_of(index).unwrap_or_else(|| project_root.to_path_buf());
        if let Some(position) = workspace
            .members
            .iter()
            .position(|member| path_matches(&dir, &member.path))
        {
            buckets[position].1.push(index);
        } else {
            unspecified_indices.push(index);
        }
    }

    let mut groups: Vec<SidebarGroup> = buckets
        .into_iter()
        .filter(|(_, indices)| !indices.is_empty())
        .map(|(label, indices)| SidebarGroup { label, indices })
        .collect();
    if !unspecified_indices.is_empty() {
        groups.push(SidebarGroup {
            label: unspecified.to_string(),
            indices: unspecified_indices,
        });
    }
    if groups.len() == 1 {
        groups[0].label.clear();
    }
    groups
}

fn member_label(member: &WorkspaceMember) -> String {
    match &member.branch {
        Some(branch) => format!("{} @ {branch}", member.name),
        None => member.name.clone(),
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
    fn group_sidebar_agents_follows_member_order_and_unspecified() {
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
            &alpha,
            Some(&ws),
            "Unspecified",
        );
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].label, "alpha");
        assert_eq!(groups[0].indices, vec![1, 2]);
        assert_eq!(groups[1].label, "beta");
        assert_eq!(groups[1].indices, vec![0]);
    }

    #[test]
    fn group_sidebar_agents_omits_header_for_a_single_cluster() {
        let root = tempfile::tempdir().unwrap();
        let alpha = root.path().join("alpha");
        std::fs::create_dir_all(&alpha).unwrap();
        let ws = workspace("w", "demo", None, vec![member("alpha", &alpha)]);
        let groups = group_sidebar_agents(
            &[0, 1],
            |_| Some(alpha.clone()),
            &alpha,
            Some(&ws),
            "Unspecified",
        );
        assert_eq!(groups.len(), 1);
        assert!(groups[0].label.is_empty());
        assert_eq!(groups[0].indices, vec![0, 1]);
    }

    #[test]
    fn group_sidebar_agents_is_flat_without_a_workspace() {
        let groups =
            group_sidebar_agents(&[2, 0], |_| None, Path::new("/tmp"), None, "Unspecified");
        assert_eq!(
            groups,
            vec![SidebarGroup {
                label: String::new(),
                indices: vec![2, 0],
            }]
        );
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
}
