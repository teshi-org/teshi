//! Project identity, generation, and switch-transaction state for the TUI.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Result;
use teshi_engine::workspace::{self, WorkspaceRegistry};
use teshi_engine::{ProjectGeneration, ProjectIdentity, ProjectStamp, RecentProjectEntry};

use crate::app::MainTab;

/// A project-scoped object that must be resolved before activation can change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DirtyProjectObject {
    Feature(PathBuf),
    Requirement(String),
    TestPoint(String),
    AgentProposal,
}

impl DirtyProjectObject {
    /// Describe the unsaved project-owned object in a switch confirmation.
    pub fn label(&self) -> String {
        match self {
            Self::Feature(path) => format!("Feature buffer: {}", path.display()),
            Self::Requirement(id) => format!("Requirement draft: {id}"),
            Self::TestPoint(id) => format!("Test-point edit: {id}"),
            Self::AgentProposal => "Unapplied Agent proposal".to_string(),
        }
    }
}

/// Lifecycle stage of a project switch request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitchPhase {
    Active,
    ResolveTarget,
    ResolveDirty,
    QuiesceTasks,
    Prepare,
    Commit,
}

/// User-visible switch overlay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitchOverlay {
    None,
    Picker { selection: usize },
    OpenPath { input: String },
    Dirty { target: ProjectIdentity },
    Busy { target: ProjectIdentity },
}

/// One row in the project / workspace picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitchTarget {
    /// A registered workspace, opened at its primary directory.
    Workspace {
        /// Stable workspace identity.
        workspace_id: String,
        /// Display name.
        name: String,
        /// Primary directory.
        member_path: PathBuf,
        /// Whether that primary directory is currently missing.
        missing_primary: bool,
        /// Number of writable directories.
        member_count: usize,
        /// Number of reference directories.
        ref_count: usize,
        /// RFC 3339 last-used timestamp, when known.
        last_used_at: Option<String>,
    },
    /// A recent directory that does not belong to any workspace.
    StandaloneDir(RecentProjectEntry),
}

impl SwitchTarget {
    /// Title shown in the picker list.
    #[must_use]
    pub fn picker_title(&self) -> String {
        match self {
            Self::Workspace { name, .. } => name.clone(),
            Self::StandaloneDir(entry) => entry.display_name.clone(),
        }
    }

    /// Secondary path / counts shown next to the title.
    #[must_use]
    pub fn picker_detail(&self) -> String {
        match self {
            Self::Workspace {
                member_path,
                member_count,
                ref_count,
                missing_primary,
                ..
            } => {
                let missing = if *missing_primary {
                    format!("  {}", crate::i18n::t("workspace.panel.missing"))
                } else {
                    String::new()
                };
                let counts = crate::i18n::fill(
                    crate::i18n::t("workspace.panel.counts"),
                    &[
                        ("members", &member_count.to_string()),
                        ("refs", &ref_count.to_string()),
                    ],
                );
                format!("{}  {counts}{missing}", member_path.display())
            }
            Self::StandaloneDir(entry) => entry.root.clone(),
        }
    }

    /// Directory to open, when the primary path is available.
    #[must_use]
    pub fn switch_path(&self) -> Option<&Path> {
        match self {
            Self::Workspace {
                member_path,
                missing_primary,
                ..
            } if !*missing_primary && !member_path.as_os_str().is_empty() => {
                Some(member_path.as_path())
            }
            Self::StandaloneDir(entry) => Some(Path::new(&entry.root)),
            Self::Workspace { .. } => None,
        }
    }
}

/// Builds picker rows: workspaces first (current directory, then last used),
/// then recent standalone directories that are not in a workspace.
#[must_use]
pub fn collect_switch_targets(
    registry: &WorkspaceRegistry,
    recent: Vec<RecentProjectEntry>,
    current: &Path,
) -> Vec<SwitchTarget> {
    let current_workspace =
        workspace::workspace_for_path(registry, current).map(|ws| ws.id.clone());
    let mut workspaces: Vec<(bool, Option<String>, SwitchTarget)> = registry
        .workspaces
        .iter()
        .map(|workspace| {
            let resolved = workspace::resolve_workspace_paths(workspace);
            let primary = workspace.members.first();
            let target = SwitchTarget::Workspace {
                workspace_id: workspace.id.clone(),
                name: workspace.name.clone(),
                member_path: primary
                    .map(|member| member.path.clone())
                    .unwrap_or_default(),
                missing_primary: primary.is_none() || resolved.primary_missing(workspace),
                member_count: workspace.members.len(),
                ref_count: workspace.reference_dirs.len(),
                last_used_at: workspace.last_used_at.clone(),
            };
            let is_current = current_workspace.as_deref() == Some(workspace.id.as_str());
            (is_current, workspace.last_used_at.clone(), target)
        })
        .collect();
    workspaces.sort_by(|left, right| {
        right
            .0
            .cmp(&left.0)
            .then_with(|| right.1.cmp(&left.1))
            .then_with(|| left.2.picker_title().cmp(&right.2.picker_title()))
    });
    let mut targets: Vec<SwitchTarget> = workspaces
        .into_iter()
        .map(|(_, _, target)| target)
        .collect();
    for entry in recent {
        if workspace::workspace_for_path(registry, Path::new(&entry.root)).is_some() {
            continue;
        }
        targets.push(SwitchTarget::StandaloneDir(entry));
    }
    targets
}

/// The entry point and navigation to apply when a project switch succeeds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProjectSwitchOrigin {
    ProjectPicker,
    Workspace,
    ChatDirectory,
    WorktreeCreate,
    ChatView { tab: MainTab, agent_id: usize },
}

/// A pending request that has not reached commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingProjectSwitch {
    pub target: ProjectIdentity,
    pub dirty: Vec<DirtyProjectObject>,
    pub(crate) origin: ProjectSwitchOrigin,
}

/// State shared by the switch UI and project-scoped event guards.
#[derive(Debug, Clone)]
pub struct ProjectSwitchState {
    pub active: ProjectStamp,
    pub phase: SwitchPhase,
    pub overlay: SwitchOverlay,
    pub pending: Option<PendingProjectSwitch>,
    pub targets: Vec<SwitchTarget>,
    quiesce_deadline: Option<Instant>,
}

impl ProjectSwitchState {
    /// Create active state for the initial normalized project identity.
    pub fn new(identity: ProjectIdentity) -> Self {
        Self {
            active: ProjectStamp {
                identity,
                generation: ProjectGeneration::INITIAL,
            },
            phase: SwitchPhase::Active,
            overlay: SwitchOverlay::None,
            pending: None,
            targets: Vec::new(),
            quiesce_deadline: None,
        }
    }

    /// Return whether input and results belong to an active committed project.
    pub fn is_active(&self) -> bool {
        self.phase == SwitchPhase::Active && matches!(self.overlay, SwitchOverlay::None)
    }

    /// Compare a requested identity with the active project.
    pub fn same_project(&self, target: &ProjectIdentity) -> bool {
        self.active.identity == *target
    }

    /// Start a switch request without discarding the active context.
    pub fn begin(
        &mut self,
        target: ProjectIdentity,
        dirty: Vec<DirtyProjectObject>,
        busy: bool,
    ) -> SwitchDecision {
        if self.same_project(&target) {
            self.overlay = SwitchOverlay::None;
            self.pending = None;
            self.phase = SwitchPhase::Active;
            self.quiesce_deadline = None;
            return SwitchDecision::Noop;
        }
        self.phase = if dirty.is_empty() {
            SwitchPhase::QuiesceTasks
        } else {
            SwitchPhase::ResolveDirty
        };
        self.pending = Some(PendingProjectSwitch {
            target: target.clone(),
            dirty,
            origin: ProjectSwitchOrigin::ProjectPicker,
        });
        self.quiesce_deadline = None;
        self.overlay = if busy {
            SwitchOverlay::Busy { target }
        } else if self
            .pending
            .as_ref()
            .is_some_and(|request| !request.dirty.is_empty())
        {
            SwitchOverlay::Dirty { target }
        } else {
            SwitchOverlay::None
        };
        if matches!(self.overlay, SwitchOverlay::None) {
            SwitchDecision::Ready
        } else {
            SwitchDecision::NeedsConfirmation
        }
    }

    /// Open recent standalone directories and clear any earlier uncommitted request.
    pub fn begin_picker(&mut self, recent: Vec<RecentProjectEntry>) {
        self.begin_targets(
            recent
                .into_iter()
                .map(SwitchTarget::StandaloneDir)
                .collect(),
        );
    }

    /// Open the combined workspace / standalone picker.
    pub fn begin_targets(&mut self, targets: Vec<SwitchTarget>) {
        self.targets = targets;
        self.overlay = SwitchOverlay::Picker { selection: 0 };
        self.phase = SwitchPhase::ResolveTarget;
        self.pending = None;
        self.quiesce_deadline = None;
    }

    /// Replace the picker with a directory text input.
    pub fn begin_open_path(&mut self) {
        self.overlay = SwitchOverlay::OpenPath {
            input: String::new(),
        };
        self.phase = SwitchPhase::ResolveTarget;
        self.pending = None;
        self.quiesce_deadline = None;
    }

    /// Append one printable path character while the path field owns input.
    pub fn append_path_input(&mut self, ch: char) {
        if let SwitchOverlay::OpenPath { input } = &mut self.overlay {
            input.push(ch);
        }
    }

    /// Remove the final path character from the active directory field.
    pub fn backspace_path_input(&mut self) {
        if let SwitchOverlay::OpenPath { input } = &mut self.overlay {
            input.pop();
        }
    }

    /// Return the directory draft while the Open path field is visible.
    pub fn path_input(&self) -> Option<&str> {
        match &self.overlay {
            SwitchOverlay::OpenPath { input } => Some(input.as_str()),
            _ => None,
        }
    }

    /// Start the bounded wait for project-owned tasks to exit.
    pub fn start_quiesce_wait(&mut self, timeout: Duration) {
        self.quiesce_deadline = Some(Instant::now() + timeout);
    }

    /// Return whether the current task-exit acknowledgement deadline has expired.
    pub fn quiesce_timed_out(&self) -> bool {
        self.quiesce_deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
    }

    /// Move recent-project selection while clamping to visible entries.
    pub fn move_picker(&mut self, delta: isize) {
        let SwitchOverlay::Picker { selection } = &mut self.overlay else {
            return;
        };
        if self.targets.is_empty() {
            *selection = 0;
            return;
        }
        *selection = if delta.is_negative() {
            selection.saturating_sub(delta.unsigned_abs())
        } else {
            selection
                .saturating_add(delta as usize)
                .min(self.targets.len() - 1)
        };
    }

    /// Highlighted picker row.
    #[must_use]
    pub fn picker_selection(&self) -> Option<&SwitchTarget> {
        let SwitchOverlay::Picker { selection } = self.overlay else {
            return None;
        };
        self.targets.get(selection)
    }

    /// Resolve the highlighted recent entry to a project identity.
    pub fn picker_target(&self) -> Option<ProjectIdentity> {
        self.picker_selection()
            .and_then(SwitchTarget::switch_path)
            .map(ProjectIdentity::from_root)
    }

    /// Cancel the request and preserve the current project and generation.
    pub fn cancel(&mut self) {
        self.phase = SwitchPhase::Active;
        self.overlay = SwitchOverlay::None;
        self.pending = None;
        self.quiesce_deadline = None;
    }

    /// Enter detached preparation after dirty-state and task resolution.
    pub fn mark_preparing(&mut self) {
        self.phase = SwitchPhase::Prepare;
        self.overlay = SwitchOverlay::None;
        self.quiesce_deadline = None;
    }

    /// Mark the final context replacement boundary.
    pub fn mark_committing(&mut self) {
        self.phase = SwitchPhase::Commit;
        self.overlay = SwitchOverlay::None;
        self.quiesce_deadline = None;
    }

    /// Activate a prepared context and advance its event generation exactly once.
    pub fn mark_committed(&mut self, identity: ProjectIdentity) {
        self.active = ProjectStamp {
            identity,
            generation: self.active.generation.next(),
        };
        self.phase = SwitchPhase::Active;
        self.overlay = SwitchOverlay::None;
        self.pending = None;
        self.quiesce_deadline = None;
    }

    /// Accept only results owned by the currently active project generation.
    pub fn accepts(&self, stamp: &ProjectStamp) -> bool {
        self.active == *stamp && self.phase == SwitchPhase::Active
    }

    /// Capture the active project identity and generation for asynchronous work.
    pub fn current_stamp(&self) -> ProjectStamp {
        self.active.clone()
    }
}

/// Result of starting a switch request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitchDecision {
    Noop,
    NeedsConfirmation,
    Ready,
}

/// Validate a target before it reaches the switch state machine.
///
/// # Errors
/// Returns path canonicalization or current-directory resolution errors.
pub fn resolve_project_target(path: impl Into<PathBuf>) -> Result<ProjectIdentity> {
    ProjectIdentity::new(path.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    use tempfile::tempdir;

    fn recent_entry(root: &Path) -> RecentProjectEntry {
        RecentProjectEntry {
            root: root.to_string_lossy().into_owned(),
            display_name: root
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            last_opened_ms: 0,
        }
    }

    #[test]
    fn same_project_is_a_noop_without_generation_change() {
        let root = tempdir().unwrap();
        let identity = ProjectIdentity::new(root.path()).unwrap();
        let mut state = ProjectSwitchState::new(identity.clone());
        let before = state.current_stamp();
        assert_eq!(
            state.begin(
                identity,
                vec![DirtyProjectObject::Requirement("doc-1".to_string())],
                true,
            ),
            SwitchDecision::Noop
        );
        assert_eq!(state.current_stamp(), before);
        assert!(state.is_active());
        assert_eq!(state.overlay, SwitchOverlay::None);
        assert!(state.pending.is_none());
    }

    #[test]
    fn dirty_switch_stays_before_commit_until_cancel_or_resolution() {
        let a = tempdir().unwrap();
        let b = tempdir().unwrap();
        let mut state = ProjectSwitchState::new(ProjectIdentity::new(a.path()).unwrap());
        let target = ProjectIdentity::new(b.path()).unwrap();
        let before = state.current_stamp();
        let dirty = vec![
            DirtyProjectObject::Feature(a.path().join("draft.feature")),
            DirtyProjectObject::Requirement("doc-2".to_string()),
            DirtyProjectObject::TestPoint("tp-1".to_string()),
            DirtyProjectObject::AgentProposal,
        ];
        assert_eq!(
            state.begin(target.clone(), dirty.clone(), false),
            SwitchDecision::NeedsConfirmation
        );
        assert_eq!(state.phase, SwitchPhase::ResolveDirty);
        assert_eq!(
            state.pending,
            Some(PendingProjectSwitch {
                target,
                dirty,
                origin: ProjectSwitchOrigin::ProjectPicker,
            })
        );
        assert!(matches!(state.overlay, SwitchOverlay::Dirty { .. }));
        state.cancel();
        assert!(state.is_active());
        assert_eq!(state.current_stamp(), before);
        assert!(state.pending.is_none());
    }

    #[test]
    fn commit_enters_prepare_then_increments_generation_once() {
        let a = tempdir().unwrap();
        let b = tempdir().unwrap();
        let a_id = ProjectIdentity::new(a.path()).unwrap();
        let b_id = ProjectIdentity::new(b.path()).unwrap();
        let mut state = ProjectSwitchState::new(a_id);
        let old = state.current_stamp();
        assert_eq!(
            state.begin(b_id.clone(), Vec::new(), false),
            SwitchDecision::Ready
        );
        assert_eq!(state.phase, SwitchPhase::QuiesceTasks);
        assert!(state.pending.is_some());
        state.mark_preparing();
        assert_eq!(state.phase, SwitchPhase::Prepare);
        assert_eq!(state.current_stamp(), old);
        state.mark_committed(b_id.clone());
        assert_eq!(state.phase, SwitchPhase::Active);
        assert_eq!(state.overlay, SwitchOverlay::None);
        assert!(state.pending.is_none());
        assert_eq!(state.active.identity, b_id);
        assert_eq!(state.active.generation, ProjectGeneration::new(1));
        assert!(!state.accepts(&old));
        assert!(state.accepts(&state.current_stamp()));

        let b_stamp = state.current_stamp();
        assert_eq!(
            state.begin(old.identity.clone(), Vec::new(), false),
            SwitchDecision::Ready
        );
        state.mark_preparing();
        state.mark_committed(old.identity.clone());
        assert_eq!(state.active.identity, old.identity);
        assert_eq!(state.active.generation, ProjectGeneration::new(2));
        assert!(!state.accepts(&old));
        assert!(!state.accepts(&b_stamp));
        assert!(state.accepts(&state.current_stamp()));
    }

    #[test]
    fn stale_project_events_are_rejected_by_identity_generation_and_phase() {
        let a = tempdir().unwrap();
        let b = tempdir().unwrap();
        let c = tempdir().unwrap();
        let a_id = ProjectIdentity::new(a.path()).unwrap();
        let b_id = ProjectIdentity::new(b.path()).unwrap();
        let c_id = ProjectIdentity::new(c.path()).unwrap();
        let mut state = ProjectSwitchState::new(a_id.clone());
        let old = state.current_stamp();
        let wrong_identity = ProjectStamp {
            identity: c_id,
            generation: old.generation,
        };
        let wrong_generation = ProjectStamp {
            identity: a_id,
            generation: old.generation.next(),
        };

        assert!(!state.accepts(&wrong_identity));
        assert!(!state.accepts(&wrong_generation));
        assert!(state.accepts(&old));

        assert_eq!(
            state.begin(b_id.clone(), Vec::new(), false),
            SwitchDecision::Ready
        );
        assert!(!state.accepts(&old));
        state.mark_preparing();
        assert!(!state.accepts(&state.current_stamp()));
        state.mark_committed(b_id.clone());

        let current = state.current_stamp();
        let stale_b_generation = ProjectStamp {
            identity: b_id,
            generation: old.generation,
        };
        assert!(!state.accepts(&old));
        assert!(!state.accepts(&stale_b_generation));
        assert!(state.accepts(&current));
    }

    #[test]
    fn busy_switch_requires_confirmation_and_cancel_restores_active_state() {
        let a = tempdir().unwrap();
        let b = tempdir().unwrap();
        let mut state = ProjectSwitchState::new(ProjectIdentity::new(a.path()).unwrap());
        let target = ProjectIdentity::new(b.path()).unwrap();
        let before = state.current_stamp();

        assert_eq!(
            state.begin(target.clone(), Vec::new(), true),
            SwitchDecision::NeedsConfirmation
        );
        assert_eq!(state.phase, SwitchPhase::QuiesceTasks);
        assert_eq!(state.overlay, SwitchOverlay::Busy { target });
        assert!(!state.accepts(&before));

        state.cancel();
        assert!(state.is_active());
        assert_eq!(state.current_stamp(), before);
        assert!(state.accepts(&before));
    }

    #[test]
    fn picker_navigation_clamps_and_returns_the_selected_identity() {
        let a = tempdir().unwrap();
        let b = tempdir().unwrap();
        let c = tempdir().unwrap();
        let mut state = ProjectSwitchState::new(ProjectIdentity::new(a.path()).unwrap());
        state.begin_picker(vec![
            recent_entry(a.path()),
            recent_entry(b.path()),
            recent_entry(c.path()),
        ]);

        assert_eq!(state.phase, SwitchPhase::ResolveTarget);
        assert_eq!(state.overlay, SwitchOverlay::Picker { selection: 0 });
        assert_eq!(
            state.picker_target(),
            Some(ProjectIdentity::from_root(a.path()))
        );

        state.move_picker(1);
        assert_eq!(state.overlay, SwitchOverlay::Picker { selection: 1 });
        assert_eq!(
            state.picker_target(),
            Some(ProjectIdentity::from_root(b.path()))
        );
        state.move_picker(isize::MAX);
        assert_eq!(state.overlay, SwitchOverlay::Picker { selection: 2 });
        state.move_picker(isize::MAX);
        assert_eq!(state.overlay, SwitchOverlay::Picker { selection: 2 });
        state.move_picker(isize::MIN);
        assert_eq!(state.overlay, SwitchOverlay::Picker { selection: 0 });
        state.move_picker(isize::MIN);
        assert_eq!(state.overlay, SwitchOverlay::Picker { selection: 0 });

        state.cancel();
        state.move_picker(1);
        assert_eq!(state.overlay, SwitchOverlay::None);
        assert!(state.picker_target().is_none());
    }

    #[test]
    fn picker_with_empty_history_keeps_an_invalid_selection_safe() {
        let root = tempdir().unwrap();
        let mut state = ProjectSwitchState::new(ProjectIdentity::new(root.path()).unwrap());
        state.begin_picker(Vec::new());
        state.move_picker(isize::MAX);
        state.move_picker(isize::MIN);
        assert_eq!(state.overlay, SwitchOverlay::Picker { selection: 0 });
        assert!(state.picker_target().is_none());

        state.overlay = SwitchOverlay::Picker { selection: 99 };
        assert!(state.picker_target().is_none());
        state.cancel();
        assert!(state.is_active());
    }

    #[test]
    fn open_path_input_and_quiesce_timeout_are_bounded_state_transitions() {
        let root = tempdir().unwrap();
        let mut state = ProjectSwitchState::new(ProjectIdentity::new(root.path()).unwrap());
        state.begin_open_path();
        state.append_path_input('C');
        state.append_path_input(':');
        state.append_path_input('\\');
        assert_eq!(state.path_input(), Some("C:\\"));
        state.backspace_path_input();
        assert_eq!(state.path_input(), Some("C:"));
        state.start_quiesce_wait(Duration::ZERO);
        assert!(state.quiesce_timed_out());
        state.cancel();
        assert!(state.is_active());
    }

    #[test]
    fn target_path_aliases_resolve_to_one_identity_and_same_project_is_a_noop() {
        let root = tempdir().unwrap();
        let nested = root.path().join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        let canonical = resolve_project_target(&nested).unwrap();
        let alias = resolve_project_target(nested.join(".").join("..").join("nested")).unwrap();
        let trailing = resolve_project_target(PathBuf::from(format!(
            "{}{}",
            nested.display(),
            std::path::MAIN_SEPARATOR
        )))
        .unwrap();

        assert_eq!(canonical, alias);
        assert_eq!(canonical, trailing);

        let mut state = ProjectSwitchState::new(canonical.clone());
        let before = state.current_stamp();
        assert_eq!(state.begin(alias, Vec::new(), false), SwitchDecision::Noop);
        assert_eq!(state.current_stamp(), before);
        assert_eq!(state.active.identity, canonical);
    }

    #[test]
    fn missing_absolute_target_is_held_pending_until_the_app_prepares_it() {
        let root = tempdir().unwrap();
        let missing = root.path().join("does-not-exist");
        let target = resolve_project_target(&missing).unwrap();
        assert_eq!(target.root(), missing);

        let active = ProjectIdentity::new(root.path()).unwrap();
        let mut state = ProjectSwitchState::new(active.clone());
        assert_eq!(
            state.begin(target.clone(), Vec::new(), false),
            SwitchDecision::Ready
        );
        assert_eq!(state.active.identity, active);
        assert_eq!(state.phase, SwitchPhase::QuiesceTasks);
        assert_eq!(
            state.pending.as_ref().map(|request| &request.target),
            Some(&target)
        );
    }

    #[test]
    fn switch_targets_put_the_current_workspace_first_then_standalone_dirs() {
        let root = tempdir().unwrap();
        let registry_root = root.path().join("registry");
        std::fs::create_dir_all(&registry_root).unwrap();
        let current = root.path().join("current");
        let other = root.path().join("other");
        let standalone = root.path().join("standalone");
        std::fs::create_dir_all(&current).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::create_dir_all(&standalone).unwrap();

        teshi_engine::workspace::create_workspace(&registry_root, "other", &[other]).unwrap();
        teshi_engine::workspace::create_workspace(
            &registry_root,
            "current",
            std::slice::from_ref(&current),
        )
        .unwrap();
        teshi_engine::workspace::touch_last_used(
            &registry_root,
            &teshi_engine::workspace::load_registry(&registry_root)
                .unwrap()
                .workspaces[0]
                .id,
        )
        .unwrap();

        let registry = teshi_engine::workspace::load_registry(&registry_root).unwrap();
        let targets = collect_switch_targets(
            &registry,
            vec![recent_entry(&standalone), recent_entry(&current)],
            &current,
        );

        assert_eq!(targets[0].picker_title(), "current");
        assert!(matches!(
            &targets[0],
            SwitchTarget::Workspace { name, .. } if name == "current"
        ));
        assert_eq!(targets[1].picker_title(), "other");
        assert_eq!(targets.len(), 3);
        assert!(matches!(targets[2], SwitchTarget::StandaloneDir(_)));
        assert_eq!(
            targets[2].picker_title(),
            standalone.file_name().unwrap().to_string_lossy()
        );
    }

    #[test]
    fn empty_member_workspace_is_marked_missing_and_has_no_switch_path() {
        let registry = WorkspaceRegistry {
            version: teshi_engine::workspace::REGISTRY_VERSION,
            workspaces: vec![teshi_engine::workspace::Workspace {
                id: "empty".into(),
                name: "empty".into(),
                project_id: None,
                port_base: teshi_engine::workspace::DEFAULT_PORT_BASE,
                target_dir: None,
                created_at: "2026-01-01T00:00:00Z".into(),
                last_used_at: None,
                revision: 0,
                members: Vec::new(),
                reference_dirs: Vec::new(),
            }],
        };
        let targets = collect_switch_targets(&registry, Vec::new(), Path::new("/tmp"));
        assert_eq!(targets.len(), 1);
        assert!(targets[0].switch_path().is_none());
    }
}
