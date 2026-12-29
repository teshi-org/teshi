use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::app::{AiSidebarSection, MainTab, MindMapFocus, ViewStage};
use crate::authoring_tab::{LinkedMindMapMode, RequirementsEditorMode, RequirementsFocus};
use crate::test_points_tab::TestPointsFocus;

/// Inputs for [`Action::from_key_event`] to resolve mode-specific bindings.
#[derive(Debug, Clone, Copy)]
pub struct KeyContext {
    pub step_keyword_picker_active: bool,
    pub step_input_active: bool,
    pub external_change_prompt_active: bool,
    pub agent_change_prompt_active: bool,
    pub active_tab: MainTab,
    pub view_stage: ViewStage,
    pub explore_edit_mode: bool,
    pub pending_char: Option<char>,
    pub mindmap_focus: MindMapFocus,
    pub mindmap_ai_panel_visible: bool,
    pub ai_input_focused: bool,
    /// Whether the AI composer's right-side action button (Send/Stop/Queue) has focus.
    pub ai_composer_button_focused: bool,
    /// Whether the AI tab's Chat sidebar owns list navigation.
    pub ai_sidebar_focused: bool,
    /// Whether the AI tab's Chat sidebar is on screen and can take focus.
    pub ai_sidebar_visible: bool,
    pub slash_suggestion_active: bool,
    /// Whether the `@` mention context popup is open and accepting keyboard keys.
    pub mention_popup_active: bool,
    /// Whether the auth management panel is currently open (as an overlay).
    pub auth_panel_active: bool,
    /// Whether the model profile management panel is currently open.
    pub model_panel_active: bool,
    /// Whether the model panel is in "adding" form mode (vs list mode).
    pub model_panel_adding: bool,
    /// Whether the session browser panel is currently open.
    pub session_panel_active: bool,
    /// Whether Ctrl+R prompt-history search owns input.
    pub history_search_active: bool,
    /// Whether the fullscreen composer draft editor is open.
    pub composer_editor_active: bool,
    /// Whether the Change Summary overlay is visible.
    pub change_summary_visible: bool,
    /// Whether the AI agent is currently waiting for an LLM response.
    pub ai_status_waiting: bool,
    /// Whether the scenario location dropdown is open in the MindMap preview panel.
    pub scenario_dropdown_open: bool,
    /// Whether the approval mode selection panel is open.
    pub approval_panel_active: bool,
    /// Whether the agent profile selection panel is open.
    pub agent_profile_panel_active: bool,
    /// Whether the agent/registry panel quick-search input is focused.
    pub agent_panel_search_active: bool,
    /// Active pane when the Requirements tab is selected.
    pub requirements_focus: RequirementsFocus,
    /// Independent Markdown editor mode.
    pub requirements_editor_mode: RequirementsEditorMode,
    /// Interactive mode of the embedded Linked Test Points mindmap pane.
    pub requirements_linked_mode: LinkedMindMapMode,
    /// Active pane when the Test Points tab is selected.
    pub test_points_focus: TestPointsFocus,
    /// Whether the active test-point field owns printable input.
    pub test_points_editing: bool,
    /// Model/session deletion confirmation captures all input.
    pub delete_confirmation_active: bool,
    /// Whether a Requirements filter/iteration overlay is open.
    pub requirements_overlay_active: bool,
    /// The Requirements overlay accepts text rather than list-navigation keys.
    pub requirements_text_overlay: bool,
    /// Iteration/priority choice overlays support list navigation.
    pub requirements_list_overlay: bool,
    /// Whether the AI generation source-scope confirmation overlay is open.
    pub generation_scope_prompt_active: bool,

    /// Whether the quit confirmation panel is open.
    pub quit_pending_confirm: bool,
    /// Whether the "Interrupt the current run?" confirmation owns input.
    pub ai_interrupt_confirm: bool,

    /// Whether an external ACP agent has a pending permission prompt.
    pub acp_permission_pending: bool,
    /// Whether the project switcher owns keyboard input.
    pub project_switch_active: bool,
    /// Whether the `:` command line owns printable input.
    pub command_line_active: bool,
    /// Whether Ctrl+C should copy instead of acting like Escape.
    ///
    /// True when the composer, chat history, or editor has an active selection
    /// that [`Action::CopySelection`] would own.
    pub has_copyable_selection: bool,
}

/// Directory binding for a conversation started from a sidebar workspace header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewChatAnchor {
    /// Run in this directory and keep the chat in that workspace group.
    Directory(std::path::PathBuf),
    /// No project directory; the chat stays in the unspecified group.
    Unspecified,
}

/// High-level editor command derived from keyboard input.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)]
pub enum Action {
    /// Open the session Agent selector from the chat configuration row.
    AiOpenAgentSelector,
    /// Open the workspace list from the Project Picker.
    WorkspacePanelOpen,
    /// Open workspace details at the top-bar directory (`Alt+W` or click).
    WorkspacePanelLocate,
    /// Toggle whether project views follow the selected conversation.
    WorkspaceToggleLock,
    /// Switch to the next directory of the workspace shown on the composer border.
    WorkspaceNextMember,
    /// Start creating a new workspace inside the workspace overlay.
    WorkspaceCreateBegin,
    /// Inspect the selected workspace inside the workspace overlay.
    WorkspaceInspect,
    /// Start attaching a directory inside the workspace detail view.
    WorkspaceAttachMemberBegin,
    /// Start creating a linked git worktree from the workspace or directory picker.
    WorkspaceCreateWorktreeBegin,
    /// Start archiving the selected directory inside the workspace detail view.
    WorkspaceArchiveMemberBegin,
    /// Start adding a reference directory inside the workspace detail view.
    WorkspaceAddRefBegin,
    /// Start removing the selected reference directory inside the workspace detail view.
    WorkspaceRemoveRefBegin,
    /// Start renaming the focused workspace inside the workspace overlay.
    WorkspaceRenameBegin,
    /// Start unregistering the focused workspace inside the workspace overlay.
    WorkspaceDeleteBegin,
    /// Focus one text field row inside a multi-field workspace form dialog.
    WorkspaceFocusField(usize),
    /// Open the lightweight directory picker from the composer toolbar directory.
    DirPickerOpen,
    /// Switch the directory picker into manual path entry mode.
    DirPickerInputBegin,
    /// Toggle the completed process of a user turn without moving input focus.
    AiToggleTurn(usize),
    /// Toggle one reasoning body; `usize::MAX` identifies live native reasoning.
    AiToggleThought(usize),
    /// Toggle one external tool group inside a turn's execution process.
    AiToggleTools(usize),
    /// Copy one fenced code block from a chat message.
    AiCopyCodeBlock {
        message_index: usize,
        block_index: usize,
    },
    /// Copy one chat message's raw text to the clipboard.
    AiCopyMessage(usize),
    /// Jump chat history scroll so the target projected row sits at the top.
    AiJumpToLine(usize),
    /// Jump to the previous user turn anchor in chat history (`{` / `Alt+[`).
    AiTurnPrev,
    /// Jump to the next user turn anchor in chat history (`}` / `Alt+]`).
    AiTurnNext,
    /// Open the in-conversation `/` search bar in chat history.
    AiChatSearchStart,
    /// Jump to the next/previous match of the active chat search (`n`/`N`).
    AiChatSearchStep(isize),
    /// Rescan Feature files while preserving unsaved buffers.
    RefreshFeatures,
    /// Pan the focused Explore pane without moving keyboard focus.
    ExplorePan(isize),
    // Editor movement (stage 3)
    MoveUp,
    MoveDown,
    MoveLeft,
    MoveRight,
    MoveHome,
    MoveEnd,
    PageUp,
    PageDown,
    /// Jump to the first/last item of the active list, tree, or document.
    NavigateFirst,
    NavigateLast,
    // Text editing
    Insert(char),
    Enter,
    Backspace,
    Delete,
    InsertNewline,
    // BDD structural editing
    MoveStepUp,
    MoveStepDown,
    /// Navigate to the previous sibling step within the same scenario (Shift+Up).
    MoveSiblingUp,
    /// Navigate to the next sibling step within the same scenario (Shift+Down).
    MoveSiblingDown,
    SwitchKeyword(&'static str),
    InsertStepBelow,
    InsertStepAbove,
    NewScenario,
    DeleteNode,
    CopyStep,
    PasteStep,
    ToggleScenarioFold,
    FoldAllScenarios,
    RunBackground,
    Undo,
    Redo,
    PendingChar(char),
    // AI context capsules
    /// Mount the pending last-focused context capsule onto the AI composer.
    ///
    /// `Tab` cycles composer focus and does not invoke this action.
    AiAttachSuggestedContext,
    /// Detach a mounted context capsule by index from the AI composer bar (click).
    AiRemoveAttachedContext(usize),
    // Requirements tab authoring
    ReqNewTestPoint,
    /// Enter Requirements text input.
    ReqEnterInsert,
    /// Return to Requirements navigation.
    ReqExitInsert,
    /// Leave the rendered preview for Vim Normal mode over the source (`e`).
    ReqEnterEditView,
    /// Return from Vim Normal mode to the rendered preview (`Esc`).
    ReqEnterPreview,
    /// Enter interactive mindmap edit mode in the Requirements Linked Test Points pane (`e`).
    ReqLinkedEnterEdit,
    /// Exit interactive mindmap edit mode back to readonly in Linked Test Points (`Esc`).
    ReqLinkedExitEdit,
    ReqNewDocument,
    /// Open confirmation to remove the selected document from the global library.
    ReqDeleteDocument,
    /// Open the iteration filter picker (`i` on the Requirements tree).
    ReqFilterOverlay,
    /// Cycle the Issues list filter (`Open` → `All` → `Bug`).
    ReqIssueFilter,
    /// Cycle current project, all projects, and unassigned requirements.
    ReqProjectScope,
    /// Toggle membership of the selected document in the current project.
    ReqProjectLink,
    /// Toggle path vs iteration grouping (`g` on the Requirements tree).
    ReqGroupToggle,
    /// Toggle implemented and verified requirement visibility (`H`, Current project only).
    ReqCompletedToggle,
    /// Open the action menu for the selected tree row (Space).
    ReqActionMenu,
    /// Toggle a folder or query row; open a document in the editor (Enter).
    ReqTreeActivate,
    /// Collapse the selected folder, query, or iteration row (`h`).
    ReqTreeCollapse,
    /// Expand the selected folder, query, or iteration row (`l`).
    ReqTreeExpand,
    /// Edit the selected document's iteration (`I` on the Requirements tree).
    ReqEditIteration,
    /// Edit the selected document's optional priority (`p` on the Requirements tree).
    ReqEditPriority,
    /// Reload the shared requirement library from disk (`R` on the tree).
    ReqReloadStore,
    /// Bounded Vim append/open/delete/yank operations for Requirements.
    ReqVimAppend,
    ReqVimOpenBelow,
    ReqVimOpenAbove,
    ReqVimDeleteChar,
    ReqVimDeleteLine,
    ReqVimYankLine,
    ReqVimPasteAfter,
    ReqVimPasteBefore,
    ReqVimWordForward,
    ReqVimWordBackward,
    ReqVimWordEnd,
    ReqVimLineStart,
    ReqVimFirstNonBlank,
    ReqVimLineEnd,
    ReqVimGoTop,
    ReqVimGoBottom,
    ReqVimVisualChar,
    ReqVimVisualLine,
    ReqVimVisualYank,
    ReqVimVisualDelete,
    /// Open the requirement-link picker modal from non-Requirements views.
    ReqLinkPickerOpen,
    /// Close the requirement-link picker modal without applying a new link.
    ReqLinkPickerClose,
    /// Confirm the highlighted requirement in the link picker modal.
    ReqLinkPickerConfirm,
    /// Jump to the Requirements tab on the highlighted document from the picker modal.
    ReqLinkPickerJump,
    /// Clear active requirement linkage across non-Requirements views.
    ReqLinkClear,
    /// Confirm the active Requirements overlay.
    OverlayConfirm,
    /// Cancel the active Requirements overlay.
    OverlayCancel,
    /// Move the overlay list selection up.
    OverlayMoveUp,
    /// Move the overlay list selection down.
    OverlayMoveDown,
    /// Insert into the overlay text field.
    OverlayInsert(char),
    /// Backspace in the overlay text field.
    OverlayBackspace,
    /// Delete the character under the overlay text cursor.
    OverlayDelete,
    /// Move the overlay text cursor.
    OverlayCursor(crate::authoring_tab::CursorMotion),
    /// Confirm the pending generation source-scope overlay.
    GenerationScopeConfirm,
    /// Cancel the pending generation source-scope overlay.
    GenerationScopeCancel,
    /// Change the pending generation iteration without starting gathering.
    GenerationScopeChangeIteration,
    // Test Points 2D MindMap canvas, CRUD, and linked workflow
    TpApprove,
    TpReject,
    TpBatchApprove,
    TpReviewFilter,
    TpFollowExcerpt,
    /// Advance from legacy review stage to Planning.
    TpContinueGeneration,
    /// Open a realized Gherkin scenario linked from the selected test point.
    TpFollowScenario,
    /// Start editing the selected test-point field in Inspector.
    TpEnterInsert,
    /// Commit the field or inline box edit and return to Normal mode.
    TpExitInsert,
    /// Discard a pending inline or inspector edit.
    TpCancelInsert,
    /// Select another linked scenario and scroll it into view.
    TpStepScenario(isize),
    /// Add a child test point beneath the selected node (`a`).
    TpAddChild,
    /// Add a sibling test point alongside the selected node (`n` / `O`).
    TpAddSibling,
    /// Start inline editing on the selected canvas node (`i` / `e` / `Enter`).
    TpInlineEdit,
    /// Delete the selected test point or branch subtree (`d` / `Delete`).
    TpDeleteNode,
    /// Undo the last Test Points MindMap edit (`u`).
    TpUndo,
    /// Redo the undone Test Points MindMap edit (`Ctrl+R`).
    TpRedo,
    /// Collapse or expand the selected MindMap branch (`Space`).
    TpToggleCollapse,
    /// Collapse all branch nodes on the Test Points canvas (`C`).
    TpCollapseAll,
    /// Expand all branch nodes on the Test Points canvas (`E`).
    TpExpandAll,
    /// Scaffold or link a `.feature` scenario for the selected test point (`g`).
    TpGenerateFeature,
    /// Reverse-extract unlinked Scenarios from `.feature` files into Test Points (`S`).
    TpSyncFromFeatures,
    /// Execute linked scenarios for the selected test point/branch (`r`).
    TpRunTestPoint,
    /// Toggle fullscreen 2D MindMap canvas vs 72/28 Inspector split (`z`).
    TpToggleFullscreen,
    /// Center the 2D Test Points (or linked) MindMap canvas in the viewport.
    TpCenterCanvas,
    /// Select an FE requirement sidebar row by index.
    TpSelectFe(usize),
    /// Start typing into the FE requirement search box (`/`).
    TpFeSearchStart,
    /// Keep the FE search query and leave input mode (`Enter` / `✓`).
    TpFeSearchConfirm,
    /// Clear the FE search query (`Esc` / `✗`).
    TpFeSearchClear,
    /// Confirm a pending model/session deletion.
    DeleteConfirm,
    /// Cancel a pending model/session deletion.
    DeleteCancel,
    // Global
    Save,
    Quit,
    /// Open the quit confirmation without acting on it (Esc on an idle chat).
    RequestQuit,
    SelectTab(MainTab),
    ActivateStepInput,
    /// Cancel only the pending pane-navigation chord, preserving pane state.
    CancelPaneNavigation,
    ClearInputState,
    // Command line
    /// Open the single-line `:` prompt from a Normal/Browse surface.
    CommandLineOpen,
    /// Append one printable character at the command-line cursor.
    CommandLineInsert(char),
    CommandLineBackspace,
    /// Run the buffered command.
    CommandLineConfirm,
    /// Close the prompt without running it.
    CommandLineCancel,
    // Explore navigation
    FocusNextColumn,
    FocusPrevColumn,
    /// Move to the nearest visible pane below the current pane.
    FocusPaneDown,
    /// Move to the nearest visible pane above the current pane.
    FocusPaneUp,
    ExploreRight,
    /// Move focus one visual column left; from Run Details this returns to Steps.
    ExploreLeft,
    RunScenario,
    StopRun,
    RerunFailed,
    AiSuggest,
    EnterEdit,
    ToggleFeatureSource,
    /// Focus the Run Details pane without running anything.
    FocusRunDetails,
    /// Collapse or expand the Explore Run Details pane.
    ExploreToggleDetails,
    /// Perform the primary action of the selected Run Details item.
    ExploreDetailEnter,
    /// Expand or collapse the selected Run Details item.
    ExploreDetailToggle,
    /// Toggle one numbered HTTP section.
    ExploreDetailSection(u8),
    /// Scroll Run Details content up without changing the selected step.
    ExploreDetailScrollUp,
    /// Scroll Run Details content down without changing the selected step.
    ExploreDetailScrollDown,
    /// Show the previous (older) run for the selected scenario.
    ExploreRunOlder,
    /// Show the next (newer) run for the selected scenario.
    ExploreRunNewer,
    /// Open or close the run-history selector.
    ExploreRunMenu,
    /// Open the selected Run Details artifact or URL outside Teshi.
    ExploreOpenExternal,
    /// Copy the selected Run Details path or URL.
    ExploreCopyPath,
    /// Copy a masked HTTP request as a POSIX curl command.
    ExploreCopyCurl,
    /// Copy a complete structured failure/run report for the selected scenario (`C`).
    ExploreCopyFailureReport,
    /// Cycle Explore status filter (`All` → `Failed` → `Unrun`) with `f`.
    ExploreCycleStatusFilter,
    /// Expand or hide redacted HTTP fields in Explore run details.
    ToggleInspectorPlaintext,
    // Step keyword picker overlay
    StepKeywordPickerUp,
    StepKeywordPickerDown,
    StepKeywordPickerConfirm,
    StepKeywordPickerCancel,
    ExternalChangeReload,
    ExternalChangeKeepLocal,
    /// Accept a pending agent-originated text change.
    AgentChangeAccept,
    /// Reject a pending agent-originated text change.
    AgentChangeReject,
    /// View the diff for the pending agent change (Explore tab).
    AgentChangeDiff,
    /// Toggle the Change Summary overlay (MindMap tab).
    ToggleChangeSummary,
    /// Navigate up in the Change Summary list.
    ChangeSummaryUp,
    /// Navigate down in the Change Summary list.
    ChangeSummaryDown,
    /// Jump to the selected Change Summary node in the MindMap tree.
    ChangeSummaryJump,
    // AI tab input
    AiSendChar(char),
    /// Select the whole composer draft (Ctrl+A).
    AiSelectAll,
    /// Undo the last composer edit (Ctrl+Z).
    AiUndo,
    /// Redo the last undone composer edit (Ctrl+Y / Ctrl+Shift+Z).
    AiRedo,
    /// Cut the composer selection (Ctrl+X).
    AiCut,
    /// Extend the composer selection left (Shift+Left).
    AiSelectLeft,
    /// Extend the composer selection right (Shift+Right).
    AiSelectRight,
    /// Extend the composer selection up one display row (Shift+Up).
    AiSelectUp,
    /// Extend the composer selection down one display row (Shift+Down).
    AiSelectDown,
    /// Extend the composer selection to the line start (Shift+Home).
    AiSelectHome,
    /// Extend the composer selection to the line end (Shift+End).
    AiSelectEnd,
    /// Move the composer caret to the previous word (Ctrl+Left).
    AiCursorWordLeft,
    /// Move the composer caret to the next word (Ctrl+Right).
    AiCursorWordRight,
    /// Extend the composer selection to the previous word (Ctrl+Shift+Left).
    AiSelectWordLeft,
    /// Extend the composer selection to the next word (Ctrl+Shift+Right).
    AiSelectWordRight,
    /// Delete the word before the composer caret (Ctrl+Backspace / Ctrl+W).
    AiBackspaceWord,
    /// Delete the word after the composer caret (Ctrl+Delete).
    AiDeleteWord,
    /// Delete from the composer caret to the line start (Ctrl+U).
    AiDeleteToLineStart,
    /// Open Ctrl+R prompt-history search (defaults to current conversation).
    AiHistorySearchOpen,
    /// Move the history-search highlight up.
    AiHistorySearchPrev,
    /// Move the history-search highlight down.
    AiHistorySearchNext,
    /// Apply the highlighted history entry to the composer.
    AiHistorySearchSelect,
    /// Apply a specific match row (by filtered index) to the composer.
    AiHistorySearchPick(usize),
    /// Toggle Ctrl+R search scope between current session and all project chats.
    AiHistorySearchToggleScope,
    /// Close history search and restore the interrupted draft.
    AiHistorySearchDismiss,
    /// Insert a character into the history-search query.
    AiHistorySearchInsert(char),
    /// Delete the last character of the history-search query.
    AiHistorySearchBackspace,
    /// Open the fullscreen draft editor (Ctrl+O).
    AiComposerEditorOpen,
    /// Apply the fullscreen editor draft back to the composer.
    AiComposerEditorApply,
    /// Discard the fullscreen editor and keep the live composer unchanged.
    AiComposerEditorDismiss,
    AiSendMessage,
    /// Interrupt any active turn and immediately send the composer message (or front queued prompt).
    AiSendImmediately,
    /// Interrupt any active turn and immediately send the queued follow-up at this zero-based index.
    AiSendQueuedAt(usize),
    /// Withdraw the queued follow-up at this zero-based index back into the composer for editing.
    AiEditQueuedAt(usize),
    /// Continue an interrupted ACP task in the current session.
    AiContinueTask,
    AiBackspace,
    /// Scroll chat history up (Alt+Up).
    AiScrollUp,
    /// Scroll chat history down (Alt+Down).
    AiScrollDown,
    /// Scroll chat content left (Alt+Left).
    AiScrollLeft,
    /// Scroll chat content right (Alt+Right).
    AiScrollRight,
    /// Blur the AI input (Esc while focused, or Enter on empty input).
    AiBlurInput,
    /// Focus the AI input (Enter while blurred).
    AiFocusInput,
    AiDelete,
    AiCursorLeft,
    AiCursorRight,
    /// Move to the previous logical input line.
    AiCursorUp,
    /// Move to the next logical input line.
    AiCursorDown,
    AiCursorHome,
    AiCursorEnd,
    /// Jump to top of chat history (Ctrl+Home).
    AiScrollTop,
    /// Jump to bottom of chat history (Ctrl+End).
    AiScrollBottom,
    /// Scroll half a viewport up (Ctrl+U).
    AiHalfPageUp,
    /// Scroll half a viewport down (Ctrl+D).
    AiHalfPageDown,
    /// Scroll a full viewport up (PageUp).
    AiPageUp,
    /// Scroll a full viewport down (PageDown).
    AiPageDown,
    /// Collapse or expand the AI tab conversation sidebar (Ctrl+G / Chats chip).
    AiToggleSidebar,
    /// Collapse or expand the left pane of the active main tab (`Ctrl+G`).
    ToggleLeftPane,
    /// Insert pasted text into the AI input buffer in one shot.
    AiPaste(String),
    /// Insert a literal newline into the AI input (Shift+Enter).
    AiNewline,
    /// Paste clipboard content into the AI input (Ctrl+V or Alt+V); clipboard
    /// images are attached as `@path` mentions.
    AiClipboardPaste,
    /// Remove the n-th image attachment from the AI input.
    AiRemoveAttachment(usize),
    /// Copy the current conversation's local session ID to the clipboard.
    AiCopySessionId,
    /// Open an image from the chat, the composer, or a requirement in the
    /// full-screen viewer.
    OpenImageViewer(std::path::PathBuf),
    /// Open the folded paste behind the n-th `[Pasted text #n ...]` label in
    /// the AI input for viewing and editing.
    OpenPastedText(usize),
    /// Close the full-screen image viewer.
    ImageViewerClose,
    /// Open the hosted Web UI to review the current replay in a browser.
    OpenReplayWebUi,
    /// Cancel the current AI request / tool-call loop.
    AiCancel,
    /// Esc while a turn runs: ask before interrupting (or withdraw a queued
    /// follow-up), mirroring the host agent's own interrupt confirmation.
    AiInterruptRequest,
    /// Confirm the interrupt prompt.
    AiInterruptConfirm,
    /// Dismiss the interrupt prompt and keep the turn running.
    AiInterruptDismiss,
    /// Cycle focus forward across AI chat transcript -> composer input -> composer button.
    AiFocusCycleNext,
    /// Cycle focus backward across AI chat transcript <- composer input <- composer button.
    AiFocusCyclePrev,
    /// Activate the focused AI composer button (Send / Queue / Stop).
    AiComposerButtonActivate,
    // ── Agent lifecycle ──────────────────────────────
    AgentNew,
    /// Start a conversation in a specific sidebar workspace group.
    AgentNewAnchored(NewChatAnchor),
    /// Collapse or expand one workspace group in the chat sidebar.
    AiSidebarToggleGroup {
        /// Shelf that owns the group header (Active / Working / Settled).
        section: AiSidebarSection,
        /// Stable [`crate::workspace_panel::SidebarGroup::key`].
        key: String,
    },
    /// Reveal up to three more conversations hidden behind one workspace
    /// group's `还有 N 条` overflow row in the chat sidebar.
    AiSidebarRevealGroupMore {
        /// Shelf that owns the overflow row.
        section: AiSidebarSection,
        /// Stable [`crate::workspace_panel::SidebarGroup::key`].
        key: String,
    },
    /// Hide up to three conversations revealed past one workspace group's
    /// default cap via its `收起` overflow row in the chat sidebar.
    AiSidebarCollapseGroupMore {
        /// Shelf that owns the overflow row.
        section: AiSidebarSection,
        /// Stable [`crate::workspace_panel::SidebarGroup::key`].
        key: String,
    },
    /// Move the focused AI sidebar cursor to the previous same-level sibling (wraps).
    AiSidebarPrev,
    /// Move the focused AI sidebar cursor to the next same-level sibling (wraps).
    AiSidebarNext,
    /// Collapse the focused workspace or climb to the parent row (`h`/Left).
    AiSidebarCollapse,
    /// Open a workspace, enter the first child of an open header, or focus the chat from a card (`l`/Right).
    AiSidebarExpand,
    /// Toggle collapse/expand on the focused shelf, workspace group, or `+N more` row (`Space`).
    AiSidebarToggleFocus,
    /// Activate the focused sidebar row (toggle group/`+N more`, or focus composer on a card).
    AiSidebarActivate,
    AgentClose,
    AgentToggleSettle,
    AgentNext,
    AgentPrev,
    /// Jump to the next conversation that needs attention: unread completions
    /// (`✓ Done`) first, then approvals, unsent drafts, and running sessions.
    AgentNextCompleted,
    /// Select the visible conversation at this index without creating a turn.
    AgentSelect(usize),
    /// Focus the AI sidebar global session search bar.
    AiSidebarStartSearch,
    /// Clear the AI sidebar search query and return to workspace shelves.
    AiSidebarClearSearch,
    /// Collapse or expand the Working shelf in the AI sidebar.
    AiSidebarToggleWorking,
    /// Collapse or expand the Settled shelf in the AI sidebar.
    AiSidebarToggleSettled,
    // ── Slash command suggestion popup ───────────────
    AiSlashPrev,
    AiSlashNext,
    AiSlashSelect,
    AiSlashDismiss,
    /// Highlight a visible slash suggestion without executing it.
    AiSlashChoose(usize),
    // ── `@` mention context popup ────────────────────
    AiMentionPrev,
    AiMentionNext,
    AiMentionSelect,
    AiMentionDismiss,
    /// Click a visible `@` mention row to mount or drill into it.
    AiMentionChoose(usize),
    // ── ACP agent permission prompt ───────────────────
    /// Move the ACP permission prompt selection up.
    AcpPermissionUp,
    /// Move the ACP permission prompt selection down.
    AcpPermissionDown,
    /// Allow the highlighted ACP permission option.
    AcpPermissionConfirm,
    /// Persist an allow for this workspace or folder, then send it.
    AcpPermissionRemember,
    /// Reject the ACP permission request.
    AcpPermissionReject,
    /// Highlight a permission choice without approving the pending request.
    AcpPermissionChoose(usize),
    /// Attach the selected MindMap step context to an editable AI composer draft.
    MindMapSendToAi,
    /// Open the active MindMap step's scenario in Explore.
    MindMapOpenInExplore,
    /// Toggle the AI preview panel visibility (global `Ctrl+\`).
    ToggleMindMapAiPanel,
    /// Move keyboard focus from tree to the AI preview panel.
    MindMapFocusAiPanel,
    // Auth panel
    /// Close the auth management overlay.
    AuthPanelClose,
    // Model profile panel
    /// Open the model profile management overlay.
    ModelPanelOpen,
    /// Open the Agent selector for this conversation.
    AgentPanelOpen,
    /// Open Teshi's app Settings overlay.
    SettingsPanelOpen,
    /// Focus a pane by index from the narrow-screen single-pane switcher bar.
    SelectMobilePane(usize),
    /// Open the narrow-screen overflow action sheet for a per-frame group index.
    OverflowMenuOpen(usize),
    /// Activate an entry inside the open overflow action sheet.
    OverflowMenuSelect(usize),
    /// Close the narrow-screen overflow action sheet.
    OverflowMenuClose,
    /// Close the model profile management overlay.
    ModelPanelClose,
    /// Activate the currently selected profile.
    ModelPanelActivate,
    /// Navigate up in the profile list.
    ModelPanelUp,
    /// Navigate down in the profile list.
    ModelPanelDown,
    /// Switch to "Add model" form mode.
    ModelPanelAdd,
    /// Edit the currently selected profile.
    ModelPanelEdit,
    /// Delete the currently selected profile.
    ModelPanelDelete,
    /// Focus the next form field (Tab).
    ModelPanelFormNext,
    /// Focus the previous form field (Shift+Tab).
    ModelPanelFormPrev,
    /// Insert a character into the currently focused form field.
    ModelPanelFormInsert(char),
    /// Delete the character before the cursor in the focused form field.
    ModelPanelFormBackspace,
    /// Move the model form cursor or edit at it without consuming text keys.
    ModelPanelFormCursor(KeyCode),
    /// Submit the form and create the profile.
    ModelPanelFormSubmit,
    /// Cancel the form and return to the list.
    ModelPanelFormCancel,
    // Tree navigation (stages 1 & 2)
    TreeUp,
    TreeDown,
    TreeExpand,
    TreeCollapse,
    TreeToggle,
    /// Reserved for tests and future bindings; the MindMap tree is display-only (no Enter preview).
    #[allow(dead_code)]
    TreeOpen,
    TreeHome,
    TreeEnd,
    /// Cycle the stage-2 preview to the previous source location for a shared step path (left bracket).
    TreeLocationPrev,
    /// Cycle the stage-2 preview to the next source location for a shared step path (right bracket).
    TreeLocationNext,
    /// Navigate to the previous sibling node in the MindMap tree (Shift+Up).
    TreeSiblingPrev,
    /// Navigate to the next sibling node in the MindMap tree (Shift+Down).
    TreeSiblingNext,
    // Chat/editor selection actions
    /// Copy the current mouse-drag selection to the system clipboard and clear it.
    CopySelection,
    /// Clear the mouse-drag selection without copying.
    #[allow(dead_code)]
    ClearSelection,
    // ── Session browser panel actions ─────────────────
    /// Open the session browser panel (triggered via `/sessions` slash command).
    SessionPanelOpen,
    SessionPanelClose,
    SessionPanelUp,
    SessionPanelDown,
    SessionPanelActivate,
    SessionPanelDelete,
    // ── Scenario location dropdown ──────────────
    /// Open/close the scenario location dropdown in the MindMap preview panel.
    ToggleScenarioDropdown,
    /// Select the highlighted item in the scenario dropdown.
    ScenarioDropdownSelect,
    /// Move selection up in the scenario dropdown.
    ScenarioDropdownUp,
    /// Move selection down in the scenario dropdown.
    ScenarioDropdownDown,
    /// Close the scenario dropdown without selecting.
    ScenarioDropdownClose,
    // ── Approval mode panel actions ───────────
    /// Navigate up in the approval mode selection panel.
    ApprovalPanelUp,
    /// Navigate down in the approval mode selection panel.
    ApprovalPanelDown,
    /// Confirm the selected approval mode.
    ApprovalPanelSelect,
    // ── Agent profile panel actions ───────────
    /// Navigate up in the agent profile selection panel.
    AgentPanelUp,
    /// Navigate down in the agent profile selection panel.
    AgentPanelDown,
    /// Confirm the selected agent profile.
    AgentPanelSelect,
    /// Close the agent profile selection panel.
    AgentPanelClose,
    /// Switch to "Add agent" form mode.
    AgentPanelAdd,
    /// Edit the currently selected agent profile.
    AgentPanelEdit,
    /// Delete the currently selected agent profile.
    AgentPanelDelete,
    /// Focus quick search in the ACP/Registry panel.
    AgentPanelSearchStart,
    /// Append a character to the ACP/Registry panel search query.
    AgentPanelSearchChar(char),
    /// Remove the last character from the ACP/Registry panel search query.
    AgentPanelSearchBackspace,
    /// Clear and exit quick search in the ACP/Registry panel.
    AgentPanelSearchClear,
    /// Focus the next form field (Tab).
    AgentPanelFormNext,
    /// Focus the previous form field (Shift+Tab).
    AgentPanelFormPrev,
    /// Switch to the previous config tab (Left).
    AgentPanelFormTabPrev,
    /// Switch to the next config tab (Right).
    AgentPanelFormTabNext,
    /// Insert a character into the currently focused form field.
    AgentPanelFormInsert(char),
    /// Delete the character before the cursor in the focused form field.
    AgentPanelFormBackspace,
    /// Submit the form and create the profile.
    AgentPanelFormSubmit,
    /// Cancel the form and return to the list.
    AgentPanelFormCancel,
    // ── App Settings overlay actions ─────────────────────
    /// Toggle the highlighted app-setting row (Enter/Space).
    SettingsPanelToggle,
    /// Pointer click on settings row `usize` (sets selection, then activates).
    SettingsPanelActivate(usize),
    /// Close the app Settings overlay (the bottom-right Close control).
    SettingsPanelClose,
    // ── User Guide / Help overlay actions ────────────────
    /// Open the modal User Guide (`?` / `F1` / `:help` / `/help`).
    HelpPanelOpen,
    /// Close the modal User Guide (`Esc` / `q` / Close control).
    HelpPanelClose,
    /// Select a topic by index in the User Guide left tree.
    HelpSelectTopic(usize),
    /// Cycle the User Guide document body language (`Space` or header pill).
    HelpCycleLanguage,
    // ── Unified Vim navigation & Ex command line ─────────
    /// Scroll or move up by half a page (`Ctrl+U`) across tabs.
    HalfPageUp,
    /// Scroll or move down by half a page (`Ctrl+D`) across tabs.
    HalfPageDown,
    /// Switch to the next top-level tab (`gt`).
    NextTab,
    /// Switch to the previous top-level tab (`gT`).
    PrevTab,
    /// Autocomplete the active `:` Ex command prefix (`Tab`).
    CommandLineAutocomplete,
    /// Recall the previous command in `:` history (`Up`).
    CommandLineHistoryPrev,
    /// Recall the next command in `:` history (`Down`).
    CommandLineHistoryNext,
    /// Open the global fuzzy Command Palette (`F2` / `Alt+P`).
    CommandPaletteOpen,
    /// Close the global fuzzy Command Palette.
    CommandPaletteClose,
    /// Execute a filtered Command Palette item by visible index.
    CommandPaletteExecute(usize),
}

impl Action {
    /// Resolve a key event to an action in the given context.
    ///
    /// Uppercase navigation letters `H`/`J`/`K`/`L` that no binding claims
    /// fall back to their lowercase command: Caps Lock or a stray Shift would
    /// otherwise turn a Vim navigation keypress into a silent no-op. Uppercase
    /// keys with an independent binding in the context (`G`, `O`, `I`, `P`,
    /// `V`, `S`, sibling `J`/`K` in trees, the run-history `H`, …) resolve
    /// first and never reach the fallback, and text-input contexts bind every
    /// printable character to an insert action, so typed uppercase letters
    /// stay text.
    pub fn from_key_event(event: KeyEvent, context: KeyContext) -> Option<Self> {
        let action = Self::from_key_event_exact(event, context);
        if action.is_some() {
            return action;
        }
        if let KeyCode::Char(ch @ ('H' | 'J' | 'K' | 'L')) = event.code
            && (event.modifiers.is_empty() || event.modifiers == KeyModifiers::SHIFT)
        {
            return Self::from_key_event_exact(
                KeyEvent {
                    code: KeyCode::Char(ch.to_ascii_lowercase()),
                    modifiers: KeyModifiers::NONE,
                    kind: event.kind,
                    state: event.state,
                },
                context,
            );
        }
        action
    }

    fn is_ctrl_g(event: KeyEvent) -> bool {
        matches!(
            (event.code, event.modifiers),
            (KeyCode::Char('g'), KeyModifiers::CONTROL) | (KeyCode::Char('\u{7}'), _)
        )
    }

    fn given_keyword_owns_ctrl_g(context: &KeyContext) -> bool {
        context.step_input_active
            || (context.active_tab == MainTab::Explore && context.explore_edit_mode)
            || (context.active_tab == MainTab::MindMap
                && context.view_stage == ViewStage::EditorAndPanel)
    }

    fn from_key_event_exact(event: KeyEvent, context: KeyContext) -> Option<Self> {
        // Ctrl+Q is the only control-chord exit and it wins over every mode so
        // the user can always leave. `:q` is the chord-free route that survives
        // hosts which swallow Ctrl+Q. A bare `q` is ordinary input in insert
        // modes. Ctrl+C copies when a selection exists; otherwise it follows
        // the Escape binding so tablets without a reliable Esc can cancel.
        if event.code == KeyCode::Char('q') && event.modifiers == KeyModifiers::CONTROL {
            return Some(Self::Quit);
        }
        if context.delete_confirmation_active {
            return match event.code {
                KeyCode::Enter | KeyCode::Char('y' | 'Y') => Some(Self::DeleteConfirm),
                KeyCode::Esc | KeyCode::Char('n' | 'N') => Some(Self::DeleteCancel),
                _ => None,
            };
        }
        let modal_list = context.agent_profile_panel_active
            || context.approval_panel_active
            || context.acp_permission_pending
            || context.session_panel_active
            || (context.model_panel_active && !context.model_panel_adding)
            || context.change_summary_visible
            || context.scenario_dropdown_open
            || context.requirements_list_overlay
            || context.step_keyword_picker_active;
        if modal_list
            && !context.external_change_prompt_active
            && !context.agent_change_prompt_active
            && !context.quit_pending_confirm
            && !context.ai_interrupt_confirm
            && !context.project_switch_active
        {
            let action = match (event.code, event.modifiers) {
                (KeyCode::Home, _) => Some(Self::NavigateFirst),
                (KeyCode::End, _)
                | (KeyCode::Char('G'), KeyModifiers::NONE | KeyModifiers::SHIFT) => {
                    Some(Self::NavigateLast)
                }
                (KeyCode::Char('g'), KeyModifiers::NONE) if context.pending_char == Some('g') => {
                    Some(Self::NavigateFirst)
                }
                (KeyCode::Char('g'), KeyModifiers::NONE) => Some(Self::PendingChar('g')),
                (KeyCode::PageUp, _) | (KeyCode::Char('b'), KeyModifiers::CONTROL) => {
                    Some(Self::PageUp)
                }
                (KeyCode::PageDown, _) | (KeyCode::Char('f'), KeyModifiers::CONTROL) => {
                    Some(Self::PageDown)
                }
                _ => None,
            };
            if action.is_some() {
                return action;
            }
        }
        if context.project_switch_active && !context.quit_pending_confirm {
            return match (event.code, event.modifiers) {
                (KeyCode::Esc, _) => Some(Self::ClearInputState),
                (KeyCode::Enter, _) => Some(Self::OverlayConfirm),
                (KeyCode::Up, _) | (KeyCode::Char('k'), KeyModifiers::NONE) => {
                    Some(Self::OverlayMoveUp)
                }
                (KeyCode::Down, _) | (KeyCode::Char('j'), KeyModifiers::NONE) => {
                    Some(Self::OverlayMoveDown)
                }
                (KeyCode::Backspace, _) => Some(Self::OverlayBackspace),
                (KeyCode::Char(ch), modifiers)
                    if !ch.is_control()
                        && (modifiers.is_empty() || modifiers == KeyModifiers::SHIFT) =>
                {
                    Some(Self::OverlayInsert(ch))
                }
                _ => None,
            };
        }
        if context.history_search_active {
            return match (event.code, event.modifiers) {
                (KeyCode::Esc, _) => Some(Self::AiHistorySearchDismiss),
                (KeyCode::Enter, _) => Some(Self::AiHistorySearchSelect),
                (KeyCode::Up, _) | (KeyCode::Char('p'), KeyModifiers::CONTROL) => {
                    Some(Self::AiHistorySearchPrev)
                }
                (KeyCode::Down, _) | (KeyCode::Char('n'), KeyModifiers::CONTROL) => {
                    Some(Self::AiHistorySearchNext)
                }
                (KeyCode::Char('r'), KeyModifiers::CONTROL) => Some(Self::AiHistorySearchNext),
                (KeyCode::Tab, _) | (KeyCode::BackTab, _) => Some(Self::AiHistorySearchToggleScope),
                (KeyCode::Backspace, _) => Some(Self::AiHistorySearchBackspace),
                (KeyCode::Char(ch), modifiers)
                    if !ch.is_control()
                        && (modifiers.is_empty() || modifiers == KeyModifiers::SHIFT) =>
                {
                    Some(Self::AiHistorySearchInsert(ch))
                }
                _ => None,
            };
        }
        if context.composer_editor_active {
            return match (event.code, event.modifiers) {
                (KeyCode::Esc, _) => Some(Self::AiComposerEditorDismiss),
                (KeyCode::Char('s'), KeyModifiers::CONTROL)
                | (KeyCode::Enter, KeyModifiers::CONTROL) => Some(Self::AiComposerEditorApply),
                (KeyCode::Enter, KeyModifiers::SHIFT)
                | (KeyCode::Char('j'), KeyModifiers::CONTROL)
                | (KeyCode::Enter, _) => Some(Self::AiNewline),
                (KeyCode::Char('a'), KeyModifiers::CONTROL) | (KeyCode::Char('\u{1}'), _) => {
                    Some(Self::AiSelectAll)
                }
                (KeyCode::Char('z'), KeyModifiers::CONTROL) | (KeyCode::Char('\u{1a}'), _) => {
                    Some(Self::AiUndo)
                }
                (KeyCode::Char('y'), KeyModifiers::CONTROL) => Some(Self::AiRedo),
                (KeyCode::Char('z' | 'Z'), modifiers)
                    if modifiers.contains(KeyModifiers::CONTROL | KeyModifiers::SHIFT) =>
                {
                    Some(Self::AiRedo)
                }
                (KeyCode::Char('x'), KeyModifiers::CONTROL) | (KeyCode::Char('\u{18}'), _) => {
                    Some(Self::AiCut)
                }
                (KeyCode::Char('v'), KeyModifiers::CONTROL)
                | (KeyCode::Char('\u{16}'), _)
                | (KeyCode::Insert, KeyModifiers::SHIFT) => Some(Self::AiClipboardPaste),
                (KeyCode::Char('v' | 'V'), modifiers)
                    if modifiers.contains(KeyModifiers::CONTROL | KeyModifiers::SHIFT) =>
                {
                    Some(Self::AiClipboardPaste)
                }
                (KeyCode::Char('w'), KeyModifiers::CONTROL)
                | (KeyCode::Char('\u{17}'), _)
                | (KeyCode::Backspace, KeyModifiers::CONTROL)
                | (KeyCode::Backspace, KeyModifiers::ALT) => Some(Self::AiBackspaceWord),
                (KeyCode::Delete, KeyModifiers::CONTROL) | (KeyCode::Delete, KeyModifiers::ALT) => {
                    Some(Self::AiDeleteWord)
                }
                (KeyCode::Char('u'), KeyModifiers::CONTROL) | (KeyCode::Char('\u{15}'), _) => {
                    Some(Self::AiDeleteToLineStart)
                }
                (KeyCode::Backspace, _) => Some(Self::AiBackspace),
                (KeyCode::Delete, _) => Some(Self::AiDelete),
                (KeyCode::Left, modifiers)
                    if modifiers.contains(KeyModifiers::SHIFT)
                        && (modifiers.contains(KeyModifiers::CONTROL)
                            || modifiers.contains(KeyModifiers::ALT)) =>
                {
                    Some(Self::AiSelectWordLeft)
                }
                (KeyCode::Right, modifiers)
                    if modifiers.contains(KeyModifiers::SHIFT)
                        && (modifiers.contains(KeyModifiers::CONTROL)
                            || modifiers.contains(KeyModifiers::ALT)) =>
                {
                    Some(Self::AiSelectWordRight)
                }
                (KeyCode::Left, modifiers)
                    if modifiers.contains(KeyModifiers::CONTROL)
                        || modifiers.contains(KeyModifiers::ALT) =>
                {
                    Some(Self::AiCursorWordLeft)
                }
                (KeyCode::Right, modifiers)
                    if modifiers.contains(KeyModifiers::CONTROL)
                        || modifiers.contains(KeyModifiers::ALT) =>
                {
                    Some(Self::AiCursorWordRight)
                }
                (KeyCode::Left, modifiers) if modifiers.contains(KeyModifiers::SHIFT) => {
                    Some(Self::AiSelectLeft)
                }
                (KeyCode::Right, modifiers) if modifiers.contains(KeyModifiers::SHIFT) => {
                    Some(Self::AiSelectRight)
                }
                (KeyCode::Up, modifiers) if modifiers.contains(KeyModifiers::SHIFT) => {
                    Some(Self::AiSelectUp)
                }
                (KeyCode::Down, modifiers) if modifiers.contains(KeyModifiers::SHIFT) => {
                    Some(Self::AiSelectDown)
                }
                (KeyCode::Left, _) => Some(Self::AiCursorLeft),
                (KeyCode::Right, _) => Some(Self::AiCursorRight),
                (KeyCode::Up, _) => Some(Self::AiCursorUp),
                (KeyCode::Down, _) => Some(Self::AiCursorDown),
                (KeyCode::Home, modifiers) if modifiers.contains(KeyModifiers::SHIFT) => {
                    Some(Self::AiSelectHome)
                }
                (KeyCode::End, modifiers) if modifiers.contains(KeyModifiers::SHIFT) => {
                    Some(Self::AiSelectEnd)
                }
                (KeyCode::Home, _) => Some(Self::AiCursorHome),
                (KeyCode::End, _) => Some(Self::AiCursorEnd),
                (KeyCode::Char('o'), KeyModifiers::CONTROL) => Some(Self::AiComposerEditorDismiss),
                (KeyCode::Char(ch), modifiers)
                    if !ch.is_control()
                        && (modifiers.is_empty() || modifiers == KeyModifiers::SHIFT) =>
                {
                    Some(Self::AiSendChar(ch))
                }
                _ => None,
            };
        }
        if let Some(pending_char) = context.pending_char.filter(|_| !modal_context(context)) {
            if pending_char == 'w' && pane_navigation_allowed(context) {
                // Some terminal/input paths retain CONTROL (or add SHIFT for
                // an uppercase character) on the second key of the chord.
                // Treat h/H and l/L equivalently so Ctrl-W h/l works across
                // the native and VT input paths.
                let has_only_supported_modifiers = event.modifiers.is_empty()
                    || event.modifiers == KeyModifiers::SHIFT
                    || event.modifiers == KeyModifiers::CONTROL
                    || event.modifiers == (KeyModifiers::CONTROL | KeyModifiers::SHIFT);
                if has_only_supported_modifiers {
                    return match event.code {
                        KeyCode::Char('h') | KeyCode::Char('H') | KeyCode::Left => {
                            Some(Self::FocusPrevColumn)
                        }
                        KeyCode::Char('l') | KeyCode::Char('L') | KeyCode::Right => {
                            Some(Self::FocusNextColumn)
                        }
                        KeyCode::Char('j') | KeyCode::Char('J') | KeyCode::Down => {
                            Some(Self::FocusPaneDown)
                        }
                        KeyCode::Char('k') | KeyCode::Char('K') | KeyCode::Up => {
                            Some(Self::FocusPaneUp)
                        }
                        KeyCode::Esc => Some(Self::CancelPaneNavigation),
                        _ => Some(Self::CancelPaneNavigation),
                    };
                }
                return Some(Self::CancelPaneNavigation);
            }
            if pending_char == 'g' {
                match (event.code, event.modifiers) {
                    (KeyCode::Char('t'), KeyModifiers::NONE) => return Some(Self::NextTab),
                    (KeyCode::Char('T'), KeyModifiers::NONE | KeyModifiers::SHIFT) => {
                        return Some(Self::PrevTab);
                    }
                    _ => {}
                }
            }
            if context.active_tab == MainTab::Requirements
                && context.requirements_focus == RequirementsFocus::Editor
                && matches!(
                    context.requirements_editor_mode,
                    RequirementsEditorMode::Browse
                        | RequirementsEditorMode::VisualChar
                        | RequirementsEditorMode::VisualLine
                )
            {
                match (pending_char, event.code, event.modifiers) {
                    ('d', KeyCode::Char('d'), KeyModifiers::NONE) => {
                        return Some(
                            if context.requirements_editor_mode == RequirementsEditorMode::Browse {
                                Self::ReqVimDeleteLine
                            } else {
                                Self::ReqVimVisualDelete
                            },
                        );
                    }
                    ('y', KeyCode::Char('y'), KeyModifiers::NONE) => {
                        return Some(
                            if context.requirements_editor_mode == RequirementsEditorMode::Browse {
                                Self::ReqVimYankLine
                            } else {
                                Self::ReqVimVisualYank
                            },
                        );
                    }
                    ('g', KeyCode::Char('g'), KeyModifiers::NONE) => {
                        return Some(Self::ReqVimGoTop);
                    }
                    _ => {}
                }
            }
            if (context.active_tab == MainTab::Explore && context.explore_edit_mode)
                || (context.active_tab == MainTab::MindMap
                    && context.view_stage == ViewStage::EditorAndPanel
                    && context.mindmap_focus == MindMapFocus::Main)
            {
                match (pending_char, event.code, event.modifiers) {
                    ('d', KeyCode::Char('d'), KeyModifiers::NONE) if !context.step_input_active => {
                        return Some(Self::DeleteNode);
                    }
                    ('y', KeyCode::Char('y'), KeyModifiers::NONE) if !context.step_input_active => {
                        return Some(Self::CopyStep);
                    }
                    _ => {}
                }
            }
        }

        if event.code == KeyCode::F(6) && !context.external_change_prompt_active {
            return Some(Self::RefreshFeatures);
        }
        if context.active_tab == MainTab::Explore && event.modifiers == KeyModifiers::SHIFT {
            match event.code {
                KeyCode::Left => return Some(Self::ExplorePan(-4)),
                KeyCode::Right => return Some(Self::ExplorePan(4)),
                _ => {}
            }
        }
        // Ctrl+C copies when a selection exists. Otherwise rewrite it as Esc so
        // every Esc-aware cancel/close path stays reachable on keyboards that
        // lack a reliable Escape key. Immediate Quit remains Ctrl+Q / `:q` only.
        if event.code == KeyCode::Char('c') && event.modifiers == KeyModifiers::CONTROL {
            if context.has_copyable_selection {
                return Some(Self::CopySelection);
            }
            return Self::from_key_event(
                KeyEvent {
                    code: KeyCode::Esc,
                    modifiers: KeyModifiers::NONE,
                    kind: event.kind,
                    state: event.state,
                },
                context,
            );
        }

        if context.external_change_prompt_active {
            return match (event.code, event.modifiers) {
                (KeyCode::Enter, _) | (KeyCode::Char('r'), KeyModifiers::NONE) => {
                    Some(Self::ExternalChangeReload)
                }
                (KeyCode::Esc, _)
                | (KeyCode::Char('k'), KeyModifiers::NONE)
                | (KeyCode::Char('K'), KeyModifiers::SHIFT) => Some(Self::ExternalChangeKeepLocal),
                _ => None,
            };
        }

        // Agent change confirmation prompt intercepts Y / N / D / S / Esc.
        // Esc while input is focused blurs first; a second Esc rejects.
        if context.agent_change_prompt_active {
            return match (event.code, event.modifiers) {
                (KeyCode::Char('y'), KeyModifiers::NONE)
                | (KeyCode::Char('Y'), KeyModifiers::SHIFT) => Some(Self::AgentChangeAccept),
                (KeyCode::Char('n'), KeyModifiers::NONE)
                | (KeyCode::Char('N'), KeyModifiers::SHIFT) => Some(Self::AgentChangeReject),
                (KeyCode::Esc, _) if context.ai_input_focused => Some(Self::AiBlurInput),
                (KeyCode::Esc, _) => Some(Self::AgentChangeReject),
                (KeyCode::Char('d'), KeyModifiers::NONE)
                | (KeyCode::Char('D'), KeyModifiers::SHIFT) => Some(Self::AgentChangeDiff),
                (KeyCode::Char('s'), KeyModifiers::NONE)
                | (KeyCode::Char('S'), KeyModifiers::SHIFT) => Some(Self::ToggleChangeSummary),
                _ => None,
            };
        }

        // ACP permission prompt intercepts list navigation and the decision.
        // Mirrors Zed's agent permission panel: move, Enter to allow once,
        // w to remember for this workspace or folder, Esc to reject.
        if context.acp_permission_pending
            && !context.ai_interrupt_confirm
            && !context.agent_profile_panel_active
        {
            return match (event.code, event.modifiers) {
                (KeyCode::Up, _) | (KeyCode::Char('k'), KeyModifiers::NONE) => {
                    Some(Self::AcpPermissionUp)
                }
                (KeyCode::Down, _) | (KeyCode::Char('j'), KeyModifiers::NONE) => {
                    Some(Self::AcpPermissionDown)
                }
                (KeyCode::Enter, _) => Some(Self::AcpPermissionConfirm),
                (KeyCode::Char('w'), KeyModifiers::NONE)
                | (KeyCode::Char('W'), KeyModifiers::SHIFT) => Some(Self::AcpPermissionRemember),
                (KeyCode::Esc, _) => Some(Self::AcpPermissionReject),
                _ => None,
            };
        }

        // Interrupt confirmation: Enter/y interrupts, Esc/n/again keeps running.
        if context.ai_interrupt_confirm {
            return match (event.code, event.modifiers) {
                (KeyCode::Char('y' | 'Y'), _) | (KeyCode::Enter, _) => {
                    Some(Self::AiInterruptConfirm)
                }
                (KeyCode::Char('n' | 'N'), _) | (KeyCode::Esc, _) => Some(Self::AiInterruptDismiss),
                (KeyCode::Left, _) | (KeyCode::Char('h'), KeyModifiers::NONE) => {
                    Some(Self::MoveLeft)
                }
                (KeyCode::Right, _) | (KeyCode::Char('l'), KeyModifiers::NONE) => {
                    Some(Self::MoveRight)
                }
                _ => None,
            };
        }

        // Quit confirmation panel intercept
        if context.quit_pending_confirm {
            return match (event.code, event.modifiers) {
                (KeyCode::Char('y' | 'Y'), _) => Some(Self::DeleteConfirm),
                (KeyCode::Enter, _) => Some(Self::OverlayConfirm),
                (KeyCode::Char('n'), KeyModifiers::NONE)
                | (KeyCode::Char('N'), KeyModifiers::SHIFT)
                | (KeyCode::Esc, _) => Some(Self::ClearInputState),
                (KeyCode::Left, _) | (KeyCode::Char('h'), KeyModifiers::NONE) => {
                    Some(Self::MoveLeft)
                }
                (KeyCode::Right, _) | (KeyCode::Char('l'), KeyModifiers::NONE) => {
                    Some(Self::MoveRight)
                }
                _ => None,
            };
        }

        // Agent profile selection panel (list mode; form keys handled above).
        if context.agent_profile_panel_active {
            if context.agent_panel_search_active {
                return match (event.code, event.modifiers) {
                    (KeyCode::Up, _) => Some(Self::AgentPanelUp),
                    (KeyCode::Down, _) => Some(Self::AgentPanelDown),
                    (KeyCode::Enter, _) => Some(Self::AgentPanelSelect),
                    (KeyCode::Esc, _) => Some(Self::AgentPanelSearchClear),
                    (KeyCode::Backspace, _) => Some(Self::AgentPanelSearchBackspace),
                    (KeyCode::Char(c), KeyModifiers::NONE | KeyModifiers::SHIFT) => {
                        Some(Self::AgentPanelSearchChar(c))
                    }
                    _ => None,
                };
            }
            return match (event.code, event.modifiers) {
                (KeyCode::Char('/'), KeyModifiers::NONE) => Some(Self::AgentPanelSearchStart),
                (KeyCode::Up, _) | (KeyCode::Char('k'), KeyModifiers::NONE) => {
                    Some(Self::AgentPanelUp)
                }
                (KeyCode::Down, _) | (KeyCode::Char('j'), KeyModifiers::NONE) => {
                    Some(Self::AgentPanelDown)
                }
                (KeyCode::Enter, _) => Some(Self::AgentPanelSelect),
                (KeyCode::Esc, _) => Some(Self::AgentPanelClose),
                (KeyCode::Char('a'), KeyModifiers::NONE) => Some(Self::AgentPanelAdd),
                (KeyCode::Char('i'), KeyModifiers::NONE) => Some(Self::AgentPanelAdd),
                (KeyCode::Char('e'), KeyModifiers::NONE) => Some(Self::AgentPanelEdit),
                (KeyCode::Char('d'), KeyModifiers::NONE) => Some(Self::AgentPanelDelete),
                _ => None,
            };
        }

        // Approval mode selection panel intercepts keys while open
        if context.approval_panel_active {
            return match (event.code, event.modifiers) {
                (KeyCode::Up, _) | (KeyCode::Char('k'), KeyModifiers::NONE) => {
                    Some(Self::ApprovalPanelUp)
                }
                (KeyCode::Down, _) | (KeyCode::Char('j'), KeyModifiers::NONE) => {
                    Some(Self::ApprovalPanelDown)
                }
                (KeyCode::Enter, _) => Some(Self::ApprovalPanelSelect),
                (KeyCode::Esc, _) => Some(Self::ClearInputState),
                _ => None,
            };
        }

        // Scenario location dropdown intercepts keys while open
        if context.scenario_dropdown_open {
            return match (event.code, event.modifiers) {
                (KeyCode::Char('j'), _) | (KeyCode::Down, _) => Some(Self::ScenarioDropdownDown),
                (KeyCode::Char('k'), _) | (KeyCode::Up, _) => Some(Self::ScenarioDropdownUp),
                (KeyCode::Enter, _) => Some(Self::ScenarioDropdownSelect),
                (KeyCode::Esc, _) | (KeyCode::Char('o'), _) => Some(Self::ScenarioDropdownClose),
                _ => None,
            };
        }

        // Auth panel intercepts all keys while open
        if context.auth_panel_active {
            return match (event.code, event.modifiers) {
                (KeyCode::Esc, _) => Some(Self::AuthPanelClose),
                _ => None,
            };
        }

        // Model profile panel intercepts all keys while open
        if context.model_panel_active {
            if context.model_panel_adding {
                // ── Adding form mode ──
                return match (event.code, event.modifiers) {
                    (KeyCode::Esc, _) => Some(Self::ModelPanelFormCancel),
                    (KeyCode::Tab, _) => Some(Self::ModelPanelFormNext),
                    (KeyCode::BackTab, _) => Some(Self::ModelPanelFormPrev),
                    (KeyCode::Up, _) => Some(Self::ModelPanelFormPrev),
                    (KeyCode::Down, _) => Some(Self::ModelPanelFormNext),
                    (KeyCode::Enter, _) => Some(Self::ModelPanelFormSubmit),
                    (KeyCode::Char('s'), KeyModifiers::CONTROL) => Some(Self::ModelPanelFormSubmit),
                    (KeyCode::Backspace, _) => Some(Self::ModelPanelFormBackspace),
                    (
                        code @ (KeyCode::Left
                        | KeyCode::Right
                        | KeyCode::Home
                        | KeyCode::End
                        | KeyCode::Delete),
                        _,
                    ) => Some(Self::ModelPanelFormCursor(code)),
                    (KeyCode::Char(ch), modifiers)
                        if !ch.is_control()
                            && (modifiers.is_empty() || modifiers == KeyModifiers::SHIFT) =>
                    {
                        Some(Self::ModelPanelFormInsert(ch))
                    }
                    _ => None,
                };
            } else {
                // ── List mode ──
                return match (event.code, event.modifiers) {
                    (KeyCode::Esc, _) => Some(Self::ModelPanelClose),
                    (KeyCode::Up, _) | (KeyCode::Char('k'), KeyModifiers::NONE) => {
                        Some(Self::ModelPanelUp)
                    }
                    (KeyCode::Down, _) | (KeyCode::Char('j'), KeyModifiers::NONE) => {
                        Some(Self::ModelPanelDown)
                    }
                    (KeyCode::Enter, _) => Some(Self::ModelPanelActivate),
                    (KeyCode::Char('a'), KeyModifiers::NONE) => Some(Self::ModelPanelAdd),
                    (KeyCode::Char('e'), KeyModifiers::NONE) => Some(Self::ModelPanelEdit),
                    (KeyCode::Char('d'), KeyModifiers::NONE)
                        if context.pending_char == Some('d') =>
                    {
                        Some(Self::ModelPanelDelete)
                    }
                    (KeyCode::Char('d'), KeyModifiers::NONE) => Some(Self::PendingChar('d')),
                    (KeyCode::Delete, _) => Some(Self::ModelPanelDelete),
                    _ => None,
                };
            }
        }

        // Session browser panel intercepts all keys while open
        if context.session_panel_active {
            return match (event.code, event.modifiers) {
                (KeyCode::Up, _) | (KeyCode::Char('k'), KeyModifiers::NONE) => {
                    Some(Self::SessionPanelUp)
                }
                (KeyCode::Down, _) | (KeyCode::Char('j'), KeyModifiers::NONE) => {
                    Some(Self::SessionPanelDown)
                }
                (KeyCode::Enter, _) => Some(Self::SessionPanelActivate),
                (KeyCode::Char('d'), KeyModifiers::NONE) if context.pending_char == Some('d') => {
                    Some(Self::SessionPanelDelete)
                }
                (KeyCode::Char('d'), KeyModifiers::NONE) => Some(Self::PendingChar('d')),
                (KeyCode::Delete, _) => Some(Self::SessionPanelDelete),
                (KeyCode::Esc, _) => Some(Self::SessionPanelClose),
                _ => None,
            };
        }

        // Change Summary panel intercepts all keys while visible
        if context.change_summary_visible {
            return match (event.code, event.modifiers) {
                (KeyCode::Esc, _) => Some(Self::ClearInputState),
                (KeyCode::Up, _) | (KeyCode::Char('k'), KeyModifiers::NONE) => {
                    Some(Self::ChangeSummaryUp)
                }
                (KeyCode::Down, _) | (KeyCode::Char('j'), KeyModifiers::NONE) => {
                    Some(Self::ChangeSummaryDown)
                }
                (KeyCode::Enter, _) => Some(Self::ChangeSummaryJump),
                _ => None,
            };
        }

        // Requirements overlay intercepts keys while open (including from generation scope).
        if context.requirements_overlay_active {
            use crate::authoring_tab::CursorMotion;
            let text = context.requirements_text_overlay;
            return match (event.code, event.modifiers) {
                (KeyCode::Char(ch), modifiers)
                    if text && (modifiers.is_empty() || modifiers == KeyModifiers::SHIFT) =>
                {
                    Some(Self::OverlayInsert(ch))
                }
                (KeyCode::Esc, _) => Some(Self::OverlayCancel),
                (KeyCode::Enter, _) => Some(Self::OverlayConfirm),
                (KeyCode::Left, _) if text => Some(Self::OverlayCursor(CursorMotion::Left)),
                (KeyCode::Right, _) if text => Some(Self::OverlayCursor(CursorMotion::Right)),
                (KeyCode::Home, _) if text => Some(Self::OverlayCursor(CursorMotion::Home)),
                (KeyCode::End, _) if text => Some(Self::OverlayCursor(CursorMotion::End)),
                (KeyCode::Delete, _) if text => Some(Self::OverlayDelete),
                // Tab and arrows move between query form fields or list rows.
                (KeyCode::Up | KeyCode::BackTab, _) | (KeyCode::Char('k'), KeyModifiers::NONE) => {
                    Some(Self::OverlayMoveUp)
                }
                (KeyCode::Down | KeyCode::Tab, _) | (KeyCode::Char('j'), KeyModifiers::NONE) => {
                    Some(Self::OverlayMoveDown)
                }
                (KeyCode::Backspace, _) => Some(Self::OverlayBackspace),
                (KeyCode::Char(ch), modifiers)
                    if modifiers.is_empty() || modifiers == KeyModifiers::SHIFT =>
                {
                    Some(Self::OverlayInsert(ch))
                }
                _ => None,
            };
        }

        // Generation source-scope confirmation intercepts keys while open.
        if context.generation_scope_prompt_active {
            return match (event.code, event.modifiers) {
                (KeyCode::Enter, _) => Some(Self::GenerationScopeConfirm),
                (KeyCode::Esc, _) => Some(Self::GenerationScopeCancel),
                (KeyCode::Char('i'), KeyModifiers::NONE) => {
                    Some(Self::GenerationScopeChangeIteration)
                }
                _ => None,
            };
        }

        // Step keyword picker intercepts all keys
        if context.step_keyword_picker_active {
            return match (event.code, event.modifiers) {
                (KeyCode::Esc, _) => Some(Self::StepKeywordPickerCancel),
                (KeyCode::Up, _) | (KeyCode::Char('k'), KeyModifiers::NONE) => {
                    Some(Self::StepKeywordPickerUp)
                }
                (KeyCode::Down, _) | (KeyCode::Char('j'), KeyModifiers::NONE) => {
                    Some(Self::StepKeywordPickerDown)
                }
                (KeyCode::Char('g'), KeyModifiers::NONE) => Some(Self::SwitchKeyword("Given")),
                (KeyCode::Char('w'), KeyModifiers::NONE) => Some(Self::SwitchKeyword("When")),
                (KeyCode::Char('t'), KeyModifiers::NONE) => Some(Self::SwitchKeyword("Then")),
                (KeyCode::Char('a'), KeyModifiers::NONE) => Some(Self::SwitchKeyword("And")),
                (KeyCode::Char('b'), KeyModifiers::NONE) => Some(Self::SwitchKeyword("But")),
                (KeyCode::Enter, _) => Some(Self::StepKeywordPickerConfirm),
                _ => None,
            };
        }

        // Step text input mode
        if context.active_tab == MainTab::Explore
            && context.explore_edit_mode
            && event.code == KeyCode::F(4)
        {
            return Some(Self::ToggleFeatureSource);
        }
        if context.step_input_active && context.active_tab != MainTab::Requirements {
            return match (event.code, event.modifiers) {
                (KeyCode::Esc, _) => Some(Self::ClearInputState),
                (KeyCode::Char('s'), KeyModifiers::CONTROL) => Some(Self::Save),
                (KeyCode::Char('/'), KeyModifiers::CONTROL)
                | (KeyCode::Char('7'), KeyModifiers::CONTROL)
                | (KeyCode::Char('_'), KeyModifiers::CONTROL) => Some(Self::Undo),
                // ConPTY decodes the same legacy 0x1f byte as Ctrl+Shift+-.
                (KeyCode::Char('-' | '_'), modifiers)
                    if modifiers == (KeyModifiers::CONTROL | KeyModifiers::SHIFT) =>
                {
                    Some(Self::Undo)
                }
                (KeyCode::Char('y'), KeyModifiers::CONTROL)
                | (KeyCode::Char('Y'), KeyModifiers::CONTROL) => Some(Self::Redo),
                (KeyCode::Up, _) => Some(Self::MoveUp),
                (KeyCode::Down, _) => Some(Self::MoveDown),
                (KeyCode::Left, _) => Some(Self::MoveLeft),
                (KeyCode::Right, _) => Some(Self::MoveRight),
                (KeyCode::Home, _) => Some(Self::MoveHome),
                (KeyCode::End, _) => Some(Self::MoveEnd),
                (KeyCode::PageUp, _) => Some(Self::PageUp),
                (KeyCode::PageDown, _) => Some(Self::PageDown),
                (KeyCode::Enter, _) => Some(Self::Enter),
                (KeyCode::Tab, _) => Some(Self::InsertNewline),
                (KeyCode::Backspace, _) => Some(Self::Backspace),
                (KeyCode::Delete, _) => Some(Self::Delete),
                (KeyCode::Char(ch), modifiers)
                    if modifiers.is_empty() || modifiers == KeyModifiers::SHIFT =>
                {
                    Some(Self::Insert(ch))
                }
                _ => None,
            };
        }

        // The `:` prompt is a Normal-mode text surface. Prompts, confirmations,
        // and overlays above all return first, so they keep their input; the
        // prompt beats pane chords, tab navigation, and every tab arm.
        if context.command_line_active {
            use crate::authoring_tab::CursorMotion;
            return match (event.code, event.modifiers) {
                (KeyCode::Left, _) => Some(Self::OverlayCursor(CursorMotion::Left)),
                (KeyCode::Right, _) => Some(Self::OverlayCursor(CursorMotion::Right)),
                (KeyCode::Up, _) => Some(Self::CommandLineHistoryPrev),
                (KeyCode::Down, _) => Some(Self::CommandLineHistoryNext),
                (KeyCode::Home, _) => Some(Self::OverlayCursor(CursorMotion::Home)),
                (KeyCode::End, _) => Some(Self::OverlayCursor(CursorMotion::End)),
                (KeyCode::Delete, _) => Some(Self::OverlayDelete),
                (KeyCode::Esc, _) => Some(Self::CommandLineCancel),
                (KeyCode::Enter, _) => Some(Self::CommandLineConfirm),
                (KeyCode::Tab, _) => Some(Self::CommandLineAutocomplete),
                (KeyCode::Backspace, _) => Some(Self::CommandLineBackspace),
                (KeyCode::Char(ch), modifiers)
                    if !ch.is_control()
                        && (modifiers.is_empty() || modifiers == KeyModifiers::SHIFT) =>
                {
                    Some(Self::CommandLineInsert(ch))
                }
                _ => None,
            };
        }

        // Ctrl-W starts the pane-navigation chord after all modal and text
        // input handlers have had precedence.  In particular, it must not
        // steal an editor insertion or AI prompt keystroke, and it must not
        // fall through to the legacy Ctrl-W keyword switch.
        let ctrl_w = matches!(event.code, KeyCode::Char('w') | KeyCode::Char('W'))
            && event.modifiers.contains(KeyModifiers::CONTROL)
            || event.code == KeyCode::Char('\u{17}');
        if pane_navigation_allowed(context) && ctrl_w {
            return Some(Self::PendingChar('w'));
        }

        let text_input = (context.active_tab == MainTab::Ai && context.ai_input_focused)
            || (context.active_tab == MainTab::MindMap
                && context.mindmap_focus == MindMapFocus::AiPanel
                && context.ai_input_focused)
            || (context.active_tab == MainTab::Requirements
                && context.requirements_focus == RequirementsFocus::Editor
                && !matches!(
                    context.requirements_editor_mode,
                    RequirementsEditorMode::Browse | RequirementsEditorMode::Preview
                ))
            || (context.active_tab == MainTab::Requirements
                && context.requirements_focus == RequirementsFocus::LinkedTestPoints
                && context.requirements_linked_mode == LinkedMindMapMode::InlineEdit)
            || (context.active_tab == MainTab::TestPoints && context.test_points_editing);
        // `:` opens the prompt only where printable keys are commands. Text
        // surfaces keep it literal, so typing a colon never leaves the buffer.
        if event.code == KeyCode::Char(':')
            && matches!(event.modifiers, KeyModifiers::NONE | KeyModifiers::SHIFT)
            && !text_input
            && !context.step_input_active
        {
            return Some(Self::CommandLineOpen);
        }
        // Global shortcut to jump directly to the next completed chat conversation
        // from any tab or input mode (whenever no modal dialog is open).
        if matches!(event.code, KeyCode::Char('n' | 'N')) && event.modifiers == KeyModifiers::ALT {
            return Some(Self::AgentNextCompleted);
        }
        // Locate the current directory, just like clicking the top-bar chip.
        // Active modals return earlier, so they keep ownership of input.
        if matches!(event.code, KeyCode::Char('w' | 'W')) && event.modifiers == KeyModifiers::ALT {
            return Some(Self::WorkspacePanelLocate);
        }
        // Toggle the top-bar workspace directory lock from the keyboard (`Alt+L`).
        if matches!(event.code, KeyCode::Char('l' | 'L')) && event.modifiers == KeyModifiers::ALT {
            return Some(Self::WorkspaceToggleLock);
        }
        // Ctrl+G controls the shared requirement tree and the AI sidebar. The Gherkin
        // editor keeps the chord as Set Given.
        if Self::is_ctrl_g(event) && !Self::given_keyword_owns_ctrl_g(&context) {
            return Some(Self::ToggleLeftPane);
        }
        if !text_input {
            // A blurred chat owns j/k/g/G for transcript scrolling; global
            // first/last navigation would otherwise steal the vim keys.
            let chat_browsing = !context.ai_input_focused
                && (context.active_tab == MainTab::Ai
                    || (context.active_tab == MainTab::MindMap
                        && context.mindmap_focus == MindMapFocus::AiPanel));
            let navigation = match (event.code, event.modifiers) {
                (KeyCode::Char('?'), KeyModifiers::NONE | KeyModifiers::SHIFT)
                | (KeyCode::F(1), KeyModifiers::NONE) => Some(Self::HelpPanelOpen),
                (KeyCode::Char('s'), KeyModifiers::CONTROL) => Some(Self::Save),
                (KeyCode::Char('u'), KeyModifiers::CONTROL) if !chat_browsing => {
                    Some(Self::HalfPageUp)
                }
                (KeyCode::Char('d'), KeyModifiers::CONTROL) if !chat_browsing => {
                    Some(Self::HalfPageDown)
                }
                (KeyCode::PageUp, _) | (KeyCode::Char('b'), KeyModifiers::CONTROL) => {
                    Some(Self::PageUp)
                }
                (KeyCode::PageDown, _) | (KeyCode::Char('f'), KeyModifiers::CONTROL) => {
                    Some(Self::PageDown)
                }
                (KeyCode::Char('G'), KeyModifiers::NONE | KeyModifiers::SHIFT)
                    if !chat_browsing =>
                {
                    Some(Self::NavigateLast)
                }
                (KeyCode::Char('g'), KeyModifiers::NONE)
                    if !chat_browsing && context.pending_char == Some('g') =>
                {
                    Some(Self::NavigateFirst)
                }
                (KeyCode::Char('g'), KeyModifiers::NONE)
                    if !chat_browsing
                        && context.active_tab != MainTab::TestPoints
                        && (context.active_tab != MainTab::Requirements
                            || context.requirements_focus == RequirementsFocus::Editor) =>
                {
                    Some(Self::PendingChar('g'))
                }
                (KeyCode::Home, _)
                    if (context.active_tab != MainTab::Requirements
                        || context.requirements_focus != RequirementsFocus::Editor)
                        && (context.active_tab != MainTab::TestPoints
                            || context.test_points_focus != TestPointsFocus::Details) =>
                {
                    Some(Self::NavigateFirst)
                }
                (KeyCode::End, _)
                    if (context.active_tab != MainTab::Requirements
                        || context.requirements_focus != RequirementsFocus::Editor)
                        && (context.active_tab != MainTab::TestPoints
                            || context.test_points_focus != TestPointsFocus::Details) =>
                {
                    Some(Self::NavigateLast)
                }
                _ => None,
            };
            if navigation.is_some() {
                return navigation;
            }
        }

        // A focused Chat sidebar is a hierarchical tree: j/k move among
        // same-level siblings. h/l switch levels without auto-expanding or
        // collapsing shelves/workspaces. Space toggles the focused header,
        // Enter activates a header or card, and i jumps to the composer.
        if context.ai_sidebar_focused
            && !context.ai_input_focused
            && context.active_tab == MainTab::Ai
        {
            return match (event.code, event.modifiers) {
                (KeyCode::Up, _) | (KeyCode::Char('k'), KeyModifiers::NONE) => {
                    Some(Self::AiSidebarPrev)
                }
                (KeyCode::Down, _) | (KeyCode::Char('j'), KeyModifiers::NONE) => {
                    Some(Self::AiSidebarNext)
                }
                (KeyCode::Left, _) | (KeyCode::Char('h'), KeyModifiers::NONE) => {
                    Some(Self::AiSidebarCollapse)
                }
                (KeyCode::Right, _) | (KeyCode::Char('l'), KeyModifiers::NONE) => {
                    Some(Self::AiSidebarExpand)
                }
                (KeyCode::Char(' '), KeyModifiers::NONE) => Some(Self::AiSidebarToggleFocus),
                (KeyCode::Enter, _) => Some(Self::AiSidebarActivate),
                (KeyCode::Char('i'), KeyModifiers::NONE) => Some(Self::AiFocusInput),
                (KeyCode::Char('['), KeyModifiers::NONE) => Some(Self::AgentPrev),
                (KeyCode::Char(']'), KeyModifiers::NONE) => Some(Self::AgentNext),
                (KeyCode::Char('n'), KeyModifiers::NONE) => Some(Self::AgentNextCompleted),
                (KeyCode::Tab, KeyModifiers::NONE) if context.active_tab == MainTab::Ai => {
                    Some(Self::AiFocusCycleNext)
                }
                (KeyCode::BackTab, _) if context.active_tab == MainTab::Ai => {
                    Some(Self::AiFocusCyclePrev)
                }
                (KeyCode::Esc, _) if context.ai_status_waiting => Some(Self::AiInterruptRequest),
                (KeyCode::Esc, _) => Some(Self::RequestQuit),
                (KeyCode::Char('a'), KeyModifiers::NONE) => Some(Self::AgentNew),
                (KeyCode::Char('x'), KeyModifiers::NONE) => Some(Self::AgentClose),
                (KeyCode::Char('s'), KeyModifiers::NONE) => Some(Self::AgentToggleSettle),
                (KeyCode::Char('/'), KeyModifiers::NONE) => Some(Self::AiSidebarStartSearch),
                (KeyCode::Char('z'), KeyModifiers::NONE) => Some(Self::AiSidebarToggleSettled),
                (KeyCode::Char('u'), KeyModifiers::CONTROL) => Some(Self::AiHalfPageUp),
                (KeyCode::Char('d'), KeyModifiers::CONTROL) => Some(Self::AiHalfPageDown),
                (KeyCode::Char('1'), KeyModifiers::NONE) => {
                    Some(Self::SelectTab(MainTab::Requirements))
                }
                (KeyCode::Char('2'), KeyModifiers::NONE) => {
                    Some(Self::SelectTab(MainTab::TestPoints))
                }
                (KeyCode::Char('3'), KeyModifiers::NONE) => Some(Self::SelectTab(MainTab::Ai)),
                (KeyCode::Char('4'), KeyModifiers::NONE) => Some(Self::SelectTab(MainTab::Explore)),
                (KeyCode::Char('5'), KeyModifiers::NONE) => Some(Self::SelectTab(MainTab::MindMap)),
                _ => None,
            };
        }

        // A blurred chat is a browsing surface, independent of its host tab.
        let chat_browse = !context.ai_input_focused
            && (context.active_tab == MainTab::Ai
                || (context.active_tab == MainTab::MindMap
                    && context.mindmap_focus == MindMapFocus::AiPanel));
        if chat_browse {
            return match (event.code, event.modifiers) {
                (KeyCode::Up, _) | (KeyCode::Char('k'), KeyModifiers::NONE) => {
                    Some(Self::AiScrollUp)
                }
                (KeyCode::Down, _) | (KeyCode::Char('j'), KeyModifiers::NONE) => {
                    Some(Self::AiScrollDown)
                }
                // h/Left step into the Chat sidebar when it is on screen;
                // otherwise they pair with l/Right for horizontal scrolling.
                (KeyCode::Left, _) | (KeyCode::Char('h'), KeyModifiers::NONE)
                    if context.active_tab == MainTab::Ai && context.ai_sidebar_visible =>
                {
                    Some(Self::FocusPrevColumn)
                }
                (KeyCode::Left, _) | (KeyCode::Char('h'), KeyModifiers::NONE) => {
                    Some(Self::AiScrollLeft)
                }
                (KeyCode::Right, _) | (KeyCode::Char('l'), KeyModifiers::NONE) => {
                    Some(Self::AiScrollRight)
                }
                (KeyCode::Char('u'), KeyModifiers::CONTROL) => Some(Self::AiHalfPageUp),
                (KeyCode::Char('d'), KeyModifiers::CONTROL) => Some(Self::AiHalfPageDown),
                (KeyCode::Char('G'), KeyModifiers::SHIFT | KeyModifiers::NONE) => {
                    Some(Self::AiScrollBottom)
                }
                (KeyCode::Char('g'), KeyModifiers::NONE) if context.pending_char == Some('g') => {
                    Some(Self::AiScrollTop)
                }
                (KeyCode::Char('g'), KeyModifiers::NONE) => Some(Self::PendingChar('g')),
                (KeyCode::Char('/'), KeyModifiers::NONE) => Some(Self::AiChatSearchStart),
                (KeyCode::Char('{'), KeyModifiers::NONE | KeyModifiers::SHIFT)
                | (KeyCode::Char('['), KeyModifiers::ALT) => Some(Self::AiTurnPrev),
                (KeyCode::Char('}'), KeyModifiers::NONE | KeyModifiers::SHIFT)
                | (KeyCode::Char(']'), KeyModifiers::ALT) => Some(Self::AiTurnNext),
                (KeyCode::Char('N'), KeyModifiers::SHIFT | KeyModifiers::NONE) => {
                    Some(Self::AiChatSearchStep(-1))
                }
                (KeyCode::Char('n'), KeyModifiers::NONE)
                    if context.active_tab == MainTab::MindMap =>
                {
                    Some(Self::AiChatSearchStep(1))
                }
                (KeyCode::Enter, _) | (KeyCode::Char(' '), KeyModifiers::NONE)
                    if context.ai_composer_button_focused =>
                {
                    Some(Self::AiComposerButtonActivate)
                }
                (KeyCode::Esc, _) if context.ai_composer_button_focused => Some(Self::AiBlurInput),
                (KeyCode::Enter, _) | (KeyCode::Char('i'), KeyModifiers::NONE) => {
                    Some(Self::AiFocusInput)
                }
                (KeyCode::Tab, KeyModifiers::NONE) if context.active_tab == MainTab::Ai => {
                    Some(Self::AiFocusCycleNext)
                }
                (KeyCode::BackTab, _) if context.active_tab == MainTab::Ai => {
                    Some(Self::AiFocusCyclePrev)
                }
                (KeyCode::Char('['), KeyModifiers::NONE) if context.active_tab == MainTab::Ai => {
                    Some(Self::AgentPrev)
                }
                (KeyCode::Char(']'), KeyModifiers::NONE) if context.active_tab == MainTab::Ai => {
                    Some(Self::AgentNext)
                }
                (KeyCode::Char('n'), KeyModifiers::NONE) if context.active_tab == MainTab::Ai => {
                    Some(Self::AgentNextCompleted)
                }
                (KeyCode::Char('a'), KeyModifiers::NONE) if context.active_tab == MainTab::Ai => {
                    Some(Self::AgentNew)
                }
                (KeyCode::Char('x'), KeyModifiers::NONE) if context.active_tab == MainTab::Ai => {
                    Some(Self::AgentClose)
                }
                (KeyCode::Char('s'), KeyModifiers::NONE) if context.active_tab == MainTab::Ai => {
                    Some(Self::AgentToggleSettle)
                }
                (KeyCode::Char('1'), KeyModifiers::NONE) => {
                    Some(Self::SelectTab(MainTab::Requirements))
                }
                (KeyCode::Char('2'), KeyModifiers::NONE) => {
                    Some(Self::SelectTab(MainTab::TestPoints))
                }
                (KeyCode::Char('3'), KeyModifiers::NONE) => Some(Self::SelectTab(MainTab::Ai)),
                (KeyCode::Char('4'), KeyModifiers::NONE) => Some(Self::SelectTab(MainTab::Explore)),
                (KeyCode::Char('5'), KeyModifiers::NONE) => Some(Self::SelectTab(MainTab::MindMap)),
                (KeyCode::Char('m'), KeyModifiers::NONE) => Some(Self::ModelPanelOpen),
                (KeyCode::Char('c' | 'C'), modifiers)
                    if modifiers.contains(KeyModifiers::CONTROL | KeyModifiers::SHIFT) =>
                {
                    Some(Self::CopySelection)
                }
                (KeyCode::Char('o'), _) if context.active_tab == MainTab::MindMap => {
                    Some(Self::ToggleScenarioDropdown)
                }
                (KeyCode::Esc, _)
                    if context.active_tab == MainTab::Ai && context.ai_sidebar_visible =>
                {
                    Some(Self::FocusPrevColumn)
                }
                (KeyCode::Esc, _)
                    if context.active_tab == MainTab::Ai && context.ai_status_waiting =>
                {
                    Some(Self::AiInterruptRequest)
                }
                (KeyCode::Esc, _) if context.active_tab == MainTab::Ai => Some(Self::RequestQuit),
                (KeyCode::Esc, _) if context.active_tab == MainTab::MindMap => {
                    Some(Self::ClearInputState)
                }
                _ => None,
            };
        }

        // Requirements tab: three-pane navigation and plain-text editing
        if context.active_tab == MainTab::Requirements {
            // Windows console input can normalize Ctrl+W to an uppercase
            // character while retaining CONTROL. Normalize both spellings
            // before entering the two-key pane-navigation chord.
            if context.requirements_focus == RequirementsFocus::Editor {
                // The preview is read-only: printable keys scroll or switch views,
                // and `e` stays free for Vim's word-end motion in the source view.
                if context.requirements_editor_mode == RequirementsEditorMode::Preview {
                    return match (event.code, event.modifiers) {
                        (KeyCode::Tab, _) => Some(Self::FocusNextColumn),
                        (KeyCode::BackTab, _) => Some(Self::FocusPrevColumn),
                        (KeyCode::Up, _) | (KeyCode::Char('k'), KeyModifiers::NONE) => {
                            Some(Self::MoveUp)
                        }
                        (KeyCode::Down, _) | (KeyCode::Char('j'), KeyModifiers::NONE) => {
                            Some(Self::MoveDown)
                        }
                        // The preview has no cursor to move sideways, so h/l
                        // change panes like other read-only browse surfaces.
                        (KeyCode::Left, _) | (KeyCode::Char('h'), KeyModifiers::NONE) => {
                            Some(Self::FocusPrevColumn)
                        }
                        (KeyCode::Right, _) | (KeyCode::Char('l'), KeyModifiers::NONE) => {
                            Some(Self::FocusNextColumn)
                        }
                        (KeyCode::Home, _) => Some(Self::NavigateFirst),
                        (KeyCode::End, _) => Some(Self::NavigateLast),
                        (KeyCode::Char('a'), KeyModifiers::NONE) => Some(Self::TpAddChild),
                        (KeyCode::Char('e'), KeyModifiers::NONE) => Some(Self::ReqEnterEditView),
                        (KeyCode::Char('i'), KeyModifiers::NONE) => Some(Self::ReqEnterInsert),
                        (KeyCode::Char('I'), KeyModifiers::SHIFT | KeyModifiers::NONE) => {
                            Some(Self::ReqEditIteration)
                        }
                        (KeyCode::Char('p' | 'P'), KeyModifiers::CONTROL) => {
                            Some(Self::ReqEditPriority)
                        }
                        (KeyCode::Char('s'), KeyModifiers::CONTROL | KeyModifiers::NONE) => {
                            Some(Self::Save)
                        }
                        (KeyCode::Char('f'), KeyModifiers::NONE) => Some(Self::ReqIssueFilter),
                        (KeyCode::Char('n'), KeyModifiers::CONTROL) => Some(Self::ReqNewDocument),
                        (KeyCode::Char('1'), KeyModifiers::NONE) => {
                            Some(Self::SelectTab(MainTab::Requirements))
                        }
                        (KeyCode::Char('2'), KeyModifiers::NONE) => {
                            Some(Self::SelectTab(MainTab::TestPoints))
                        }
                        (KeyCode::Char('3'), KeyModifiers::NONE) => {
                            Some(Self::SelectTab(MainTab::Ai))
                        }
                        (KeyCode::Char('4'), KeyModifiers::NONE) => {
                            Some(Self::SelectTab(MainTab::Explore))
                        }
                        (KeyCode::Char('5'), KeyModifiers::NONE) => {
                            Some(Self::SelectTab(MainTab::MindMap))
                        }
                        (KeyCode::Char('m'), KeyModifiers::NONE) => Some(Self::ModelPanelOpen),
                        (KeyCode::Esc, _) => Some(Self::ClearInputState),
                        _ => None,
                    };
                }
                if context.requirements_editor_mode == RequirementsEditorMode::Insert {
                    return match (event.code, event.modifiers) {
                        (KeyCode::Esc, _) => Some(Self::ReqExitInsert),
                        (KeyCode::Char('s'), KeyModifiers::CONTROL) => Some(Self::Save),
                        // The footer advertises Ctrl+n in every editor mode, and a
                        // draft created from a draft must not require an Esc first.
                        (KeyCode::Char('n'), KeyModifiers::CONTROL) => Some(Self::ReqNewDocument),
                        // Ctrl+P mirrors the tree's priority shortcut without
                        // colliding with vim paste in browse mode.
                        (KeyCode::Char('p' | 'P'), KeyModifiers::CONTROL) => {
                            Some(Self::ReqEditPriority)
                        }
                        (KeyCode::Left, _) => Some(Self::MoveLeft),
                        (KeyCode::Right, _) => Some(Self::MoveRight),
                        (KeyCode::Up, _) => Some(Self::MoveUp),
                        (KeyCode::Down, _) => Some(Self::MoveDown),
                        (KeyCode::Home, _) => Some(Self::MoveHome),
                        (KeyCode::End, _) => Some(Self::MoveEnd),
                        (KeyCode::PageUp, _) => Some(Self::PageUp),
                        (KeyCode::PageDown, _) => Some(Self::PageDown),
                        (KeyCode::Enter, _) => Some(Self::Enter),
                        (KeyCode::Tab, KeyModifiers::NONE) => Some(Self::Insert('\t')),
                        (KeyCode::Backspace, _) => Some(Self::Backspace),
                        (KeyCode::Delete, _) => Some(Self::Delete),
                        (KeyCode::Char(ch), modifiers)
                            if !ch.is_control()
                                && (modifiers.is_empty() || modifiers == KeyModifiers::SHIFT) =>
                        {
                            Some(Self::Insert(ch))
                        }
                        _ => None,
                    };
                }
                if matches!(
                    context.requirements_editor_mode,
                    RequirementsEditorMode::VisualChar | RequirementsEditorMode::VisualLine
                ) {
                    return match (event.code, event.modifiers) {
                        (KeyCode::Esc, _) => Some(Self::ReqExitInsert),
                        (KeyCode::Left, _) | (KeyCode::Char('h'), KeyModifiers::NONE) => {
                            Some(Self::MoveLeft)
                        }
                        (KeyCode::Right, _) | (KeyCode::Char('l'), KeyModifiers::NONE) => {
                            Some(Self::MoveRight)
                        }
                        (KeyCode::Up, _) | (KeyCode::Char('k'), KeyModifiers::NONE) => {
                            Some(Self::MoveUp)
                        }
                        (KeyCode::Down, _) | (KeyCode::Char('j'), KeyModifiers::NONE) => {
                            Some(Self::MoveDown)
                        }
                        (KeyCode::PageUp, _) | (KeyCode::Char('b'), KeyModifiers::CONTROL) => {
                            Some(Self::PageUp)
                        }
                        (KeyCode::PageDown, _) | (KeyCode::Char('f'), KeyModifiers::CONTROL) => {
                            Some(Self::PageDown)
                        }
                        (KeyCode::Char('u'), KeyModifiers::CONTROL) => Some(Self::HalfPageUp),
                        (KeyCode::Char('d'), KeyModifiers::CONTROL) => Some(Self::HalfPageDown),
                        (KeyCode::Char('w'), KeyModifiers::NONE) => Some(Self::ReqVimWordForward),
                        (KeyCode::Char('b'), KeyModifiers::NONE) => Some(Self::ReqVimWordBackward),
                        (KeyCode::Char('e'), KeyModifiers::NONE) => Some(Self::ReqVimWordEnd),
                        (KeyCode::Char('0'), KeyModifiers::NONE) => Some(Self::ReqVimLineStart),
                        (KeyCode::Char('^'), KeyModifiers::SHIFT)
                        | (KeyCode::Char('^'), KeyModifiers::NONE) => {
                            Some(Self::ReqVimFirstNonBlank)
                        }
                        (KeyCode::Char('$'), KeyModifiers::SHIFT)
                        | (KeyCode::Char('$'), KeyModifiers::NONE)
                        | (KeyCode::End, _) => Some(Self::ReqVimLineEnd),
                        (KeyCode::Char('n'), KeyModifiers::NONE) => Some(Self::ReqNewTestPoint),
                        (KeyCode::Char('y'), KeyModifiers::NONE) => Some(Self::ReqVimVisualYank),
                        (KeyCode::Char('d'), KeyModifiers::NONE) => Some(Self::ReqVimVisualDelete),
                        _ => None,
                    };
                }
                return match (event.code, event.modifiers) {
                    (KeyCode::Tab, _) => Some(Self::FocusNextColumn),
                    (KeyCode::BackTab, _) => Some(Self::FocusPrevColumn),
                    (KeyCode::Left, _) | (KeyCode::Char('h'), KeyModifiers::NONE) => {
                        Some(Self::MoveLeft)
                    }
                    (KeyCode::Right, _) | (KeyCode::Char('l'), KeyModifiers::NONE) => {
                        Some(Self::MoveRight)
                    }
                    (KeyCode::Up, _) | (KeyCode::Char('k'), KeyModifiers::NONE) => {
                        Some(Self::MoveUp)
                    }
                    (KeyCode::Down, _) | (KeyCode::Char('j'), KeyModifiers::NONE) => {
                        Some(Self::MoveDown)
                    }
                    (KeyCode::Char('i'), KeyModifiers::NONE) => Some(Self::ReqEnterInsert),
                    (KeyCode::Char('a'), KeyModifiers::NONE) => Some(Self::ReqVimAppend),
                    (KeyCode::Char('o'), KeyModifiers::NONE) => Some(Self::ReqVimOpenBelow),
                    (KeyCode::Char('O'), KeyModifiers::SHIFT)
                    | (KeyCode::Char('O'), KeyModifiers::NONE) => Some(Self::ReqVimOpenAbove),
                    (KeyCode::Char('x'), KeyModifiers::NONE) => Some(Self::ReqVimDeleteChar),
                    (KeyCode::Char('d'), KeyModifiers::NONE) => Some(Self::PendingChar('d')),
                    (KeyCode::Char('y'), KeyModifiers::NONE) => Some(Self::PendingChar('y')),
                    (KeyCode::Char('p'), KeyModifiers::NONE) => Some(Self::ReqVimPasteAfter),
                    (KeyCode::Char('P'), KeyModifiers::SHIFT)
                    | (KeyCode::Char('P'), KeyModifiers::NONE) => Some(Self::ReqVimPasteBefore),
                    (KeyCode::Char('v'), KeyModifiers::NONE) => Some(Self::ReqVimVisualChar),
                    (KeyCode::Char('V'), KeyModifiers::SHIFT)
                    | (KeyCode::Char('V'), KeyModifiers::NONE) => Some(Self::ReqVimVisualLine),
                    (KeyCode::Char('w'), KeyModifiers::NONE) => Some(Self::ReqVimWordForward),
                    (KeyCode::Char('b'), KeyModifiers::NONE) => Some(Self::ReqVimWordBackward),
                    (KeyCode::Char('e'), KeyModifiers::NONE) => Some(Self::ReqVimWordEnd),
                    (KeyCode::Char('0'), KeyModifiers::NONE) => Some(Self::ReqVimLineStart),
                    (KeyCode::Char('^'), KeyModifiers::SHIFT)
                    | (KeyCode::Char('^'), KeyModifiers::NONE) => Some(Self::ReqVimFirstNonBlank),
                    (KeyCode::Char('$'), KeyModifiers::SHIFT)
                    | (KeyCode::Char('$'), KeyModifiers::NONE) => Some(Self::ReqVimLineEnd),
                    (KeyCode::Char('G'), KeyModifiers::SHIFT)
                    | (KeyCode::Char('G'), KeyModifiers::NONE) => Some(Self::ReqVimGoBottom),
                    (KeyCode::Char('g'), KeyModifiers::NONE) => Some(Self::PendingChar('g')),
                    (KeyCode::Char('u'), KeyModifiers::NONE) => Some(Self::Undo),
                    (KeyCode::Char('r'), KeyModifiers::CONTROL) => Some(Self::Redo),
                    (KeyCode::Char('I'), KeyModifiers::SHIFT | KeyModifiers::NONE) => {
                        Some(Self::ReqEditIteration)
                    }
                    // Ctrl+P mirrors the tree's priority shortcut; plain p is
                    // vim paste-after in browse mode.
                    (KeyCode::Char('p' | 'P'), KeyModifiers::CONTROL) => {
                        Some(Self::ReqEditPriority)
                    }
                    (KeyCode::Home, _) => Some(Self::MoveHome),
                    (KeyCode::End, _) => Some(Self::MoveEnd),
                    (KeyCode::Char('s'), KeyModifiers::CONTROL) => Some(Self::Save),
                    (KeyCode::Char('n'), KeyModifiers::NONE) => Some(Self::ReqNewTestPoint),
                    (KeyCode::Char('n'), KeyModifiers::CONTROL) => Some(Self::ReqNewDocument),
                    (KeyCode::Char('1'), KeyModifiers::NONE) => {
                        Some(Self::SelectTab(MainTab::Requirements))
                    }
                    (KeyCode::Char('2'), KeyModifiers::NONE) => {
                        Some(Self::SelectTab(MainTab::TestPoints))
                    }
                    (KeyCode::Char('3'), KeyModifiers::NONE) => Some(Self::SelectTab(MainTab::Ai)),
                    (KeyCode::Char('4'), KeyModifiers::NONE) => {
                        Some(Self::SelectTab(MainTab::Explore))
                    }
                    (KeyCode::Char('5'), KeyModifiers::NONE) => {
                        Some(Self::SelectTab(MainTab::MindMap))
                    }
                    (KeyCode::Char('s'), KeyModifiers::NONE) => Some(Self::Save),
                    (KeyCode::Char('m'), KeyModifiers::NONE) => Some(Self::ModelPanelOpen),
                    // Esc first cancels a pending operator, as in Vim; only a
                    // bare Esc steps back to the preview.
                    (KeyCode::Esc, _) if context.pending_char.is_some() => {
                        Some(Self::ReqExitInsert)
                    }
                    (KeyCode::Esc, _) => Some(Self::ReqEnterPreview),
                    _ => None,
                };
            }
            if context.requirements_focus == RequirementsFocus::LinkedTestPoints {
                match context.requirements_linked_mode {
                    LinkedMindMapMode::InlineEdit => {
                        return match (event.code, event.modifiers) {
                            (KeyCode::Esc, _) => Some(Self::TpCancelInsert),
                            (KeyCode::Enter, KeyModifiers::NONE) => Some(Self::TpExitInsert),
                            (KeyCode::Char('s'), KeyModifiers::CONTROL) => Some(Self::Save),
                            (KeyCode::Left, _) => Some(Self::MoveLeft),
                            (KeyCode::Right, _) => Some(Self::MoveRight),
                            (KeyCode::Home, _) => Some(Self::MoveHome),
                            (KeyCode::End, _) => Some(Self::MoveEnd),
                            (KeyCode::Backspace, _) => Some(Self::Backspace),
                            (KeyCode::Delete, _) => Some(Self::Delete),
                            (KeyCode::Char(ch), modifiers)
                                if !ch.is_control()
                                    && (modifiers.is_empty()
                                        || modifiers == KeyModifiers::SHIFT) =>
                            {
                                Some(Self::Insert(ch))
                            }
                            _ => None,
                        };
                    }
                    LinkedMindMapMode::Edit => {
                        return match (event.code, event.modifiers) {
                            (KeyCode::Esc, _) => Some(Self::ReqLinkedExitEdit),
                            (KeyCode::Tab, _) => Some(Self::FocusNextColumn),
                            (KeyCode::BackTab, _) => Some(Self::FocusPrevColumn),
                            (KeyCode::Left, _) | (KeyCode::Char('h'), KeyModifiers::NONE) => {
                                Some(Self::MoveLeft)
                            }
                            (KeyCode::Right, _) | (KeyCode::Char('l'), KeyModifiers::NONE) => {
                                Some(Self::MoveRight)
                            }
                            (KeyCode::Up, _) | (KeyCode::Char('k'), KeyModifiers::NONE) => {
                                Some(Self::MoveUp)
                            }
                            (KeyCode::Down, _) | (KeyCode::Char('j'), KeyModifiers::NONE) => {
                                Some(Self::MoveDown)
                            }
                            (KeyCode::Char(' '), KeyModifiers::NONE) => {
                                Some(Self::TpToggleCollapse)
                            }
                            (KeyCode::Char('C'), KeyModifiers::SHIFT | KeyModifiers::NONE) => {
                                Some(Self::TpCollapseAll)
                            }
                            (KeyCode::Char('E'), KeyModifiers::SHIFT | KeyModifiers::NONE) => {
                                Some(Self::TpExpandAll)
                            }
                            (KeyCode::Char('i'), KeyModifiers::NONE)
                            | (KeyCode::Char('e'), KeyModifiers::NONE)
                            | (KeyCode::Enter, KeyModifiers::NONE) => Some(Self::TpInlineEdit),
                            (KeyCode::Char('a'), KeyModifiers::NONE) => Some(Self::TpAddChild),
                            (KeyCode::Char('n'), KeyModifiers::NONE)
                            | (KeyCode::Char('O'), KeyModifiers::NONE | KeyModifiers::SHIFT) => {
                                Some(Self::TpAddSibling)
                            }
                            (KeyCode::Char('d'), KeyModifiers::NONE)
                            | (KeyCode::Delete, KeyModifiers::NONE) => Some(Self::TpDeleteNode),
                            (KeyCode::Char('u'), KeyModifiers::NONE) => Some(Self::TpUndo),
                            (KeyCode::Char('r'), KeyModifiers::CONTROL) => Some(Self::TpRedo),
                            (KeyCode::Char('z'), KeyModifiers::NONE) => {
                                Some(Self::TpToggleFullscreen)
                            }
                            (KeyCode::Char('0'), KeyModifiers::NONE) => Some(Self::TpCenterCanvas),
                            (KeyCode::Char('1'), KeyModifiers::NONE) => {
                                Some(Self::SelectTab(MainTab::Requirements))
                            }
                            (KeyCode::Char('2'), KeyModifiers::NONE) => {
                                Some(Self::SelectTab(MainTab::TestPoints))
                            }
                            (KeyCode::Char('3'), KeyModifiers::NONE) => {
                                Some(Self::SelectTab(MainTab::Ai))
                            }
                            (KeyCode::Char('4'), KeyModifiers::NONE) => {
                                Some(Self::SelectTab(MainTab::Explore))
                            }
                            (KeyCode::Char('5'), KeyModifiers::NONE) => {
                                Some(Self::SelectTab(MainTab::MindMap))
                            }
                            (KeyCode::Char('s'), KeyModifiers::CONTROL)
                            | (KeyCode::Char('s'), KeyModifiers::NONE) => Some(Self::Save),
                            (KeyCode::Char('m'), KeyModifiers::NONE) => Some(Self::ModelPanelOpen),
                            _ => None,
                        };
                    }
                    LinkedMindMapMode::Readonly => match (event.code, event.modifiers) {
                        (KeyCode::Char('a'), KeyModifiers::NONE) => return Some(Self::TpAddChild),
                        (KeyCode::Char('e'), KeyModifiers::NONE) => {
                            return Some(Self::ReqLinkedEnterEdit);
                        }
                        (KeyCode::Char('0'), KeyModifiers::NONE) => {
                            return Some(Self::TpCenterCanvas);
                        }
                        _ => {}
                    },
                }
            }
            return match (event.code, event.modifiers) {
                (KeyCode::Tab, _) => Some(Self::FocusNextColumn),
                (KeyCode::BackTab, _) => Some(Self::FocusPrevColumn),
                // The linked test point list has no horizontal motion, so h/l
                // change panes there instead of reaching the tree commands.
                (KeyCode::Left, _) | (KeyCode::Char('h'), KeyModifiers::NONE)
                    if context.requirements_focus == RequirementsFocus::LinkedTestPoints =>
                {
                    Some(Self::FocusPrevColumn)
                }
                (KeyCode::Right, _) | (KeyCode::Char('l'), KeyModifiers::NONE)
                    if context.requirements_focus == RequirementsFocus::LinkedTestPoints =>
                {
                    Some(Self::FocusNextColumn)
                }
                (KeyCode::Left, _) | (KeyCode::Char('h'), KeyModifiers::NONE) => {
                    Some(Self::ReqTreeCollapse)
                }
                (KeyCode::Right, _) | (KeyCode::Char('l'), KeyModifiers::NONE) => {
                    Some(Self::ReqTreeExpand)
                }
                (KeyCode::Up, _) | (KeyCode::Char('k'), KeyModifiers::NONE) => Some(Self::MoveUp),
                (KeyCode::Down, _) | (KeyCode::Char('j'), KeyModifiers::NONE) => {
                    Some(Self::MoveDown)
                }
                (KeyCode::Char('n'), KeyModifiers::NONE)
                | (KeyCode::Char('n'), KeyModifiers::CONTROL) => Some(Self::ReqNewDocument),
                (KeyCode::Delete, _) | (KeyCode::Char('d'), KeyModifiers::NONE) => {
                    Some(Self::ReqDeleteDocument)
                }
                (KeyCode::Char('i'), KeyModifiers::NONE) => Some(Self::ReqFilterOverlay),
                (KeyCode::Char('f'), KeyModifiers::NONE) => Some(Self::ReqIssueFilter),
                (KeyCode::Enter, KeyModifiers::NONE) => Some(Self::ReqTreeActivate),
                (KeyCode::Char('o'), KeyModifiers::NONE) => Some(Self::ReqProjectScope),
                (KeyCode::Char('b'), KeyModifiers::NONE) => Some(Self::ReqProjectLink),
                (KeyCode::Char('g'), KeyModifiers::NONE) => Some(Self::ReqGroupToggle),
                (KeyCode::Char('H'), KeyModifiers::SHIFT | KeyModifiers::NONE) => {
                    Some(Self::ReqCompletedToggle)
                }
                (KeyCode::Char(' '), KeyModifiers::NONE) => Some(Self::ReqActionMenu),
                (KeyCode::Char('I'), KeyModifiers::SHIFT) => Some(Self::ReqEditIteration),
                (KeyCode::Char('p'), KeyModifiers::NONE) => Some(Self::ReqEditPriority),
                (KeyCode::Char('R'), KeyModifiers::SHIFT | KeyModifiers::NONE) => {
                    Some(Self::ReqReloadStore)
                }
                (KeyCode::Char('1'), KeyModifiers::NONE) => {
                    Some(Self::SelectTab(MainTab::Requirements))
                }
                (KeyCode::Char('2'), KeyModifiers::NONE) => {
                    Some(Self::SelectTab(MainTab::TestPoints))
                }
                (KeyCode::Char('3'), KeyModifiers::NONE) => Some(Self::SelectTab(MainTab::Ai)),
                (KeyCode::Char('4'), KeyModifiers::NONE) => Some(Self::SelectTab(MainTab::Explore)),
                (KeyCode::Char('5'), KeyModifiers::NONE) => Some(Self::SelectTab(MainTab::MindMap)),
                (KeyCode::Char('s'), KeyModifiers::CONTROL) => Some(Self::Save),
                (KeyCode::Char('s'), KeyModifiers::NONE) => Some(Self::Save),
                (KeyCode::Char('m'), KeyModifiers::NONE) => Some(Self::ModelPanelOpen),
                (KeyCode::Esc, _) => Some(Self::ClearInputState),
                _ => None,
            };
        }

        // Test Points tab: 2D MindMap canvas + Linked Inspector + inline CRUD
        if context.active_tab == MainTab::TestPoints {
            if context.test_points_editing {
                return match (event.code, event.modifiers) {
                    (KeyCode::Esc, _) => Some(Self::TpCancelInsert),
                    (KeyCode::Enter, KeyModifiers::NONE) => Some(Self::TpExitInsert),
                    (KeyCode::Enter, KeyModifiers::SHIFT) => Some(Self::Insert('\n')),
                    (KeyCode::Char('s'), KeyModifiers::CONTROL) => Some(Self::Save),
                    (KeyCode::Left, _) => Some(Self::MoveLeft),
                    (KeyCode::Right, _) => Some(Self::MoveRight),
                    (KeyCode::Up, _) => Some(Self::MoveUp),
                    (KeyCode::Down, _) => Some(Self::MoveDown),
                    (KeyCode::Home, _) => Some(Self::MoveHome),
                    (KeyCode::End, _) => Some(Self::MoveEnd),
                    (KeyCode::Backspace, _) => Some(Self::Backspace),
                    (KeyCode::Delete, _) => Some(Self::Delete),
                    (KeyCode::Tab, _) => Some(Self::FocusNextColumn),
                    (KeyCode::BackTab, _) => Some(Self::FocusPrevColumn),
                    (KeyCode::Char(ch), modifiers)
                        if !ch.is_control()
                            && (modifiers.is_empty() || modifiers == KeyModifiers::SHIFT) =>
                    {
                        Some(Self::Insert(ch))
                    }
                    _ => None,
                };
            }
            if context.test_points_focus == TestPointsFocus::FeList {
                return match (event.code, event.modifiers) {
                    (KeyCode::Tab, _) => Some(Self::FocusNextColumn),
                    (KeyCode::BackTab, _) => Some(Self::FocusPrevColumn),
                    (KeyCode::Left, _) | (KeyCode::Char('h'), KeyModifiers::NONE) => {
                        Some(Self::FocusPrevColumn)
                    }
                    (KeyCode::Right, _)
                    | (KeyCode::Char('l'), KeyModifiers::NONE)
                    | (KeyCode::Enter, _) => Some(Self::FocusNextColumn),
                    (KeyCode::Up, _) | (KeyCode::Char('k'), KeyModifiers::NONE) => {
                        Some(Self::MoveUp)
                    }
                    (KeyCode::Down, _) | (KeyCode::Char('j'), KeyModifiers::NONE) => {
                        Some(Self::MoveDown)
                    }
                    (KeyCode::Char('/'), KeyModifiers::NONE) => Some(Self::TpFeSearchStart),
                    (KeyCode::Char('b'), KeyModifiers::NONE) => Some(Self::ToggleLeftPane),
                    (KeyCode::Char('f'), KeyModifiers::NONE) => Some(Self::TpReviewFilter),
                    (KeyCode::Char('z'), KeyModifiers::NONE) => Some(Self::TpToggleFullscreen),
                    (KeyCode::Char('0'), KeyModifiers::NONE) => Some(Self::TpCenterCanvas),
                    (KeyCode::Char('1'), KeyModifiers::NONE) => {
                        Some(Self::SelectTab(MainTab::Requirements))
                    }
                    (KeyCode::Char('2'), KeyModifiers::NONE) => {
                        Some(Self::SelectTab(MainTab::TestPoints))
                    }
                    (KeyCode::Char('3'), KeyModifiers::NONE) => Some(Self::SelectTab(MainTab::Ai)),
                    (KeyCode::Char('4'), KeyModifiers::NONE) => {
                        Some(Self::SelectTab(MainTab::Explore))
                    }
                    (KeyCode::Char('5'), KeyModifiers::NONE) => {
                        Some(Self::SelectTab(MainTab::MindMap))
                    }
                    (KeyCode::Char('s'), KeyModifiers::CONTROL) => Some(Self::Save),
                    (KeyCode::Char('s'), KeyModifiers::NONE) => Some(Self::Save),
                    (KeyCode::Char('m'), KeyModifiers::NONE) => Some(Self::ModelPanelOpen),
                    (KeyCode::Esc, _) => Some(Self::ClearInputState),
                    _ => None,
                };
            }
            return match (event.code, event.modifiers) {
                (KeyCode::PageUp, _) => Some(Self::PageUp),
                (KeyCode::PageDown, _) => Some(Self::PageDown),
                (KeyCode::Char('/'), KeyModifiers::NONE) => Some(Self::TpFeSearchStart),
                (KeyCode::Char('['), KeyModifiers::NONE) => Some(Self::TpStepScenario(-1)),
                (KeyCode::Char(']'), KeyModifiers::NONE) => Some(Self::TpStepScenario(1)),
                (KeyCode::Home, _) if context.test_points_focus == TestPointsFocus::Details => {
                    Some(Self::MoveHome)
                }
                (KeyCode::End, _) if context.test_points_focus == TestPointsFocus::Details => {
                    Some(Self::MoveEnd)
                }
                (KeyCode::Tab, _) => Some(Self::FocusNextColumn),
                (KeyCode::BackTab, _) => Some(Self::FocusPrevColumn),
                (KeyCode::Char('b'), KeyModifiers::NONE) => Some(Self::ToggleLeftPane),
                (KeyCode::Left, _) | (KeyCode::Char('h'), KeyModifiers::NONE)
                    if context.test_points_focus == TestPointsFocus::Excerpts =>
                {
                    Some(Self::FocusPrevColumn)
                }
                (KeyCode::Left, _) | (KeyCode::Char('h'), KeyModifiers::NONE) => {
                    Some(Self::MoveLeft)
                }
                (KeyCode::Right, _) | (KeyCode::Char('l'), KeyModifiers::NONE)
                    if context.test_points_focus == TestPointsFocus::Excerpts =>
                {
                    Some(Self::FocusNextColumn)
                }
                (KeyCode::Right, _) | (KeyCode::Char('l'), KeyModifiers::NONE) => {
                    Some(Self::MoveRight)
                }
                (KeyCode::Up, _) | (KeyCode::Char('k'), KeyModifiers::NONE) => Some(Self::MoveUp),
                (KeyCode::Down, _) | (KeyCode::Char('j'), KeyModifiers::NONE) => {
                    Some(Self::MoveDown)
                }
                (KeyCode::Char(' '), KeyModifiers::NONE) => Some(Self::TpToggleCollapse),
                (KeyCode::Char('C'), KeyModifiers::SHIFT | KeyModifiers::NONE) => {
                    Some(Self::TpCollapseAll)
                }
                (KeyCode::Char('E'), KeyModifiers::SHIFT | KeyModifiers::NONE) => {
                    Some(Self::TpExpandAll)
                }
                (KeyCode::Enter, _) if context.test_points_focus == TestPointsFocus::Excerpts => {
                    Some(Self::TpFollowExcerpt)
                }
                (KeyCode::Char('i'), KeyModifiers::NONE)
                | (KeyCode::Char('e'), KeyModifiers::NONE)
                | (KeyCode::Enter, _)
                    if context.test_points_focus == TestPointsFocus::Details =>
                {
                    Some(Self::TpEnterInsert)
                }
                (KeyCode::Char('i'), KeyModifiers::NONE)
                | (KeyCode::Char('e'), KeyModifiers::NONE)
                | (KeyCode::Enter, _) => Some(Self::TpInlineEdit),
                (KeyCode::Char('a'), KeyModifiers::NONE) => Some(Self::TpAddChild),
                (KeyCode::Char('n'), KeyModifiers::NONE)
                | (KeyCode::Char('O'), KeyModifiers::NONE | KeyModifiers::SHIFT) => {
                    Some(Self::TpAddSibling)
                }
                (KeyCode::Char('d'), KeyModifiers::NONE)
                | (KeyCode::Delete, KeyModifiers::NONE) => Some(Self::TpDeleteNode),
                (KeyCode::Char('u'), KeyModifiers::NONE) => Some(Self::TpUndo),
                (KeyCode::Char('r'), KeyModifiers::CONTROL) => Some(Self::TpRedo),
                (KeyCode::Char('g'), KeyModifiers::NONE) => Some(Self::TpGenerateFeature),
                (KeyCode::Char('S'), KeyModifiers::NONE | KeyModifiers::SHIFT) => {
                    Some(Self::TpSyncFromFeatures)
                }
                (KeyCode::Char('r'), KeyModifiers::NONE) => Some(Self::TpRunTestPoint),
                (KeyCode::Char('o'), KeyModifiers::NONE) => Some(Self::TpFollowScenario),
                (KeyCode::Char('f'), KeyModifiers::NONE) => Some(Self::TpReviewFilter),
                (KeyCode::Char('z'), KeyModifiers::NONE) => Some(Self::TpToggleFullscreen),
                (KeyCode::Char('0'), KeyModifiers::NONE) => Some(Self::TpCenterCanvas),
                (KeyCode::Char('1'), KeyModifiers::NONE) => {
                    Some(Self::SelectTab(MainTab::Requirements))
                }
                (KeyCode::Char('2'), KeyModifiers::NONE) => {
                    Some(Self::SelectTab(MainTab::TestPoints))
                }
                (KeyCode::Char('3'), KeyModifiers::NONE) => Some(Self::SelectTab(MainTab::Ai)),
                (KeyCode::Char('4'), KeyModifiers::NONE) => Some(Self::SelectTab(MainTab::Explore)),
                (KeyCode::Char('5'), KeyModifiers::NONE) => Some(Self::SelectTab(MainTab::MindMap)),
                (KeyCode::Char('s'), KeyModifiers::NONE) => Some(Self::Save),
                (KeyCode::Char('m'), KeyModifiers::NONE) => Some(Self::ModelPanelOpen),
                (KeyCode::Esc, _) => Some(Self::ClearInputState),
                _ => None,
            };
        }

        // Explore tab: three-column navigation
        if context.active_tab == MainTab::Explore && !context.explore_edit_mode {
            return match (event.code, event.modifiers) {
                (KeyCode::Tab, _) => Some(Self::FocusNextColumn),
                (KeyCode::BackTab, _) => Some(Self::FocusPrevColumn),
                (KeyCode::Left, _) => Some(Self::ExploreLeft),
                (KeyCode::Right, _) => Some(Self::ExploreRight),
                (KeyCode::Up, _) | (KeyCode::Char('k'), KeyModifiers::NONE) => Some(Self::MoveUp),
                (KeyCode::Down, _) | (KeyCode::Char('j'), KeyModifiers::NONE) => {
                    Some(Self::MoveDown)
                }
                (KeyCode::Char('h'), KeyModifiers::NONE) => Some(Self::ExploreLeft),
                (KeyCode::Char('l'), KeyModifiers::NONE) => Some(Self::ExploreRight),
                (KeyCode::Home, _) => Some(Self::MoveHome),
                (KeyCode::End, _) => Some(Self::MoveEnd),
                (KeyCode::PageUp, _) => Some(Self::ExploreDetailScrollUp),
                (KeyCode::PageDown, _) => Some(Self::ExploreDetailScrollDown),
                (KeyCode::Char('['), KeyModifiers::NONE) => Some(Self::ExploreRunOlder),
                (KeyCode::Char(']'), KeyModifiers::NONE) => Some(Self::ExploreRunNewer),
                (KeyCode::Char('H'), KeyModifiers::SHIFT | KeyModifiers::NONE) => {
                    Some(Self::ExploreRunMenu)
                }
                (KeyCode::Enter, _) => Some(Self::ExploreDetailEnter),
                (KeyCode::Char(n @ '1'..='7'), KeyModifiers::ALT) => {
                    Some(Self::ExploreDetailSection(n as u8 - b'1'))
                }
                (KeyCode::Char(' '), KeyModifiers::NONE) => Some(Self::ExploreDetailToggle),
                (KeyCode::Char('r'), KeyModifiers::NONE) => Some(Self::RunScenario),
                (KeyCode::Char('R'), KeyModifiers::SHIFT | KeyModifiers::NONE) => {
                    Some(Self::RerunFailed)
                }
                (KeyCode::Char('x'), KeyModifiers::NONE) => Some(Self::StopRun),
                (KeyCode::Char('d'), KeyModifiers::NONE) => Some(Self::ExploreToggleDetails),
                (KeyCode::Char('p'), KeyModifiers::NONE) => Some(Self::ToggleInspectorPlaintext),
                (KeyCode::Char('o'), KeyModifiers::NONE) => Some(Self::ExploreOpenExternal),
                (KeyCode::Char('y'), KeyModifiers::NONE) => Some(Self::ExploreCopyPath),
                (KeyCode::Char('Y'), KeyModifiers::SHIFT | KeyModifiers::NONE) => {
                    Some(Self::ExploreCopyCurl)
                }
                (KeyCode::Char('C'), KeyModifiers::SHIFT | KeyModifiers::NONE) => {
                    Some(Self::ExploreCopyFailureReport)
                }
                (KeyCode::Char('f'), KeyModifiers::NONE) => Some(Self::ExploreCycleStatusFilter),
                (KeyCode::Char('a'), KeyModifiers::NONE) => Some(Self::AiSuggest),
                (KeyCode::Char('e'), KeyModifiers::NONE) => Some(Self::EnterEdit),
                (KeyCode::Char('1'), KeyModifiers::NONE) => {
                    Some(Self::SelectTab(MainTab::Requirements))
                }
                (KeyCode::Char('2'), KeyModifiers::NONE) => {
                    Some(Self::SelectTab(MainTab::TestPoints))
                }
                (KeyCode::Char('3'), KeyModifiers::NONE) => Some(Self::SelectTab(MainTab::Ai)),
                (KeyCode::Char('4'), KeyModifiers::NONE) => Some(Self::SelectTab(MainTab::Explore)),
                (KeyCode::Char('5'), KeyModifiers::NONE) => Some(Self::SelectTab(MainTab::MindMap)),
                (KeyCode::Char('s'), KeyModifiers::NONE) => Some(Self::Save),
                (KeyCode::Char('m'), KeyModifiers::NONE) => Some(Self::ModelPanelOpen),
                (KeyCode::Esc, _) => Some(Self::ClearInputState),
                _ => None,
            };
        }

        // `@` mention popup active — intercept unmodified navigation/select/dismiss
        // so chords such as Shift+Enter still fall through to newline insertion.
        if context.mention_popup_active {
            let action = match (event.code, event.modifiers) {
                (KeyCode::Up, KeyModifiers::NONE) => Some(Self::AiMentionPrev),
                (KeyCode::Down, KeyModifiers::NONE) => Some(Self::AiMentionNext),
                (KeyCode::Enter, KeyModifiers::NONE) | (KeyCode::Tab, KeyModifiers::NONE) => {
                    Some(Self::AiMentionSelect)
                }
                (KeyCode::Esc, KeyModifiers::NONE) => Some(Self::AiMentionDismiss),
                _ => None,
            };
            if action.is_some() {
                return action;
            }
        }

        // Slash suggestion popup active — intercept navigation/select/dismiss
        if context.slash_suggestion_active {
            let action = match (event.code, event.modifiers) {
                (KeyCode::Up, _) => Some(Self::AiSlashPrev),
                (KeyCode::Down, _) => Some(Self::AiSlashNext),
                (KeyCode::Enter, _) => Some(Self::AiSlashSelect),
                (KeyCode::Tab, _) => Some(Self::AiSlashSelect),
                (KeyCode::Esc, _) => Some(Self::AiSlashDismiss),
                _ => None,
            };
            if action.is_some() {
                return action;
            }
            // Fall through to normal AI tab focused handling
        }

        // Both chat surfaces share focused text input; Esc blurs without clearing.
        if context.active_tab == MainTab::Ai
            || (context.active_tab == MainTab::MindMap
                && context.mindmap_focus == MindMapFocus::AiPanel
                && context.ai_input_focused)
        {
            return match (event.code, event.modifiers) {
                (KeyCode::Enter, modifiers)
                    if modifiers.contains(KeyModifiers::ALT)
                        || modifiers.contains(KeyModifiers::CONTROL) =>
                {
                    Some(Self::AiSendImmediately)
                }
                (KeyCode::Enter, KeyModifiers::SHIFT)
                | (KeyCode::Char('j'), KeyModifiers::CONTROL) => Some(Self::AiNewline),
                (KeyCode::Enter, _) => Some(Self::AiSendMessage),
                (KeyCode::Tab, KeyModifiers::NONE) if context.active_tab == MainTab::Ai => {
                    Some(Self::AiFocusCycleNext)
                }
                (KeyCode::BackTab, _) if context.active_tab == MainTab::Ai => {
                    Some(Self::AiFocusCyclePrev)
                }
                // Editing chords precede the generic Backspace/Delete/arrow
                // arms below; terminals that send raw control bytes are
                // accepted alongside the named chords.
                (KeyCode::Char('a'), KeyModifiers::CONTROL) | (KeyCode::Char('\u{1}'), _) => {
                    Some(Self::AiSelectAll)
                }
                (KeyCode::Char('z'), KeyModifiers::CONTROL) | (KeyCode::Char('\u{1a}'), _) => {
                    Some(Self::AiUndo)
                }
                (KeyCode::Char('y'), KeyModifiers::CONTROL) => Some(Self::AiRedo),
                (KeyCode::Char('z' | 'Z'), modifiers)
                    if modifiers.contains(KeyModifiers::CONTROL | KeyModifiers::SHIFT) =>
                {
                    Some(Self::AiRedo)
                }
                (KeyCode::Char('x'), KeyModifiers::CONTROL) | (KeyCode::Char('\u{18}'), _) => {
                    Some(Self::AiCut)
                }
                (KeyCode::Char('u'), KeyModifiers::CONTROL) | (KeyCode::Char('\u{15}'), _) => {
                    Some(Self::AiDeleteToLineStart)
                }
                (KeyCode::Char('w'), KeyModifiers::CONTROL) | (KeyCode::Char('\u{17}'), _) => {
                    Some(Self::AiBackspaceWord)
                }
                (KeyCode::Backspace, modifiers) if modifiers.contains(KeyModifiers::CONTROL) => {
                    Some(Self::AiBackspaceWord)
                }
                (KeyCode::Delete, modifiers) if modifiers.contains(KeyModifiers::CONTROL) => {
                    Some(Self::AiDeleteWord)
                }
                (KeyCode::Insert, modifiers) if modifiers.contains(KeyModifiers::CONTROL) => {
                    Some(Self::CopySelection)
                }
                (KeyCode::Insert, modifiers) if modifiers.contains(KeyModifiers::SHIFT) => {
                    Some(Self::AiClipboardPaste)
                }
                (KeyCode::Char('v' | 'V'), modifiers)
                    if modifiers.contains(KeyModifiers::CONTROL | KeyModifiers::SHIFT) =>
                {
                    Some(Self::AiClipboardPaste)
                }
                (KeyCode::Left, modifiers)
                    if modifiers.contains(KeyModifiers::CONTROL | KeyModifiers::SHIFT) =>
                {
                    Some(Self::AiSelectWordLeft)
                }
                (KeyCode::Right, modifiers)
                    if modifiers.contains(KeyModifiers::CONTROL | KeyModifiers::SHIFT) =>
                {
                    Some(Self::AiSelectWordRight)
                }
                (KeyCode::Left, modifiers) if modifiers.contains(KeyModifiers::CONTROL) => {
                    Some(Self::AiCursorWordLeft)
                }
                (KeyCode::Right, modifiers) if modifiers.contains(KeyModifiers::CONTROL) => {
                    Some(Self::AiCursorWordRight)
                }
                (KeyCode::Backspace, _) => Some(Self::AiBackspace),
                (KeyCode::Delete, _) => Some(Self::AiDelete),
                (KeyCode::Up, KeyModifiers::ALT) => Some(Self::AiScrollUp),
                (KeyCode::Down, KeyModifiers::ALT) => Some(Self::AiScrollDown),
                (KeyCode::Left, KeyModifiers::ALT) => Some(Self::AiScrollLeft),
                (KeyCode::Right, KeyModifiers::ALT) => Some(Self::AiScrollRight),
                (KeyCode::Left, modifiers) if modifiers.contains(KeyModifiers::SHIFT) => {
                    Some(Self::AiSelectLeft)
                }
                (KeyCode::Right, modifiers) if modifiers.contains(KeyModifiers::SHIFT) => {
                    Some(Self::AiSelectRight)
                }
                (KeyCode::Up, modifiers) if modifiers.contains(KeyModifiers::SHIFT) => {
                    Some(Self::AiSelectUp)
                }
                (KeyCode::Down, modifiers) if modifiers.contains(KeyModifiers::SHIFT) => {
                    Some(Self::AiSelectDown)
                }
                (KeyCode::Up, _) => Some(Self::AiCursorUp),
                (KeyCode::Down, _) => Some(Self::AiCursorDown),
                (KeyCode::Left, _) => Some(Self::AiCursorLeft),
                (KeyCode::Right, _) => Some(Self::AiCursorRight),
                (KeyCode::Esc, _) if context.ai_status_waiting => Some(Self::AiBlurInput),
                (KeyCode::Esc, _) => Some(Self::AiBlurInput),
                (KeyCode::PageUp, _) => Some(Self::AiPageUp),
                (KeyCode::PageDown, _) => Some(Self::AiPageDown),
                (KeyCode::Char('k'), KeyModifiers::CONTROL) => Some(Self::AiScrollUp),
                (KeyCode::Home, KeyModifiers::CONTROL) => Some(Self::AiScrollTop),
                (KeyCode::End, KeyModifiers::CONTROL) => Some(Self::AiScrollBottom),
                (KeyCode::Home, modifiers) if modifiers.contains(KeyModifiers::SHIFT) => {
                    Some(Self::AiSelectHome)
                }
                (KeyCode::End, modifiers) if modifiers.contains(KeyModifiers::SHIFT) => {
                    Some(Self::AiSelectEnd)
                }
                (KeyCode::Home, _) => Some(Self::AiCursorHome),
                (KeyCode::End, _) => Some(Self::AiCursorEnd),
                // Windows Terminal consumes Ctrl+V and forwards nothing when the
                // clipboard holds only a bitmap, so Alt+V reads it directly.
                (KeyCode::Char('v'), KeyModifiers::CONTROL | KeyModifiers::ALT) => {
                    Some(Self::AiClipboardPaste)
                }
                (KeyCode::Char('c'), modifiers)
                    if modifiers.contains(KeyModifiers::CONTROL | KeyModifiers::SHIFT) =>
                {
                    Some(Self::CopySelection)
                }
                (KeyCode::Char('r'), KeyModifiers::CONTROL) => Some(Self::AiHistorySearchOpen),
                (KeyCode::Char('o'), KeyModifiers::CONTROL) => Some(Self::AiComposerEditorOpen),
                (KeyCode::Char(ch), modifiers)
                    if !ch.is_control()
                        && (modifiers.is_empty() || modifiers == KeyModifiers::SHIFT) =>
                {
                    Some(Self::AiSendChar(ch))
                }
                _ => None,
            };
        }

        // MindMap tab: tree navigation (stages 1 & 2)
        if context.active_tab == MainTab::MindMap
            && context.mindmap_focus == MindMapFocus::Main
            && matches!(
                context.view_stage,
                ViewStage::TreeOnly | ViewStage::TreeAndEditor
            )
        {
            return match (event.code, event.modifiers) {
                (KeyCode::Up, KeyModifiers::SHIFT) => Some(Self::TreeSiblingPrev),
                (KeyCode::Down, KeyModifiers::SHIFT) => Some(Self::TreeSiblingNext),
                (KeyCode::Char('K'), KeyModifiers::SHIFT)
                | (KeyCode::Char('K'), KeyModifiers::NONE) => Some(Self::TreeSiblingPrev),
                (KeyCode::Char('J'), KeyModifiers::SHIFT)
                | (KeyCode::Char('J'), KeyModifiers::NONE) => Some(Self::TreeSiblingNext),
                (KeyCode::Up, _) | (KeyCode::Char('k'), KeyModifiers::NONE) => Some(Self::TreeUp),
                (KeyCode::Down, _) | (KeyCode::Char('j'), KeyModifiers::NONE) => {
                    Some(Self::TreeDown)
                }
                (KeyCode::Left, _) | (KeyCode::Char('h'), KeyModifiers::NONE) => {
                    Some(Self::TreeCollapse)
                }
                (KeyCode::Right, _) | (KeyCode::Char('l'), KeyModifiers::NONE) => {
                    Some(Self::TreeExpand)
                }
                (KeyCode::Char(' '), _) => Some(Self::TreeToggle),
                (KeyCode::Home, _) => Some(Self::TreeHome),
                (KeyCode::End, _) => Some(Self::TreeEnd),
                (KeyCode::Char('['), _) => Some(Self::TreeLocationPrev),
                (KeyCode::Char(']'), _) => Some(Self::TreeLocationNext),
                (KeyCode::Enter, _) if context.mindmap_ai_panel_visible => {
                    Some(Self::MindMapFocusAiPanel)
                }
                (KeyCode::Char('1'), KeyModifiers::NONE) => {
                    Some(Self::SelectTab(MainTab::Requirements))
                }
                (KeyCode::Char('2'), KeyModifiers::NONE) => {
                    Some(Self::SelectTab(MainTab::TestPoints))
                }
                (KeyCode::Char('3'), KeyModifiers::NONE) => Some(Self::SelectTab(MainTab::Ai)),
                (KeyCode::Char('4'), KeyModifiers::NONE) => Some(Self::SelectTab(MainTab::Explore)),
                (KeyCode::Char('5'), KeyModifiers::NONE) => Some(Self::SelectTab(MainTab::MindMap)),
                (KeyCode::Char('s'), KeyModifiers::NONE) => Some(Self::Save),
                (KeyCode::Char('e'), KeyModifiers::NONE) => Some(Self::MindMapOpenInExplore),
                (KeyCode::Char('a'), KeyModifiers::NONE) => Some(Self::MindMapSendToAi),
                (KeyCode::Char('p'), KeyModifiers::NONE) => Some(Self::ToggleMindMapAiPanel),
                (KeyCode::Char('o'), _) => Some(Self::ToggleScenarioDropdown),
                (KeyCode::Char('m'), KeyModifiers::NONE) => Some(Self::ModelPanelOpen),
                (KeyCode::Esc, _) => Some(Self::ClearInputState),
                _ => None,
            };
        }

        // Default: editor (stage 3) and global keys
        match (event.code, event.modifiers) {
            (KeyCode::Char('u'), KeyModifiers::NONE) => Some(Self::Undo),
            (KeyCode::Char('1'), KeyModifiers::NONE) => {
                Some(Self::SelectTab(MainTab::Requirements))
            }
            (KeyCode::Char('2'), KeyModifiers::NONE) => Some(Self::SelectTab(MainTab::TestPoints)),
            (KeyCode::Char('3'), KeyModifiers::NONE) => Some(Self::SelectTab(MainTab::Ai)),
            (KeyCode::Char('4'), KeyModifiers::NONE) => Some(Self::SelectTab(MainTab::Explore)),
            (KeyCode::Char('5'), KeyModifiers::NONE) => Some(Self::SelectTab(MainTab::MindMap)),
            (KeyCode::Char('s'), KeyModifiers::NONE) => Some(Self::Save),
            (KeyCode::Char('s'), KeyModifiers::CONTROL) => Some(Self::Save),
            (KeyCode::Char('m'), KeyModifiers::NONE) => Some(Self::ModelPanelOpen),
            (KeyCode::Char('\x1c'), _) => Some(Self::ToggleMindMapAiPanel),
            (KeyCode::Char('r'), KeyModifiers::CONTROL) => Some(Self::Redo),
            (KeyCode::F(5), _) => Some(Self::RunBackground),
            (KeyCode::Char('n'), KeyModifiers::CONTROL) => Some(Self::NewScenario),
            (KeyCode::Char('g'), KeyModifiers::CONTROL) => Some(Self::SwitchKeyword("Given")),
            (KeyCode::Char('t'), KeyModifiers::CONTROL) => Some(Self::SwitchKeyword("Then")),
            (KeyCode::Char('a'), KeyModifiers::CONTROL) => Some(Self::SwitchKeyword("And")),
            (KeyCode::Char('/'), KeyModifiers::CONTROL)
            | (KeyCode::Char('7'), KeyModifiers::CONTROL)
            | (KeyCode::Char('_'), KeyModifiers::CONTROL) => Some(Self::Undo),
            (KeyCode::Char('-' | '_'), modifiers)
                if modifiers == (KeyModifiers::CONTROL | KeyModifiers::SHIFT) =>
            {
                Some(Self::Undo)
            }
            (KeyCode::Char('y'), KeyModifiers::CONTROL)
            | (KeyCode::Char('Y'), KeyModifiers::CONTROL) => Some(Self::Redo),
            (KeyCode::Char(' '), KeyModifiers::NONE)
                if (context.active_tab == MainTab::MindMap
                    && context.view_stage == ViewStage::EditorAndPanel)
                    || (context.active_tab == MainTab::Explore && context.explore_edit_mode) =>
            {
                Some(Self::ToggleScenarioFold)
            }
            (KeyCode::Char(' '), KeyModifiers::CONTROL)
            | (KeyCode::Null, KeyModifiers::CONTROL)
                if (context.active_tab == MainTab::MindMap
                    && context.view_stage == ViewStage::EditorAndPanel)
                    || (context.active_tab == MainTab::Explore && context.explore_edit_mode) =>
            {
                Some(Self::FoldAllScenarios)
            }
            (KeyCode::Enter, _) | (KeyCode::Char('i'), KeyModifiers::NONE)
                if (context.active_tab == MainTab::MindMap
                    && context.view_stage == ViewStage::EditorAndPanel)
                    || (context.active_tab == MainTab::Explore && context.explore_edit_mode) =>
            {
                Some(Self::ActivateStepInput)
            }
            (KeyCode::Esc, _) => Some(Self::ClearInputState),
            (KeyCode::Up, KeyModifiers::CONTROL) | (KeyCode::Char('k'), KeyModifiers::CONTROL) => {
                Some(Self::MoveStepUp)
            }
            (KeyCode::Down, KeyModifiers::CONTROL)
            | (KeyCode::Char('j'), KeyModifiers::CONTROL) => Some(Self::MoveStepDown),
            (KeyCode::Up, KeyModifiers::SHIFT) => Some(Self::MoveSiblingUp),
            (KeyCode::Down, KeyModifiers::SHIFT) => Some(Self::MoveSiblingDown),
            (KeyCode::Char('K'), KeyModifiers::SHIFT)
            | (KeyCode::Char('K'), KeyModifiers::NONE) => Some(Self::MoveSiblingUp),
            (KeyCode::Char('J'), KeyModifiers::SHIFT)
            | (KeyCode::Char('J'), KeyModifiers::NONE) => Some(Self::MoveSiblingDown),
            (KeyCode::Up, _) => Some(Self::MoveUp),
            (KeyCode::Down, _) => Some(Self::MoveDown),
            (KeyCode::Left, _) => Some(Self::MoveLeft),
            (KeyCode::Right, _) => Some(Self::MoveRight),
            (KeyCode::Char('h'), KeyModifiers::NONE) => Some(Self::MoveLeft),
            (KeyCode::Char('j'), KeyModifiers::NONE) => Some(Self::MoveDown),
            (KeyCode::Char('k'), KeyModifiers::NONE) => Some(Self::MoveUp),
            (KeyCode::Char('l'), KeyModifiers::NONE) => Some(Self::MoveRight),
            (KeyCode::Char('o'), KeyModifiers::NONE) => Some(Self::InsertStepBelow),
            (KeyCode::Char('O'), KeyModifiers::SHIFT)
            | (KeyCode::Char('O'), KeyModifiers::NONE) => Some(Self::InsertStepAbove),
            (KeyCode::Char('p'), KeyModifiers::NONE) => Some(Self::PasteStep),
            (KeyCode::Char('d'), KeyModifiers::NONE) => Some(Self::PendingChar('d')),
            (KeyCode::Char('y'), KeyModifiers::NONE) => Some(Self::PendingChar('y')),
            (KeyCode::Home, _) => Some(Self::MoveHome),
            (KeyCode::End, _) => Some(Self::MoveEnd),
            (KeyCode::PageUp, _) => Some(Self::PageUp),
            (KeyCode::PageDown, _) => Some(Self::PageDown),
            _ => None,
        }
    }
}

/// Whether the global two-key pane-navigation prefix may consume this key.
/// Modal branches return earlier in [`Action::from_key_event`]; these checks
/// cover the remaining text editors whose input must win over pane movement.
fn modal_context(context: KeyContext) -> bool {
    context.external_change_prompt_active
        || context.agent_change_prompt_active
        || context.acp_permission_pending
        || context.quit_pending_confirm
        || context.ai_interrupt_confirm
        || context.auth_panel_active
        || context.model_panel_active
        || context.session_panel_active
        || context.agent_profile_panel_active
        || context.approval_panel_active
        || context.scenario_dropdown_open
        || context.change_summary_visible
        || context.requirements_overlay_active
        || context.generation_scope_prompt_active
        || context.step_keyword_picker_active
        || context.project_switch_active
        || context.history_search_active
        || context.composer_editor_active
}

fn pane_navigation_allowed(context: KeyContext) -> bool {
    let ai_prompt_active = context.ai_input_focused
        && (context.active_tab == MainTab::Ai
            || (context.active_tab == MainTab::MindMap
                && context.mindmap_focus == MindMapFocus::AiPanel));
    if context.step_input_active || ai_prompt_active {
        return false;
    }
    if context.active_tab == MainTab::Requirements
        && matches!(
            context.requirements_editor_mode,
            RequirementsEditorMode::Insert
                | RequirementsEditorMode::VisualChar
                | RequirementsEditorMode::VisualLine
        )
    {
        return false;
    }
    if context.active_tab == MainTab::Requirements
        && context.requirements_focus == RequirementsFocus::LinkedTestPoints
        && context.requirements_linked_mode == LinkedMindMapMode::InlineEdit
    {
        return false;
    }
    !(context.active_tab == MainTab::TestPoints && context.test_points_editing)
}

#[cfg(test)]
mod tests {
    use super::{Action, KeyContext};
    use crate::app::{MainTab, MindMapFocus, ViewStage};
    use crate::authoring_tab::RequirementsFocus;
    use crate::test_points_tab::TestPointsFocus;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    #[test]
    fn test_point_insert_preserves_every_printable_command_character() {
        let context = KeyContext {
            active_tab: MainTab::TestPoints,
            test_points_focus: TestPointsFocus::Details,
            test_points_editing: true,
            ..requirements_tree_context()
        };
        for ch in (32u8..=126).map(char::from).chain("中文🙂é".chars()) {
            for modifiers in [KeyModifiers::NONE, KeyModifiers::SHIFT] {
                assert_eq!(
                    Action::from_key_event(KeyEvent::new(KeyCode::Char(ch), modifiers), context),
                    Some(Action::Insert(ch)),
                    "{ch:?}"
                );
            }
        }
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), context),
            Some(Action::TpCancelInsert)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL),
                context
            ),
            Some(Action::Save)
        );
        let normal = KeyContext {
            test_points_editing: false,
            ..context
        };
        for key in [KeyCode::Enter, KeyCode::Char('i')] {
            assert_eq!(
                Action::from_key_event(KeyEvent::new(key, KeyModifiers::NONE), normal),
                Some(Action::TpEnterInsert)
            );
        }
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
                normal
            ),
            Some(Action::TpAddChild)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE),
                normal
            ),
            Some(Action::TpGenerateFeature)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE),
                normal
            ),
            Some(Action::TpToggleFullscreen)
        );
    }

    #[test]
    fn unbound_uppercase_navigation_letters_fall_back_to_lowercase() {
        // Chat browse mode binds lowercase h/j/k/l but leaves H/J/K/L
        // unbound: Caps Lock or a stray Shift used to be a silent no-op.
        let context = KeyContext {
            active_tab: MainTab::Ai,
            ai_input_focused: false,
            ai_sidebar_visible: false,
            ..requirements_tree_context()
        };
        for modifiers in [KeyModifiers::NONE, KeyModifiers::SHIFT] {
            assert_eq!(
                Action::from_key_event(KeyEvent::new(KeyCode::Char('J'), modifiers), context),
                Some(Action::AiScrollDown),
                "a Caps-Locked j must still scroll down"
            );
            assert_eq!(
                Action::from_key_event(KeyEvent::new(KeyCode::Char('K'), modifiers), context),
                Some(Action::AiScrollUp)
            );
            assert_eq!(
                Action::from_key_event(KeyEvent::new(KeyCode::Char('H'), modifiers), context),
                Some(Action::AiScrollLeft)
            );
            assert_eq!(
                Action::from_key_event(KeyEvent::new(KeyCode::Char('L'), modifiers), context),
                Some(Action::AiScrollRight)
            );
        }

        // G keeps its independent "scroll to bottom" meaning and never falls
        // back to the `g` chord prefix.
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('G'), KeyModifiers::NONE),
                context
            ),
            Some(Action::AiScrollBottom)
        );

        // Modifier combinations other than plain/Shift stay untouched.
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('J'), KeyModifiers::CONTROL),
                context
            ),
            None
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('J'), KeyModifiers::ALT),
                context
            ),
            None
        );

        // Where J/K already have an independent binding (MindMap sibling
        // navigation) the uppercase command wins over the lowercase fallback.
        let mindmap = KeyContext {
            active_tab: MainTab::MindMap,
            mindmap_focus: MindMapFocus::Main,
            view_stage: ViewStage::TreeOnly,
            ..requirements_tree_context()
        };
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('J'), KeyModifiers::NONE),
                mindmap
            ),
            Some(Action::TreeSiblingNext)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('K'), KeyModifiers::SHIFT),
                mindmap
            ),
            Some(Action::TreeSiblingPrev)
        );
    }

    #[test]
    fn model_form_keeps_jk_and_arrows_edit_without_modifier_text_leaks() {
        let context = KeyContext {
            model_panel_active: true,
            model_panel_adding: true,
            ..requirements_tree_context()
        };
        for ch in ['j', 'k', '中', '🙂'] {
            assert_eq!(
                Action::from_key_event(
                    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE),
                    context
                ),
                Some(Action::ModelPanelFormInsert(ch))
            );
        }
        for code in [
            KeyCode::Left,
            KeyCode::Right,
            KeyCode::Home,
            KeyCode::End,
            KeyCode::Delete,
        ] {
            assert_eq!(
                Action::from_key_event(KeyEvent::new(code, KeyModifiers::NONE), context),
                Some(Action::ModelPanelFormCursor(code))
            );
        }
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL),
                context
            ),
            None
        );
    }

    #[test]
    fn chat_normal_scrolls_with_vim_and_arrows_instead_of_switching_agents() {
        for tab in [MainTab::Ai, MainTab::MindMap] {
            let context = chat_context(tab, MindMapFocus::AiPanel, false);
            for (keys, expected) in [
                ([KeyCode::Char('j'), KeyCode::Down], Action::AiScrollDown),
                ([KeyCode::Char('k'), KeyCode::Up], Action::AiScrollUp),
                ([KeyCode::Char('h'), KeyCode::Left], Action::AiScrollLeft),
                ([KeyCode::Char('l'), KeyCode::Right], Action::AiScrollRight),
                ([KeyCode::Char('i'), KeyCode::Enter], Action::AiFocusInput),
                (
                    [KeyCode::Char('G'), KeyCode::Char('G')],
                    Action::AiScrollBottom,
                ),
            ] {
                for key in keys {
                    assert_eq!(
                        Action::from_key_event(KeyEvent::new(key, KeyModifiers::NONE), context),
                        Some(expected.clone())
                    );
                }
            }
            let pending = KeyContext {
                pending_char: Some('g'),
                ..context
            };
            assert_eq!(
                Action::from_key_event(
                    KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE),
                    pending
                ),
                Some(Action::AiScrollTop)
            );
        }
        let context = chat_context(MainTab::Ai, MindMapFocus::Main, false);
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char(']'), KeyModifiers::NONE),
                context
            ),
            Some(Action::AgentNext)
        );
    }

    #[test]
    fn chat_half_page_and_sidebar_toggle_stay_in_browse_mode() {
        for tab in [MainTab::Ai, MainTab::MindMap] {
            let context = chat_context(tab, MindMapFocus::AiPanel, false);
            for (key, expected) in [
                (KeyCode::Char('d'), Action::AiHalfPageDown),
                (KeyCode::Char('u'), Action::AiHalfPageUp),
            ] {
                assert_eq!(
                    Action::from_key_event(KeyEvent::new(key, KeyModifiers::CONTROL), context),
                    Some(expected)
                );
            }
        }

        // Ctrl+G toggles the left pane on every main tab, including while
        // typing in the AI composer. A bare `b` stays available to the surface.
        let ai = chat_context(MainTab::Ai, MindMapFocus::Main, false);
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL), ai),
            Some(Action::ToggleLeftPane)
        );
        // Raw-mode input can surface Ctrl+G as BEL.
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('\u{7}'), KeyModifiers::NONE),
                ai
            ),
            Some(Action::ToggleLeftPane)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::NONE), ai),
            None
        );
        let mindmap = chat_context(MainTab::MindMap, MindMapFocus::AiPanel, false);
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL),
                mindmap
            ),
            Some(Action::ToggleLeftPane)
        );

        // Typing keeps `b` literal, while Ctrl+G still toggles the sidebar.
        let input = chat_context(MainTab::Ai, MindMapFocus::Main, true);
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::NONE), input),
            Some(Action::AiSendChar('b'))
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL),
                input
            ),
            Some(Action::ToggleLeftPane)
        );
    }

    #[test]
    fn focused_chat_sidebar_navigates_conversations_instead_of_scrolling() {
        let context = KeyContext {
            ai_sidebar_focused: true,
            ai_sidebar_visible: true,
            ..chat_context(MainTab::Ai, MindMapFocus::Main, false)
        };
        for (key, expected) in [
            (KeyCode::Down, Action::AiSidebarNext),
            (KeyCode::Char('j'), Action::AiSidebarNext),
            (KeyCode::Up, Action::AiSidebarPrev),
            (KeyCode::Char('k'), Action::AiSidebarPrev),
            (KeyCode::Left, Action::AiSidebarCollapse),
            (KeyCode::Char('h'), Action::AiSidebarCollapse),
            (KeyCode::Right, Action::AiSidebarExpand),
            (KeyCode::Char('l'), Action::AiSidebarExpand),
            (KeyCode::Char(' '), Action::AiSidebarToggleFocus),
            (KeyCode::Enter, Action::AiSidebarActivate),
            (KeyCode::Char('i'), Action::AiFocusInput),
            (KeyCode::Esc, Action::RequestQuit),
            (KeyCode::Char('['), Action::AgentPrev),
            (KeyCode::Char(']'), Action::AgentNext),
        ] {
            assert_eq!(
                Action::from_key_event(KeyEvent::new(key, KeyModifiers::NONE), context),
                Some(expected),
                "{key:?}"
            );
        }
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
                context
            ),
            Some(Action::AgentToggleSettle)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL),
                context
            ),
            Some(Action::ToggleLeftPane)
        );
    }

    #[test]
    fn test_blurred_chat_h_and_left_enter_visible_sidebar_or_scroll_left() {
        let h = KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE);
        let left = KeyEvent::new(KeyCode::Left, KeyModifiers::NONE);
        for (tab, visible, expected) in [
            (MainTab::Ai, true, Action::FocusPrevColumn),
            (MainTab::Ai, false, Action::AiScrollLeft),
            (MainTab::MindMap, true, Action::AiScrollLeft),
        ] {
            let context = KeyContext {
                ai_sidebar_visible: visible,
                ..chat_context(tab, MindMapFocus::AiPanel, false)
            };
            for key in [h, left] {
                assert_eq!(
                    Action::from_key_event(key, context),
                    Some(expected.clone()),
                    "{tab:?} sidebar visible={visible} key={:?}",
                    key.code
                );
            }
        }
    }

    #[test]
    fn pane_chord_has_arrow_equivalents_and_delete_confirmation_blocks_commands() {
        let context = KeyContext {
            pending_char: Some('w'),
            ..requirements_tree_context()
        };
        for (key, expected) in [
            (KeyCode::Left, Action::FocusPrevColumn),
            (KeyCode::Right, Action::FocusNextColumn),
            (KeyCode::Up, Action::FocusPaneUp),
            (KeyCode::Down, Action::FocusPaneDown),
        ] {
            assert_eq!(
                Action::from_key_event(KeyEvent::new(key, KeyModifiers::NONE), context),
                Some(expected)
            );
        }
        let modal = KeyContext {
            delete_confirmation_active: true,
            ..context
        };
        for key in [KeyCode::Char('q'), KeyCode::Char('1'), KeyCode::Down] {
            assert_eq!(
                Action::from_key_event(KeyEvent::new(key, KeyModifiers::NONE), modal),
                None
            );
        }
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), modal),
            Some(Action::DeleteConfirm)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), modal),
            Some(Action::DeleteCancel)
        );
    }

    fn chat_context(
        active_tab: MainTab,
        mindmap_focus: MindMapFocus,
        ai_input_focused: bool,
    ) -> KeyContext {
        KeyContext {
            step_keyword_picker_active: false,
            step_input_active: false,
            external_change_prompt_active: false,
            agent_change_prompt_active: false,
            active_tab,
            view_stage: ViewStage::TreeOnly,
            explore_edit_mode: false,
            pending_char: None,
            mindmap_focus,
            mindmap_ai_panel_visible: true,
            ai_input_focused,
            ai_sidebar_focused: false,
            ai_sidebar_visible: false,
            slash_suggestion_active: false,
            mention_popup_active: false,
            auth_panel_active: false,
            model_panel_active: false,
            model_panel_adding: false,
            session_panel_active: false,
            history_search_active: false,
            composer_editor_active: false,
            change_summary_visible: false,
            ai_status_waiting: false,
            scenario_dropdown_open: false,
            approval_panel_active: false,
            agent_profile_panel_active: false,
            agent_panel_search_active: false,
            requirements_focus: RequirementsFocus::Tree,
            requirements_editor_mode: crate::authoring_tab::RequirementsEditorMode::Browse,
            requirements_linked_mode: crate::authoring_tab::LinkedMindMapMode::Readonly,
            test_points_focus: TestPointsFocus::Tree,
            test_points_editing: false,
            delete_confirmation_active: false,
            requirements_overlay_active: false,
            requirements_text_overlay: false,
            requirements_list_overlay: false,
            generation_scope_prompt_active: false,
            quit_pending_confirm: false,
            ai_interrupt_confirm: false,
            acp_permission_pending: false, // project context covered
            project_switch_active: false,
            command_line_active: false,
            ai_composer_button_focused: false,
            has_copyable_selection: false,
        }
    }

    #[test]
    fn ctrl_q_exits_while_ctrl_c_and_bare_q_do_not() {
        for context in [
            chat_context(MainTab::Ai, MindMapFocus::Main, true),
            chat_context(MainTab::Explore, MindMapFocus::Main, false),
            requirements_tree_context(),
        ] {
            assert_eq!(
                Action::from_key_event(
                    KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL),
                    context
                ),
                Some(Action::Quit),
                "Ctrl+Q must exit from every mode"
            );
            assert_ne!(
                Action::from_key_event(
                    KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE),
                    context
                ),
                Some(Action::Quit),
                "a bare q must never exit"
            );
            assert_ne!(
                Action::from_key_event(
                    KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
                    context
                ),
                Some(Action::Quit),
                "Ctrl+C must never Quit immediately"
            );
            let with_selection = KeyContext {
                has_copyable_selection: true,
                ..context
            };
            assert_eq!(
                Action::from_key_event(
                    KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
                    with_selection
                ),
                Some(Action::CopySelection),
                "Ctrl+C must copy when a selection exists"
            );
        }
    }

    #[test]
    fn ctrl_c_without_selection_mirrors_escape() {
        let cases = [
            (
                chat_context(MainTab::Ai, MindMapFocus::Main, true),
                Action::AiBlurInput,
            ),
            (
                chat_context(MainTab::Ai, MindMapFocus::Main, false),
                Action::RequestQuit,
            ),
            (
                chat_context(MainTab::Explore, MindMapFocus::Main, false),
                Action::ClearInputState,
            ),
            (requirements_tree_context(), Action::ClearInputState),
        ];
        for (context, expected) in cases {
            let esc =
                Action::from_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), context);
            let ctrl_c = Action::from_key_event(
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
                context,
            );
            assert_eq!(esc, Some(expected.clone()), "Esc baseline for {expected:?}");
            assert_eq!(
                ctrl_c, esc,
                "Ctrl+C must mirror Esc when nothing is selected"
            );
        }

        let mut interrupt = chat_context(MainTab::Ai, MindMapFocus::Main, false);
        interrupt.ai_interrupt_confirm = true;
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
                interrupt
            ),
            Action::from_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), interrupt)
        );

        let mut command = chat_context(MainTab::Explore, MindMapFocus::Main, false);
        command.command_line_active = true;
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
                command
            ),
            Some(Action::CommandLineCancel)
        );
    }

    #[test]
    fn colon_opens_the_command_line_only_outside_text_modes() {
        for context in [
            requirements_tree_context(),
            chat_context(MainTab::Explore, MindMapFocus::Main, false),
            chat_context(MainTab::Ai, MindMapFocus::Main, false),
            chat_context(MainTab::MindMap, MindMapFocus::Main, false),
            chat_context(MainTab::TestPoints, MindMapFocus::Main, false),
        ] {
            for modifiers in [KeyModifiers::NONE, KeyModifiers::SHIFT] {
                assert_eq!(
                    Action::from_key_event(KeyEvent::new(KeyCode::Char(':'), modifiers), context),
                    Some(Action::CommandLineOpen),
                    "`:` must open the prompt from a Normal surface"
                );
            }
        }

        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE),
                chat_context(MainTab::Ai, MindMapFocus::Main, true),
            ),
            Some(Action::AiSendChar(':')),
            "a colon typed into the AI prompt must stay literal"
        );

        let mut requirements = requirements_tree_context();
        requirements.requirements_focus = RequirementsFocus::Editor;
        requirements.requirements_editor_mode =
            crate::authoring_tab::RequirementsEditorMode::Insert;
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE),
                requirements
            ),
            Some(Action::Insert(':')),
            "a colon typed into the Requirements editor must stay literal"
        );

        let mut step = chat_context(MainTab::Explore, MindMapFocus::Main, false);
        step.step_input_active = true;
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE), step),
            Some(Action::Insert(':')),
            "a colon typed into a step must stay literal"
        );
    }

    #[test]
    fn command_line_owns_keys_while_quit_still_wins() {
        let context = KeyContext {
            command_line_active: true,
            ai_composer_button_focused: false,
            has_copyable_selection: false,
            ..chat_context(MainTab::Explore, MindMapFocus::Main, false)
        };
        for ch in ['w', 'q', ':', ' '] {
            assert_eq!(
                Action::from_key_event(
                    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE),
                    context
                ),
                Some(Action::CommandLineInsert(ch))
            );
        }
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
                context
            ),
            Some(Action::CommandLineBackspace)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), context),
            Some(Action::CommandLineConfirm)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), context),
            Some(Action::CommandLineCancel)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL),
                context
            ),
            Some(Action::Quit),
            "Ctrl+Q must stay live inside the prompt"
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                KeyContext {
                    quit_pending_confirm: true,
                    ai_interrupt_confirm: false,
                    ..context
                }
            ),
            Some(Action::OverlayConfirm),
            "the quit panel keeps input over the prompt"
        );
    }

    #[test]
    fn overlays_and_the_project_switcher_keep_the_colon() {
        let mut switch = chat_context(MainTab::Explore, MindMapFocus::Main, false);
        switch.project_switch_active = true;
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE),
                switch
            ),
            Some(Action::OverlayInsert(':')),
            "the project switcher keeps text input"
        );

        let mut overlay = requirements_tree_context();
        overlay.requirements_overlay_active = true;
        assert_ne!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE),
                overlay
            ),
            Some(Action::CommandLineOpen),
            "a Requirements overlay keeps its own meaning for every key"
        );
    }

    #[test]
    fn undo_accepts_legacy_pty_control_seven_in_editor_contexts() {
        let mut context = chat_context(MainTab::Explore, MindMapFocus::Main, false);
        context.view_stage = ViewStage::EditorAndPanel;
        context.explore_edit_mode = true;
        for step_input in [false, true] {
            context.step_input_active = step_input;
            for ch in ['/', '_', '7'] {
                assert_eq!(
                    Action::from_key_event(
                        KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL),
                        context,
                    ),
                    Some(Action::Undo),
                );
            }
            assert_eq!(
                Action::from_key_event(
                    KeyEvent::new(
                        KeyCode::Char('-'),
                        KeyModifiers::CONTROL | KeyModifiers::SHIFT
                    ),
                    context,
                ),
                Some(Action::Undo),
            );
        }
    }

    #[test]
    fn chat_copy_shortcut_is_available_in_all_chat_focus_states() {
        let key = KeyEvent::new(
            KeyCode::Char('c'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        );
        for context in [
            chat_context(MainTab::Ai, MindMapFocus::Main, false),
            chat_context(MainTab::Ai, MindMapFocus::Main, true),
            chat_context(MainTab::MindMap, MindMapFocus::AiPanel, false),
            chat_context(MainTab::MindMap, MindMapFocus::AiPanel, true),
        ] {
            assert_eq!(
                Action::from_key_event(key, context),
                Some(Action::CopySelection)
            );
        }
    }

    #[test]
    fn test_tab_switch_shortcuts_in_tree_mode() {
        let context = KeyContext {
            step_keyword_picker_active: false,
            step_input_active: false,
            external_change_prompt_active: false,
            agent_change_prompt_active: false,
            active_tab: MainTab::MindMap,
            view_stage: ViewStage::TreeOnly,
            explore_edit_mode: false,
            pending_char: None,
            mindmap_focus: MindMapFocus::Main,
            mindmap_ai_panel_visible: false,
            ai_input_focused: false,
            ai_sidebar_focused: false,
            ai_sidebar_visible: false,
            slash_suggestion_active: false,
            mention_popup_active: false,
            auth_panel_active: false,
            model_panel_active: false,
            model_panel_adding: false,
            session_panel_active: false,
            history_search_active: false,
            composer_editor_active: false,
            change_summary_visible: false,
            ai_status_waiting: false,
            scenario_dropdown_open: false,
            approval_panel_active: false,
            agent_profile_panel_active: false,
            agent_panel_search_active: false,
            requirements_focus: RequirementsFocus::Tree,
            requirements_editor_mode: crate::authoring_tab::RequirementsEditorMode::Browse,
            requirements_linked_mode: crate::authoring_tab::LinkedMindMapMode::Readonly,
            test_points_focus: TestPointsFocus::Tree,
            test_points_editing: false,
            delete_confirmation_active: false,
            requirements_overlay_active: false,
            requirements_text_overlay: false,
            requirements_list_overlay: false,
            generation_scope_prompt_active: false,
            quit_pending_confirm: false,
            ai_interrupt_confirm: false,
            acp_permission_pending: false, // project context covered
            project_switch_active: false,
            command_line_active: false,
            ai_composer_button_focused: false,
            has_copyable_selection: false,
        };
        let action = Action::from_key_event(
            KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE),
            context,
        );
        assert_eq!(action, Some(Action::SelectTab(MainTab::Requirements)));
    }

    #[test]
    fn test_tab_switch_shortcuts_disabled_in_step_input_state() {
        let context = KeyContext {
            step_keyword_picker_active: false,
            step_input_active: true,
            external_change_prompt_active: false,
            agent_change_prompt_active: false,
            active_tab: MainTab::MindMap,
            view_stage: ViewStage::EditorAndPanel,
            explore_edit_mode: false,
            pending_char: None,
            mindmap_focus: MindMapFocus::Main,
            mindmap_ai_panel_visible: false,
            ai_input_focused: false,
            ai_sidebar_focused: false,
            ai_sidebar_visible: false,
            slash_suggestion_active: false,
            mention_popup_active: false,
            auth_panel_active: false,
            model_panel_active: false,
            model_panel_adding: false,
            session_panel_active: false,
            history_search_active: false,
            composer_editor_active: false,
            change_summary_visible: false,
            ai_status_waiting: false,
            scenario_dropdown_open: false,
            approval_panel_active: false,
            agent_profile_panel_active: false,
            agent_panel_search_active: false,
            requirements_focus: RequirementsFocus::Tree,
            requirements_editor_mode: crate::authoring_tab::RequirementsEditorMode::Browse,
            requirements_linked_mode: crate::authoring_tab::LinkedMindMapMode::Readonly,
            test_points_focus: TestPointsFocus::Tree,
            test_points_editing: false,
            delete_confirmation_active: false,
            requirements_overlay_active: false,
            requirements_text_overlay: false,
            requirements_list_overlay: false,
            generation_scope_prompt_active: false,
            quit_pending_confirm: false,
            ai_interrupt_confirm: false,
            acp_permission_pending: false, // project context covered
            project_switch_active: false,
            command_line_active: false,
            ai_composer_button_focused: false,
            has_copyable_selection: false,
        };
        let action = Action::from_key_event(
            KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE),
            context,
        );
        assert_eq!(action, Some(Action::Insert('1')));
    }

    #[test]
    fn acp_permission_prompt_intercepts_navigation_and_decision() {
        let mut context = KeyContext {
            step_keyword_picker_active: false,
            step_input_active: false,
            external_change_prompt_active: false,
            agent_change_prompt_active: false,
            active_tab: MainTab::Ai,
            view_stage: ViewStage::TreeOnly,
            explore_edit_mode: false,
            pending_char: None,
            mindmap_focus: MindMapFocus::Main,
            mindmap_ai_panel_visible: false,
            ai_input_focused: true,
            ai_sidebar_focused: false,
            ai_sidebar_visible: false,
            slash_suggestion_active: false,
            mention_popup_active: false,
            auth_panel_active: false,
            model_panel_active: false,
            model_panel_adding: false,
            session_panel_active: false,
            history_search_active: false,
            composer_editor_active: false,
            change_summary_visible: false,
            ai_status_waiting: true,
            scenario_dropdown_open: false,
            approval_panel_active: false,
            agent_profile_panel_active: false,
            agent_panel_search_active: false,
            requirements_focus: RequirementsFocus::Tree,
            requirements_editor_mode: crate::authoring_tab::RequirementsEditorMode::Browse,
            requirements_linked_mode: crate::authoring_tab::LinkedMindMapMode::Readonly,
            test_points_focus: TestPointsFocus::Tree,
            test_points_editing: false,
            delete_confirmation_active: false,
            requirements_overlay_active: false,
            requirements_text_overlay: false,
            requirements_list_overlay: false,
            generation_scope_prompt_active: false,
            quit_pending_confirm: false,
            ai_interrupt_confirm: false,
            acp_permission_pending: true,
            project_switch_active: false,
            command_line_active: false,
            ai_composer_button_focused: false,
            has_copyable_selection: false,
        };
        let keys = [
            (KeyCode::Up, KeyModifiers::NONE, Action::AcpPermissionUp),
            (
                KeyCode::Char('k'),
                KeyModifiers::NONE,
                Action::AcpPermissionUp,
            ),
            (KeyCode::Down, KeyModifiers::NONE, Action::AcpPermissionDown),
            (
                KeyCode::Char('j'),
                KeyModifiers::NONE,
                Action::AcpPermissionDown,
            ),
            (
                KeyCode::Enter,
                KeyModifiers::NONE,
                Action::AcpPermissionConfirm,
            ),
            (
                KeyCode::Char('w'),
                KeyModifiers::NONE,
                Action::AcpPermissionRemember,
            ),
            (
                KeyCode::Esc,
                KeyModifiers::NONE,
                Action::AcpPermissionReject,
            ),
        ];
        for (code, modifiers, expected) in keys {
            assert_eq!(
                Action::from_key_event(KeyEvent::new(code, modifiers), context),
                Some(expected.clone()),
                "{code:?} must be captured by the ACP permission prompt"
            );
        }
        // Ordinary typing must not leak into the input while prompting.
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE),
                context
            ),
            None
        );
        context.acp_permission_pending = false;
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), context),
            Some(Action::AiSendMessage)
        );
    }

    #[test]
    fn test_tree_nav_keys_in_stage1() {
        let context = KeyContext {
            step_keyword_picker_active: false,
            step_input_active: false,
            external_change_prompt_active: false,
            agent_change_prompt_active: false,
            active_tab: MainTab::MindMap,
            view_stage: ViewStage::TreeOnly,
            explore_edit_mode: false,
            pending_char: None,
            mindmap_focus: MindMapFocus::Main,
            mindmap_ai_panel_visible: false,
            ai_input_focused: false,
            ai_sidebar_focused: false,
            ai_sidebar_visible: false,
            slash_suggestion_active: false,
            mention_popup_active: false,
            auth_panel_active: false,
            model_panel_active: false,
            model_panel_adding: false,
            session_panel_active: false,
            history_search_active: false,
            composer_editor_active: false,
            change_summary_visible: false,
            ai_status_waiting: false,
            scenario_dropdown_open: false,
            approval_panel_active: false,
            agent_profile_panel_active: false,
            agent_panel_search_active: false,
            requirements_focus: RequirementsFocus::Tree,
            requirements_editor_mode: crate::authoring_tab::RequirementsEditorMode::Browse,
            requirements_linked_mode: crate::authoring_tab::LinkedMindMapMode::Readonly,
            test_points_focus: TestPointsFocus::Tree,
            test_points_editing: false,
            delete_confirmation_active: false,
            requirements_overlay_active: false,
            requirements_text_overlay: false,
            requirements_list_overlay: false,
            generation_scope_prompt_active: false,
            quit_pending_confirm: false,
            ai_interrupt_confirm: false,
            acp_permission_pending: false, // project context covered
            project_switch_active: false,
            command_line_active: false,
            ai_composer_button_focused: false,
            has_copyable_selection: false,
        };
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE), context),
            Some(Action::TreeUp)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE),
                context
            ),
            Some(Action::TreeToggle)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), context),
            None
        );
    }

    #[test]
    fn test_editor_keys_in_stage3() {
        let context = KeyContext {
            step_keyword_picker_active: false,
            step_input_active: false,
            external_change_prompt_active: false,
            agent_change_prompt_active: false,
            active_tab: MainTab::MindMap,
            view_stage: ViewStage::EditorAndPanel,
            explore_edit_mode: false,
            pending_char: None,
            mindmap_focus: MindMapFocus::Main,
            mindmap_ai_panel_visible: false,
            ai_input_focused: false,
            ai_sidebar_focused: false,
            ai_sidebar_visible: false,
            slash_suggestion_active: false,
            mention_popup_active: false,
            auth_panel_active: false,
            model_panel_active: false,
            model_panel_adding: false,
            session_panel_active: false,
            history_search_active: false,
            composer_editor_active: false,
            change_summary_visible: false,
            ai_status_waiting: false,
            scenario_dropdown_open: false,
            approval_panel_active: false,
            agent_profile_panel_active: false,
            agent_panel_search_active: false,
            requirements_focus: RequirementsFocus::Tree,
            requirements_editor_mode: crate::authoring_tab::RequirementsEditorMode::Browse,
            requirements_linked_mode: crate::authoring_tab::LinkedMindMapMode::Readonly,
            test_points_focus: TestPointsFocus::Tree,
            test_points_editing: false,
            delete_confirmation_active: false,
            requirements_overlay_active: false,
            requirements_text_overlay: false,
            requirements_list_overlay: false,
            generation_scope_prompt_active: false,
            quit_pending_confirm: false,
            ai_interrupt_confirm: false,
            acp_permission_pending: false, // project context covered
            project_switch_active: false,
            command_line_active: false,
            ai_composer_button_focused: false,
            has_copyable_selection: false,
        };
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE), context),
            Some(Action::MoveUp)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE),
                context
            ),
            Some(Action::ToggleScenarioFold)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), context),
            Some(Action::ActivateStepInput)
        );
    }

    #[test]
    fn test_explore_tab_navigation_keys() {
        let context = KeyContext {
            step_keyword_picker_active: false,
            step_input_active: false,
            external_change_prompt_active: false,
            agent_change_prompt_active: false,
            active_tab: MainTab::Explore,
            view_stage: ViewStage::TreeOnly,
            explore_edit_mode: false,
            pending_char: None,
            mindmap_focus: MindMapFocus::Main,
            mindmap_ai_panel_visible: false,
            ai_input_focused: false,
            ai_sidebar_focused: false,
            ai_sidebar_visible: false,
            slash_suggestion_active: false,
            mention_popup_active: false,
            auth_panel_active: false,
            model_panel_active: false,
            model_panel_adding: false,
            session_panel_active: false,
            history_search_active: false,
            composer_editor_active: false,
            change_summary_visible: false,
            ai_status_waiting: false,
            scenario_dropdown_open: false,
            approval_panel_active: false,
            agent_profile_panel_active: false,
            agent_panel_search_active: false,
            requirements_focus: RequirementsFocus::Tree,
            requirements_editor_mode: crate::authoring_tab::RequirementsEditorMode::Browse,
            requirements_linked_mode: crate::authoring_tab::LinkedMindMapMode::Readonly,
            test_points_focus: TestPointsFocus::Tree,
            test_points_editing: false,
            delete_confirmation_active: false,
            requirements_overlay_active: false,
            requirements_text_overlay: false,
            requirements_list_overlay: false,
            generation_scope_prompt_active: false,
            quit_pending_confirm: false,
            ai_interrupt_confirm: false,
            acp_permission_pending: false, // project context covered
            project_switch_active: false,
            command_line_active: false,
            ai_composer_button_focused: false,
            has_copyable_selection: false,
        };
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE), context),
            Some(Action::FocusNextColumn)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE), context),
            Some(Action::ExploreRight)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE), context),
            Some(Action::ExploreLeft)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), context),
            Some(Action::ExploreDetailEnter)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('e'), KeyModifiers::NONE),
                context
            ),
            Some(Action::EnterEdit)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
                context
            ),
            Some(Action::ExploreToggleDetails)
        );

        let mut edit_context = context;
        edit_context.explore_edit_mode = true;
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
                edit_context
            ),
            Some(Action::PendingChar('d'))
        );
    }

    #[test]
    fn test_step_input_allows_shift_insert() {
        let context = KeyContext {
            step_keyword_picker_active: false,
            step_input_active: true,
            external_change_prompt_active: false,
            agent_change_prompt_active: false,
            active_tab: MainTab::MindMap,
            view_stage: ViewStage::EditorAndPanel,
            explore_edit_mode: false,
            pending_char: None,
            mindmap_focus: MindMapFocus::Main,
            mindmap_ai_panel_visible: false,
            ai_input_focused: false,
            ai_sidebar_focused: false,
            ai_sidebar_visible: false,
            slash_suggestion_active: false,
            mention_popup_active: false,
            auth_panel_active: false,
            model_panel_active: false,
            model_panel_adding: false,
            session_panel_active: false,
            history_search_active: false,
            composer_editor_active: false,
            change_summary_visible: false,
            ai_status_waiting: false,
            scenario_dropdown_open: false,
            approval_panel_active: false,
            agent_profile_panel_active: false,
            agent_panel_search_active: false,
            requirements_focus: RequirementsFocus::Tree,
            requirements_editor_mode: crate::authoring_tab::RequirementsEditorMode::Browse,
            requirements_linked_mode: crate::authoring_tab::LinkedMindMapMode::Readonly,
            test_points_focus: TestPointsFocus::Tree,
            test_points_editing: false,
            delete_confirmation_active: false,
            requirements_overlay_active: false,
            requirements_text_overlay: false,
            requirements_list_overlay: false,
            generation_scope_prompt_active: false,
            quit_pending_confirm: false,
            ai_interrupt_confirm: false,
            acp_permission_pending: false, // project context covered
            project_switch_active: false,
            command_line_active: false,
            ai_composer_button_focused: false,
            has_copyable_selection: false,
        };
        let action = Action::from_key_event(
            KeyEvent::new(KeyCode::Char('A'), KeyModifiers::SHIFT),
            context,
        );
        assert_eq!(action, Some(Action::Insert('A')));
    }

    #[test]
    fn test_step_input_rejects_control_modified_insert() {
        let context = KeyContext {
            step_keyword_picker_active: false,
            step_input_active: true,
            external_change_prompt_active: false,
            agent_change_prompt_active: false,
            active_tab: MainTab::MindMap,
            view_stage: ViewStage::EditorAndPanel,
            explore_edit_mode: false,
            pending_char: None,
            mindmap_focus: MindMapFocus::Main,
            mindmap_ai_panel_visible: false,
            ai_input_focused: false,
            ai_sidebar_focused: false,
            ai_sidebar_visible: false,
            slash_suggestion_active: false,
            mention_popup_active: false,
            auth_panel_active: false,
            model_panel_active: false,
            model_panel_adding: false,
            session_panel_active: false,
            history_search_active: false,
            composer_editor_active: false,
            change_summary_visible: false,
            ai_status_waiting: false,
            scenario_dropdown_open: false,
            approval_panel_active: false,
            agent_profile_panel_active: false,
            agent_panel_search_active: false,
            requirements_focus: RequirementsFocus::Tree,
            requirements_editor_mode: crate::authoring_tab::RequirementsEditorMode::Browse,
            requirements_linked_mode: crate::authoring_tab::LinkedMindMapMode::Readonly,
            test_points_focus: TestPointsFocus::Tree,
            test_points_editing: false,
            delete_confirmation_active: false,
            requirements_overlay_active: false,
            requirements_text_overlay: false,
            requirements_list_overlay: false,
            generation_scope_prompt_active: false,
            quit_pending_confirm: false,
            ai_interrupt_confirm: false,
            acp_permission_pending: false, // project context covered
            project_switch_active: false,
            command_line_active: false,
            ai_composer_button_focused: false,
            has_copyable_selection: false,
        };
        let action = Action::from_key_event(
            KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL),
            context,
        );
        assert_eq!(action, None);
    }

    #[test]
    fn test_editor_structural_shortcuts_in_stage3() {
        let context = KeyContext {
            step_keyword_picker_active: false,
            step_input_active: false,
            external_change_prompt_active: false,
            agent_change_prompt_active: false,
            active_tab: MainTab::MindMap,
            view_stage: ViewStage::EditorAndPanel,
            explore_edit_mode: false,
            pending_char: None,
            mindmap_focus: MindMapFocus::Main,
            mindmap_ai_panel_visible: false,
            ai_input_focused: false,
            ai_sidebar_focused: false,
            ai_sidebar_visible: false,
            slash_suggestion_active: false,
            mention_popup_active: false,
            auth_panel_active: false,
            model_panel_active: false,
            model_panel_adding: false,
            session_panel_active: false,
            history_search_active: false,
            composer_editor_active: false,
            change_summary_visible: false,
            ai_status_waiting: false,
            scenario_dropdown_open: false,
            approval_panel_active: false,
            agent_profile_panel_active: false,
            agent_panel_search_active: false,
            requirements_focus: RequirementsFocus::Tree,
            requirements_editor_mode: crate::authoring_tab::RequirementsEditorMode::Browse,
            requirements_linked_mode: crate::authoring_tab::LinkedMindMapMode::Readonly,
            test_points_focus: TestPointsFocus::Tree,
            test_points_editing: false,
            delete_confirmation_active: false,
            requirements_overlay_active: false,
            requirements_text_overlay: false,
            requirements_list_overlay: false,
            generation_scope_prompt_active: false,
            quit_pending_confirm: false,
            ai_interrupt_confirm: false,
            acp_permission_pending: false, // project context covered
            project_switch_active: false,
            command_line_active: false,
            ai_composer_button_focused: false,
            has_copyable_selection: false,
        };
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Up, KeyModifiers::CONTROL), context),
            Some(Action::MoveStepUp)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL),
                context
            ),
            Some(Action::SwitchKeyword("Given"))
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL),
                context
            ),
            Some(Action::NewScenario)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE),
                context
            ),
            Some(Action::PasteStep)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Null, KeyModifiers::CONTROL), context),
            Some(Action::FoldAllScenarios)
        );
    }

    #[test]
    fn test_pending_sequences_promote_dd_and_yy() {
        let delete_context = KeyContext {
            step_keyword_picker_active: false,
            step_input_active: false,
            external_change_prompt_active: false,
            agent_change_prompt_active: false,
            active_tab: MainTab::MindMap,
            view_stage: ViewStage::EditorAndPanel,
            explore_edit_mode: false,
            pending_char: Some('d'),
            mindmap_focus: MindMapFocus::Main,
            mindmap_ai_panel_visible: false,
            ai_input_focused: false,
            ai_sidebar_focused: false,
            ai_sidebar_visible: false,
            slash_suggestion_active: false,
            mention_popup_active: false,
            auth_panel_active: false,
            model_panel_active: false,
            model_panel_adding: false,
            session_panel_active: false,
            history_search_active: false,
            composer_editor_active: false,
            change_summary_visible: false,
            ai_status_waiting: false,
            scenario_dropdown_open: false,
            approval_panel_active: false,
            agent_profile_panel_active: false,
            agent_panel_search_active: false,
            requirements_focus: RequirementsFocus::Tree,
            requirements_editor_mode: crate::authoring_tab::RequirementsEditorMode::Browse,
            requirements_linked_mode: crate::authoring_tab::LinkedMindMapMode::Readonly,
            test_points_focus: TestPointsFocus::Tree,
            test_points_editing: false,
            delete_confirmation_active: false,
            requirements_overlay_active: false,
            requirements_text_overlay: false,
            requirements_list_overlay: false,
            generation_scope_prompt_active: false,
            quit_pending_confirm: false,
            ai_interrupt_confirm: false,
            acp_permission_pending: false, // project context covered
            project_switch_active: false,
            command_line_active: false,
            ai_composer_button_focused: false,
            has_copyable_selection: false,
        };
        let copy_context = KeyContext {
            pending_char: Some('y'),
            mindmap_focus: MindMapFocus::Main,
            mindmap_ai_panel_visible: false,
            ai_input_focused: false,
            ai_sidebar_focused: false,
            ai_sidebar_visible: false,
            slash_suggestion_active: false,
            mention_popup_active: false,
            ..delete_context
        };
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
                delete_context
            ),
            Some(Action::DeleteNode)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
                copy_context
            ),
            Some(Action::CopyStep)
        );
    }

    #[test]
    fn test_external_change_prompt_intercepts_confirm_keys() {
        let context = KeyContext {
            step_keyword_picker_active: false,
            step_input_active: false,
            external_change_prompt_active: true,
            agent_change_prompt_active: false,
            active_tab: MainTab::Explore,
            view_stage: ViewStage::TreeOnly,
            explore_edit_mode: false,
            pending_char: None,
            mindmap_focus: MindMapFocus::Main,
            mindmap_ai_panel_visible: false,
            ai_input_focused: false,
            ai_sidebar_focused: false,
            ai_sidebar_visible: false,
            slash_suggestion_active: false,
            mention_popup_active: false,
            auth_panel_active: false,
            model_panel_active: false,
            model_panel_adding: false,
            session_panel_active: false,
            history_search_active: false,
            composer_editor_active: false,
            change_summary_visible: false,
            ai_status_waiting: false,
            scenario_dropdown_open: false,
            approval_panel_active: false,
            agent_profile_panel_active: false,
            agent_panel_search_active: false,
            requirements_focus: RequirementsFocus::Tree,
            requirements_editor_mode: crate::authoring_tab::RequirementsEditorMode::Browse,
            requirements_linked_mode: crate::authoring_tab::LinkedMindMapMode::Readonly,
            test_points_focus: TestPointsFocus::Tree,
            test_points_editing: false,
            delete_confirmation_active: false,
            requirements_overlay_active: false,
            requirements_text_overlay: false,
            requirements_list_overlay: false,
            generation_scope_prompt_active: false,
            quit_pending_confirm: false,
            ai_interrupt_confirm: false,
            acp_permission_pending: false, // project context covered
            project_switch_active: false,
            command_line_active: false,
            ai_composer_button_focused: false,
            has_copyable_selection: false,
        };
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), context),
            Some(Action::ExternalChangeReload)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), context),
            Some(Action::ExternalChangeKeepLocal)
        );
    }

    #[test]
    fn test_requirements_linked_test_points_use_h_l_for_panes() {
        let tree = requirements_tree_context();
        let linked = KeyContext {
            requirements_focus: RequirementsFocus::LinkedTestPoints,
            ..tree
        };
        for (code, linked_action, tree_action) in [
            (
                KeyCode::Char('h'),
                Action::FocusPrevColumn,
                Action::ReqTreeCollapse,
            ),
            (
                KeyCode::Left,
                Action::FocusPrevColumn,
                Action::ReqTreeCollapse,
            ),
            (
                KeyCode::Char('l'),
                Action::FocusNextColumn,
                Action::ReqTreeExpand,
            ),
            (
                KeyCode::Right,
                Action::FocusNextColumn,
                Action::ReqTreeExpand,
            ),
        ] {
            let event = KeyEvent::new(code, KeyModifiers::NONE);
            assert_eq!(
                Action::from_key_event(event, linked),
                Some(linked_action),
                "linked {code:?}"
            );
            assert_eq!(
                Action::from_key_event(event, tree),
                Some(tree_action),
                "tree {code:?} keeps folding"
            );
        }
    }

    #[test]
    fn requirements_preview_and_normal_mode_switch_views_without_stealing_vim_keys() {
        use crate::authoring_tab::RequirementsEditorMode;
        let key = |ch| KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE);
        let esc = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
        let preview = KeyContext {
            requirements_focus: RequirementsFocus::Editor,
            requirements_editor_mode: RequirementsEditorMode::Preview,
            ..requirements_tree_context()
        };
        let normal = KeyContext {
            requirements_editor_mode: RequirementsEditorMode::Browse,
            ..preview
        };
        for (event, context, expected) in [
            (key('e'), preview, Some(Action::ReqEnterEditView)),
            (key('i'), preview, Some(Action::ReqEnterInsert)),
            (key('j'), preview, Some(Action::MoveDown)),
            (key('k'), preview, Some(Action::MoveUp)),
            (key('G'), preview, Some(Action::NavigateLast)),
            (key('h'), preview, Some(Action::FocusPrevColumn)),
            (key('l'), preview, Some(Action::FocusNextColumn)),
            (
                KeyEvent::new(KeyCode::Left, KeyModifiers::NONE),
                preview,
                Some(Action::FocusPrevColumn),
            ),
            (
                KeyEvent::new(KeyCode::Right, KeyModifiers::NONE),
                preview,
                Some(Action::FocusNextColumn),
            ),
            (key('h'), normal, Some(Action::MoveLeft)),
            (key('x'), preview, None),
            (key('p'), preview, None),
            (esc, preview, Some(Action::ClearInputState)),
            (key('e'), normal, Some(Action::ReqVimWordEnd)),
            (key('p'), normal, Some(Action::ReqVimPasteAfter)),
            (esc, normal, Some(Action::ReqEnterPreview)),
            (
                esc,
                KeyContext {
                    pending_char: Some('d'),
                    ..normal
                },
                Some(Action::ReqExitInsert),
            ),
        ] {
            assert_eq!(
                Action::from_key_event(event, context),
                expected,
                "{event:?} in {:?}",
                context.requirements_editor_mode
            );
        }
        for ch in (32u8..=126).map(char::from) {
            assert!(
                !matches!(
                    Action::from_key_event(key(ch), preview),
                    Some(Action::Insert(_))
                ),
                "{ch:?} must not edit the preview"
            );
        }
    }

    #[test]
    fn requirements_modes_keep_printable_text_and_commands_separate() {
        use crate::authoring_tab::RequirementsEditorMode;
        let mut context = requirements_tree_context();
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL),
                context
            ),
            Some(Action::Save)
        );
        context.requirements_focus = RequirementsFocus::Editor;
        for ch in (32u8..=126).map(char::from).chain("中文🙂é".chars()) {
            let key = KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE);
            assert!(!matches!(
                Action::from_key_event(key, context),
                Some(Action::Insert(_))
            ));
            let insert = KeyContext {
                requirements_editor_mode: RequirementsEditorMode::Insert,
                ..context
            };
            assert_eq!(
                Action::from_key_event(key, insert),
                Some(Action::Insert(ch))
            );
            assert_eq!(
                Action::from_key_event(
                    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::SHIFT),
                    insert
                ),
                Some(Action::Insert(ch))
            );
        }
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE),
                context
            ),
            Some(Action::ReqEnterInsert)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE), context),
            Some(Action::FocusNextColumn)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT),
                context
            ),
            Some(Action::FocusPrevColumn)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL),
                context
            ),
            Some(Action::ReqEditPriority)
        );
        context.requirements_editor_mode = RequirementsEditorMode::Insert;
        for (key, modifiers, expected) in [
            (
                KeyCode::Esc,
                KeyModifiers::NONE,
                Some(Action::ReqExitInsert),
            ),
            (
                KeyCode::Char('s'),
                KeyModifiers::CONTROL,
                Some(Action::Save),
            ),
            (KeyCode::Tab, KeyModifiers::NONE, Some(Action::Insert('\t'))),
            (KeyCode::BackTab, KeyModifiers::SHIFT, None),
            (KeyCode::Char('w'), KeyModifiers::CONTROL, None),
            (KeyCode::Char('W'), KeyModifiers::CONTROL, None),
            (KeyCode::Home, KeyModifiers::NONE, Some(Action::MoveHome)),
            (KeyCode::End, KeyModifiers::NONE, Some(Action::MoveEnd)),
        ] {
            assert_eq!(
                Action::from_key_event(KeyEvent::new(key, modifiers), context),
                expected
            );
        }
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE),
                KeyContext {
                    requirements_editor_mode: RequirementsEditorMode::Browse,
                    pending_char: Some('w'),
                    ..context
                }
            ),
            Some(Action::FocusPrevColumn)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE),
                KeyContext {
                    requirements_editor_mode: RequirementsEditorMode::Browse,
                    pending_char: Some('w'),
                    ..context
                }
            ),
            Some(Action::FocusNextColumn)
        );
        for (key, modifiers, expected) in [
            (
                KeyCode::Char('H'),
                KeyModifiers::SHIFT,
                Action::FocusPrevColumn,
            ),
            (
                KeyCode::Char('l'),
                KeyModifiers::CONTROL,
                Action::FocusNextColumn,
            ),
            (
                KeyCode::Char('L'),
                KeyModifiers::CONTROL | KeyModifiers::SHIFT,
                Action::FocusNextColumn,
            ),
        ] {
            assert_eq!(
                Action::from_key_event(
                    KeyEvent::new(key, modifiers),
                    KeyContext {
                        requirements_editor_mode: RequirementsEditorMode::Browse,
                        pending_char: Some('w'),
                        ..context
                    }
                ),
                Some(expected)
            );
        }
    }

    fn requirements_tree_context() -> KeyContext {
        KeyContext {
            step_keyword_picker_active: false,
            step_input_active: false,
            external_change_prompt_active: false,
            agent_change_prompt_active: false,
            active_tab: MainTab::Requirements,
            view_stage: ViewStage::TreeOnly,
            explore_edit_mode: false,
            pending_char: None,
            mindmap_focus: MindMapFocus::Main,
            mindmap_ai_panel_visible: false,
            ai_input_focused: false,
            ai_sidebar_focused: false,
            ai_sidebar_visible: false,
            slash_suggestion_active: false,
            mention_popup_active: false,
            auth_panel_active: false,
            model_panel_active: false,
            model_panel_adding: false,
            session_panel_active: false,
            history_search_active: false,
            composer_editor_active: false,
            change_summary_visible: false,
            ai_status_waiting: false,
            scenario_dropdown_open: false,
            approval_panel_active: false,
            agent_profile_panel_active: false,
            agent_panel_search_active: false,
            requirements_focus: RequirementsFocus::Tree,
            requirements_editor_mode: crate::authoring_tab::RequirementsEditorMode::Browse,
            requirements_linked_mode: crate::authoring_tab::LinkedMindMapMode::Readonly,
            test_points_focus: TestPointsFocus::Tree,
            test_points_editing: false,
            delete_confirmation_active: false,
            requirements_overlay_active: false,
            requirements_text_overlay: false,
            requirements_list_overlay: false,
            generation_scope_prompt_active: false,
            quit_pending_confirm: false,
            ai_interrupt_confirm: false,
            acp_permission_pending: false, // project context covered
            project_switch_active: false,
            command_line_active: false,
            ai_composer_button_focused: false,
            has_copyable_selection: false,
        }
    }

    #[test]
    fn requirements_tree_accepts_n_for_new_document() {
        let context = requirements_tree_context();
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE),
                context
            ),
            Some(Action::ReqNewDocument)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('R'), KeyModifiers::SHIFT),
                context
            ),
            Some(Action::ReqReloadStore)
        );
    }

    #[test]
    fn explore_run_menu_binds_h_only_outside_modals() {
        let h_key = KeyEvent::new(KeyCode::Char('H'), KeyModifiers::SHIFT);
        let explore = KeyContext {
            active_tab: MainTab::Explore,
            ..requirements_tree_context()
        };
        assert_eq!(
            Action::from_key_event(h_key, explore),
            Some(Action::ExploreRunMenu)
        );
        assert_ne!(
            Action::from_key_event(
                h_key,
                KeyContext {
                    command_line_active: true,
                    ..explore
                }
            ),
            Some(Action::ExploreRunMenu)
        );
        assert_ne!(
            Action::from_key_event(
                h_key,
                KeyContext {
                    project_switch_active: true,
                    ..explore
                }
            ),
            Some(Action::ExploreRunMenu)
        );
    }

    #[test]
    fn test_requirements_tree_space_opens_menu_and_text_forms_edit_at_cursor() {
        let context = requirements_tree_context();
        let key = |code, modifiers| KeyEvent::new(code, modifiers);
        assert_eq!(
            Action::from_key_event(key(KeyCode::Char(' '), KeyModifiers::NONE), context),
            Some(Action::ReqActionMenu)
        );
        for removed in ['F', 'A', 'C'] {
            assert_eq!(
                Action::from_key_event(key(KeyCode::Char(removed), KeyModifiers::SHIFT), context),
                None,
                "{removed} moved into the Space menu"
            );
        }
        let form = KeyContext {
            requirements_overlay_active: true,
            requirements_text_overlay: true,
            ..context
        };
        use crate::authoring_tab::CursorMotion;
        for (code, expected) in [
            (KeyCode::Left, Action::OverlayCursor(CursorMotion::Left)),
            (KeyCode::End, Action::OverlayCursor(CursorMotion::End)),
            (KeyCode::Delete, Action::OverlayDelete),
            (KeyCode::Tab, Action::OverlayMoveDown),
            (KeyCode::Char('j'), Action::OverlayInsert('j')),
        ] {
            assert_eq!(
                Action::from_key_event(key(code, KeyModifiers::NONE), form),
                Some(expected)
            );
        }
        let menu = KeyContext {
            requirements_overlay_active: true,
            requirements_list_overlay: true,
            ..context
        };
        assert_eq!(
            Action::from_key_event(key(KeyCode::Char('j'), KeyModifiers::NONE), menu),
            Some(Action::OverlayMoveDown)
        );
        assert_eq!(
            Action::from_key_event(key(KeyCode::Char(' '), KeyModifiers::NONE), menu),
            Some(Action::OverlayInsert(' '))
        );
    }

    #[test]
    fn requirements_line_operators_use_prefixes_but_visual_operators_are_immediate() {
        use crate::authoring_tab::RequirementsEditorMode;
        let mut context = requirements_tree_context();
        context.requirements_focus = RequirementsFocus::Editor;
        for (ch, line, visual) in [
            ('d', Action::ReqVimDeleteLine, Action::ReqVimVisualDelete),
            ('y', Action::ReqVimYankLine, Action::ReqVimVisualYank),
        ] {
            let key = KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE);
            assert_eq!(
                Action::from_key_event(key, context),
                Some(Action::PendingChar(ch))
            );
            let repeated = KeyContext {
                pending_char: Some(ch),
                ..context
            };
            assert_eq!(Action::from_key_event(key, repeated), Some(line));
            for mode in [
                RequirementsEditorMode::VisualChar,
                RequirementsEditorMode::VisualLine,
            ] {
                let selecting = KeyContext {
                    requirements_editor_mode: mode,
                    ..context
                };
                assert_eq!(Action::from_key_event(key, selecting), Some(visual.clone()));
            }
        }
    }

    #[test]
    fn requirements_tree_binds_filter_group_and_iteration() {
        let context = requirements_tree_context();
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE),
                context
            ),
            Some(Action::ReqTreeCollapse)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE),
                context
            ),
            Some(Action::ReqTreeExpand)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE), context),
            Some(Action::ReqTreeCollapse)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE), context),
            Some(Action::ReqTreeExpand)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE),
                context
            ),
            Some(Action::MoveDown)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE),
                context
            ),
            Some(Action::MoveUp)
        );
        assert!(!matches!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE),
                context
            ),
            Some(Action::FocusNextColumn | Action::FocusPrevColumn)
        ));
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE),
                context
            ),
            Some(Action::ReqFilterOverlay)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE),
                context
            ),
            Some(Action::ReqIssueFilter)
        );
        let preview_context = KeyContext {
            requirements_focus: RequirementsFocus::Editor,
            requirements_editor_mode: crate::authoring_tab::RequirementsEditorMode::Preview,
            ..context
        };
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE),
                preview_context
            ),
            Some(Action::ReqIssueFilter)
        );
        let insert_context = KeyContext {
            requirements_focus: RequirementsFocus::Editor,
            requirements_editor_mode: crate::authoring_tab::RequirementsEditorMode::Insert,
            ..context
        };
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE),
                insert_context
            ),
            Some(Action::Insert('f'))
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE),
                context
            ),
            Some(Action::ReqGroupToggle)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('I'), KeyModifiers::SHIFT),
                context
            ),
            Some(Action::ReqEditIteration)
        );
    }

    #[test]
    fn test_ai_tab_cycles_focus_unless_slash_or_mention_popup_is_active() {
        let mut context = KeyContext {
            active_tab: MainTab::Ai,
            ai_input_focused: false,
            ai_composer_button_focused: false,
            ai_sidebar_focused: false,
            ai_sidebar_visible: false,
            ..requirements_tree_context()
        };
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE), context),
            Some(Action::AiFocusCycleNext)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT),
                context
            ),
            Some(Action::AiFocusCyclePrev)
        );
        context.ai_input_focused = true;
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE), context),
            Some(Action::AiFocusCycleNext)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT),
                context
            ),
            Some(Action::AiFocusCyclePrev)
        );
        context.ai_input_focused = false;
        context.ai_composer_button_focused = true;
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), context),
            Some(Action::AiComposerButtonActivate)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE),
                context
            ),
            Some(Action::AiComposerButtonActivate)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), context),
            Some(Action::AiBlurInput)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE), context),
            Some(Action::AiFocusCycleNext)
        );
        context.ai_composer_button_focused = false;
        context.ai_input_focused = true;
        context.slash_suggestion_active = true;
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE), context),
            Some(Action::AiSlashSelect)
        );
        context.slash_suggestion_active = false;
        context.mention_popup_active = true;
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE), context),
            Some(Action::AiMentionPrev)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE), context),
            Some(Action::AiMentionNext)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), context),
            Some(Action::AiMentionSelect)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE), context),
            Some(Action::AiMentionSelect)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), context),
            Some(Action::AiMentionDismiss)
        );
    }

    #[test]
    fn test_ai_input_reads_the_clipboard_on_ctrl_v_and_alt_v() {
        let context = KeyContext {
            active_tab: MainTab::Ai,
            ai_input_focused: true,
            ai_sidebar_focused: false,
            ai_sidebar_visible: false,
            ..requirements_tree_context()
        };
        for modifiers in [KeyModifiers::CONTROL, KeyModifiers::ALT] {
            assert_eq!(
                Action::from_key_event(KeyEvent::new(KeyCode::Char('v'), modifiers), context),
                Some(Action::AiClipboardPaste),
                "{modifiers:?}+V"
            );
        }
    }

    #[test]
    fn test_focused_ai_input_routes_up_down_to_the_composer() {
        let context = KeyContext {
            active_tab: MainTab::Ai,
            ai_input_focused: true,
            ai_sidebar_focused: false,
            ai_sidebar_visible: false,
            ..requirements_tree_context()
        };
        for (code, expected) in [
            (KeyCode::Up, Action::AiCursorUp),
            (KeyCode::Down, Action::AiCursorDown),
        ] {
            assert_eq!(
                Action::from_key_event(KeyEvent::new(code, KeyModifiers::NONE), context),
                Some(expected),
                "{code:?}"
            );
        }
    }

    #[test]
    fn composer_editing_chords_precede_generic_keys() {
        let context = chat_context(MainTab::Ai, MindMapFocus::Main, true);
        for (code, modifiers, expected) in [
            (
                KeyCode::Char('a'),
                KeyModifiers::CONTROL,
                Action::AiSelectAll,
            ),
            (KeyCode::Char('z'), KeyModifiers::CONTROL, Action::AiUndo),
            (KeyCode::Char('y'), KeyModifiers::CONTROL, Action::AiRedo),
            (
                KeyCode::Char('z'),
                KeyModifiers::CONTROL | KeyModifiers::SHIFT,
                Action::AiRedo,
            ),
            (KeyCode::Char('x'), KeyModifiers::CONTROL, Action::AiCut),
            (
                KeyCode::Char('u'),
                KeyModifiers::CONTROL,
                Action::AiDeleteToLineStart,
            ),
            (
                KeyCode::Char('w'),
                KeyModifiers::CONTROL,
                Action::AiBackspaceWord,
            ),
            (
                KeyCode::Backspace,
                KeyModifiers::CONTROL,
                Action::AiBackspaceWord,
            ),
            (KeyCode::Delete, KeyModifiers::CONTROL, Action::AiDeleteWord),
            (
                KeyCode::Insert,
                KeyModifiers::CONTROL,
                Action::CopySelection,
            ),
            (
                KeyCode::Insert,
                KeyModifiers::SHIFT,
                Action::AiClipboardPaste,
            ),
            (
                KeyCode::Char('v'),
                KeyModifiers::CONTROL | KeyModifiers::SHIFT,
                Action::AiClipboardPaste,
            ),
            (
                KeyCode::Left,
                KeyModifiers::CONTROL,
                Action::AiCursorWordLeft,
            ),
            (
                KeyCode::Right,
                KeyModifiers::CONTROL,
                Action::AiCursorWordRight,
            ),
            (
                KeyCode::Left,
                KeyModifiers::CONTROL | KeyModifiers::SHIFT,
                Action::AiSelectWordLeft,
            ),
            (
                KeyCode::Right,
                KeyModifiers::CONTROL | KeyModifiers::SHIFT,
                Action::AiSelectWordRight,
            ),
            (KeyCode::Left, KeyModifiers::SHIFT, Action::AiSelectLeft),
            (KeyCode::Right, KeyModifiers::SHIFT, Action::AiSelectRight),
            (KeyCode::Up, KeyModifiers::SHIFT, Action::AiSelectUp),
            (KeyCode::Down, KeyModifiers::SHIFT, Action::AiSelectDown),
            (KeyCode::Home, KeyModifiers::SHIFT, Action::AiSelectHome),
            (KeyCode::End, KeyModifiers::SHIFT, Action::AiSelectEnd),
            (
                KeyCode::Char('k'),
                KeyModifiers::CONTROL,
                Action::AiScrollUp,
            ),
        ] {
            assert_eq!(
                Action::from_key_event(KeyEvent::new(code, modifiers), context),
                Some(expected),
                "{code:?} {modifiers:?}"
            );
        }
    }

    #[test]
    fn pane_prefix_is_global_but_text_modes_keep_precedence() {
        let base = requirements_tree_context();
        for active_tab in [
            MainTab::Explore,
            MainTab::MindMap,
            MainTab::Ai,
            MainTab::Requirements,
            MainTab::TestPoints,
        ] {
            let context = KeyContext {
                active_tab,
                mindmap_ai_panel_visible: active_tab == MainTab::MindMap,
                ..base
            };
            for key in ['w', 'W'] {
                assert_eq!(
                    Action::from_key_event(
                        KeyEvent::new(KeyCode::Char(key), KeyModifiers::CONTROL),
                        context,
                    ),
                    Some(Action::PendingChar('w')),
                    "tab {active_tab:?}"
                );
            }
        }

        let browse = KeyContext {
            active_tab: MainTab::Explore,
            mindmap_ai_panel_visible: false,
            pending_char: Some('w'),
            ..base
        };
        for (key, expected) in [
            ('h', Action::FocusPrevColumn),
            ('l', Action::FocusNextColumn),
            ('j', Action::FocusPaneDown),
            ('k', Action::FocusPaneUp),
        ] {
            assert_eq!(
                Action::from_key_event(
                    KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE),
                    browse,
                ),
                Some(expected)
            );
        }
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), browse,),
            Some(Action::CancelPaneNavigation)
        );

        for context in [
            KeyContext {
                active_tab: MainTab::Requirements,
                requirements_focus: RequirementsFocus::Editor,
                requirements_editor_mode: crate::authoring_tab::RequirementsEditorMode::Insert,
                ..base
            },
            KeyContext {
                active_tab: MainTab::TestPoints,
                test_points_focus: TestPointsFocus::Details,
                test_points_editing: true,
                ..base
            },
            KeyContext {
                active_tab: MainTab::Explore,
                step_input_active: true,
                ..base
            },
        ] {
            assert_eq!(
                Action::from_key_event(
                    KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL),
                    context,
                ),
                None
            );
        }
        // In the AI composer Ctrl+W edits text instead of starting a pane chord.
        let ai_input = KeyContext {
            active_tab: MainTab::MindMap,
            mindmap_focus: MindMapFocus::AiPanel,
            mindmap_ai_panel_visible: true,
            ai_input_focused: true,
            ai_sidebar_focused: false,
            ai_sidebar_visible: false,
            ..base
        };
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL),
                ai_input,
            ),
            Some(Action::AiBackspaceWord)
        );
    }

    #[test]
    fn ctrl_g_toggles_left_pane_on_every_main_tab() {
        let base = requirements_tree_context();
        for active_tab in [
            MainTab::Requirements,
            MainTab::TestPoints,
            MainTab::Ai,
            MainTab::Explore,
            MainTab::MindMap,
        ] {
            let context = KeyContext {
                active_tab,
                mindmap_ai_panel_visible: active_tab == MainTab::MindMap,
                ..base
            };
            for event in [
                KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL),
                KeyEvent::new(KeyCode::Char('\u{7}'), KeyModifiers::NONE),
            ] {
                assert_eq!(
                    Action::from_key_event(event, context),
                    Some(Action::ToggleLeftPane),
                    "{active_tab:?} {event:?}"
                );
            }
        }

        let gherkin = KeyContext {
            active_tab: MainTab::Explore,
            explore_edit_mode: true,
            ..base
        };
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL),
                gherkin
            ),
            Some(Action::SwitchKeyword("Given")),
            "Explore source editor keeps Ctrl+G as Set Given"
        );
    }

    #[test]
    fn requirements_overlay_intercepts_confirm_and_insert() {
        let mut context = requirements_tree_context();
        context.requirements_overlay_active = true;
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), context),
            Some(Action::OverlayConfirm)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), context),
            Some(Action::OverlayCancel)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
                context
            ),
            Some(Action::OverlayInsert('a'))
        );
        for ch in ['j', 'k'] {
            context.requirements_text_overlay = true;
            assert_eq!(
                Action::from_key_event(
                    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE),
                    context
                ),
                Some(Action::OverlayInsert(ch))
            );
            context.requirements_text_overlay = false;
            assert_eq!(
                Action::from_key_event(
                    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE),
                    context
                ),
                Some(if ch == 'j' {
                    Action::OverlayMoveDown
                } else {
                    Action::OverlayMoveUp
                })
            );
        }
    }

    #[test]
    fn ai_tab_esc_asks_before_interrupting_the_run() {
        let mut context = chat_context(MainTab::Ai, MindMapFocus::Main, false);
        context.ai_status_waiting = true;
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), context),
            Some(Action::AiInterruptRequest),
            "Esc must ask before cutting a running turn"
        );
        context.ai_sidebar_visible = true;
        let esc = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
        context.ai_input_focused = true;
        assert_eq!(
            Action::from_key_event(esc, context),
            Some(Action::AiBlurInput)
        );

        context.ai_input_focused = false;
        assert_eq!(
            Action::from_key_event(esc, context),
            Some(Action::FocusPrevColumn)
        );

        context.ai_sidebar_focused = true;
        assert_eq!(
            Action::from_key_event(esc, context),
            Some(Action::AiInterruptRequest)
        );

        context.ai_status_waiting = false;
        assert_eq!(
            Action::from_key_event(esc, context),
            Some(Action::RequestQuit)
        );
    }

    #[test]
    fn interrupt_panel_owns_its_decision_keys() {
        let mut context = chat_context(MainTab::Ai, MindMapFocus::Main, false);
        context.ai_interrupt_confirm = true;
        for code in [KeyCode::Enter, KeyCode::Char('y'), KeyCode::Char('Y')] {
            assert_eq!(
                Action::from_key_event(KeyEvent::new(code, KeyModifiers::NONE), context),
                Some(Action::AiInterruptConfirm),
                "{code:?} must interrupt"
            );
        }
        for code in [KeyCode::Esc, KeyCode::Char('n'), KeyCode::Char('N')] {
            assert_eq!(
                Action::from_key_event(KeyEvent::new(code, KeyModifiers::NONE), context),
                Some(Action::AiInterruptDismiss),
                "{code:?} must keep the run going"
            );
        }
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE), context),
            Some(Action::MoveLeft)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE), context),
            Some(Action::MoveRight)
        );
        // The dialog is modal but never traps the user inside the app.
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL),
                context
            ),
            Some(Action::Quit)
        );
    }

    #[test]
    fn mindmap_ai_panel_esc_keeps_its_plain_clear() {
        let mut context = chat_context(MainTab::MindMap, MindMapFocus::AiPanel, false);
        context.ai_status_waiting = true;
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), context),
            Some(Action::ClearInputState),
            "only the AI tab gained the confirmation rung"
        );
    }

    #[test]
    fn idle_ai_tab_esc_steps_to_sidebar_then_asks_to_quit() {
        // Focused input blurs first.
        let focused = chat_context(MainTab::Ai, MindMapFocus::Main, true);
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), focused),
            Some(Action::AiBlurInput)
        );

        // Idle chat with a visible sidebar moves focus to the left chat list.
        let idle_with_sidebar = KeyContext {
            ai_sidebar_visible: true,
            ..chat_context(MainTab::Ai, MindMapFocus::Main, false)
        };
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
                idle_with_sidebar
            ),
            Some(Action::FocusPrevColumn),
            "idle chat must focus the left chat sidebar before offering to quit"
        );

        // Pressing Esc in the left chat sidebar asks to quit Teshi.
        let sidebar = KeyContext {
            ai_sidebar_focused: true,
            ..idle_with_sidebar
        };
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), sidebar),
            Some(Action::RequestQuit)
        );

        // When the sidebar is hidden, Esc on an idle chat asks to quit directly.
        let idle_no_sidebar = chat_context(MainTab::Ai, MindMapFocus::Main, false);
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
                idle_no_sidebar
            ),
            Some(Action::RequestQuit),
            "with no sidebar on screen, Esc offers to exit"
        );

        // MindMap TreeOnly also routes Esc through ClearInputState so idle Esc
        // reaches the global quit confirmation.
        let mindmap_tree = chat_context(MainTab::MindMap, MindMapFocus::Main, false);
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
                mindmap_tree
            ),
            Some(Action::ClearInputState)
        );
    }

    #[test]
    fn mention_popup_only_intercepts_unmodified_navigation_and_confirm_keys() {
        let mut context = chat_context(MainTab::Ai, MindMapFocus::Main, true);
        context.mention_popup_active = true;

        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE), context),
            Some(Action::AiMentionPrev)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE), context),
            Some(Action::AiMentionNext)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), context),
            Some(Action::AiMentionSelect)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE), context),
            Some(Action::AiMentionSelect)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), context),
            Some(Action::AiMentionDismiss)
        );

        // Shift+Enter and Shift+Up/Down must keep their normal composer meanings.
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT), context),
            Some(Action::AiNewline)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT), context),
            Some(Action::AiSelectUp)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT), context),
            Some(Action::AiSelectDown)
        );
    }

    #[test]
    fn ai_composer_page_keys_use_full_page_actions() {
        let focused = chat_context(MainTab::Ai, MindMapFocus::Main, true);
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE), focused),
            Some(Action::AiPageUp)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE),
                focused
            ),
            Some(Action::AiPageDown)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL),
                focused
            ),
            Some(Action::AiScrollUp)
        );
    }

    #[test]
    fn ai_sidebar_ctrl_u_and_ctrl_d_scroll_transcript() {
        let mut ctx = chat_context(MainTab::Ai, MindMapFocus::Main, false);
        ctx.ai_sidebar_visible = true;
        ctx.ai_sidebar_focused = true;
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
                ctx
            ),
            Some(Action::AiHalfPageUp)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL),
                ctx
            ),
            Some(Action::AiHalfPageDown)
        );
    }

    #[test]
    fn requirements_editor_insert_and_visual_modes_support_page_keys() {
        use crate::authoring_tab::RequirementsEditorMode;

        let mut insert_ctx = requirements_tree_context();
        insert_ctx.requirements_focus = RequirementsFocus::Editor;
        insert_ctx.requirements_editor_mode = RequirementsEditorMode::Insert;
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE),
                insert_ctx
            ),
            Some(Action::PageUp)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE),
                insert_ctx
            ),
            Some(Action::PageDown)
        );

        for mode in [
            RequirementsEditorMode::VisualChar,
            RequirementsEditorMode::VisualLine,
        ] {
            let mut visual_ctx = requirements_tree_context();
            visual_ctx.requirements_focus = RequirementsFocus::Editor;
            visual_ctx.requirements_editor_mode = mode;
            assert_eq!(
                Action::from_key_event(
                    KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE),
                    visual_ctx
                ),
                Some(Action::PageUp)
            );
            assert_eq!(
                Action::from_key_event(
                    KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE),
                    visual_ctx
                ),
                Some(Action::PageDown)
            );
            assert_eq!(
                Action::from_key_event(
                    KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
                    visual_ctx
                ),
                Some(Action::HalfPageUp)
            );
            assert_eq!(
                Action::from_key_event(
                    KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL),
                    visual_ctx
                ),
                Some(Action::HalfPageDown)
            );
            assert_eq!(
                Action::from_key_event(
                    KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL),
                    visual_ctx
                ),
                Some(Action::PageUp)
            );
            assert_eq!(
                Action::from_key_event(
                    KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL),
                    visual_ctx
                ),
                Some(Action::PageDown)
            );
        }
    }

    #[test]
    fn test_points_fe_sidebar_bindings_stay_scoped_to_the_focused_list() {
        let fe_list = KeyContext {
            active_tab: MainTab::TestPoints,
            test_points_focus: TestPointsFocus::FeList,
            ..requirements_tree_context()
        };
        let key = |code: KeyCode, modifiers: KeyModifiers| {
            Action::from_key_event(KeyEvent::new(code, modifiers), fe_list)
        };
        assert_eq!(
            key(KeyCode::Char('/'), KeyModifiers::NONE),
            Some(Action::TpFeSearchStart)
        );
        assert_eq!(
            key(KeyCode::Char('b'), KeyModifiers::NONE),
            Some(Action::ToggleLeftPane)
        );
        assert_eq!(
            key(KeyCode::Left, KeyModifiers::NONE),
            Some(Action::FocusPrevColumn)
        );
        assert_eq!(
            key(KeyCode::Char('l'), KeyModifiers::NONE),
            Some(Action::FocusNextColumn)
        );
        assert_eq!(
            key(KeyCode::Enter, KeyModifiers::NONE),
            Some(Action::FocusNextColumn)
        );
        assert_eq!(
            key(KeyCode::Char('j'), KeyModifiers::NONE),
            Some(Action::MoveDown)
        );
        assert_eq!(
            key(KeyCode::Home, KeyModifiers::NONE),
            Some(Action::NavigateFirst)
        );
        assert_eq!(
            key(KeyCode::End, KeyModifiers::NONE),
            Some(Action::NavigateLast)
        );
        assert_eq!(key(KeyCode::Char('d'), KeyModifiers::NONE), None);
        assert_eq!(key(KeyCode::Delete, KeyModifiers::NONE), None);
        assert_eq!(key(KeyCode::Char('i'), KeyModifiers::NONE), None);
        assert_eq!(key(KeyCode::Char('e'), KeyModifiers::NONE), None);
        assert_eq!(key(KeyCode::Char('a'), KeyModifiers::NONE), None);

        let tree = KeyContext {
            test_points_focus: TestPointsFocus::Tree,
            ..fe_list
        };
        let tree_key = |code: KeyCode, modifiers: KeyModifiers| {
            Action::from_key_event(KeyEvent::new(code, modifiers), tree)
        };
        assert_eq!(
            tree_key(KeyCode::Char('d'), KeyModifiers::NONE),
            Some(Action::TpDeleteNode)
        );
        assert_eq!(
            tree_key(KeyCode::Enter, KeyModifiers::NONE),
            Some(Action::TpInlineEdit)
        );
        assert_eq!(
            tree_key(KeyCode::Char('/'), KeyModifiers::NONE),
            Some(Action::TpFeSearchStart)
        );
        assert_eq!(
            tree_key(KeyCode::Char('b'), KeyModifiers::NONE),
            Some(Action::ToggleLeftPane),
            "the shared sidebar toggle works from any Test Points pane"
        );
        assert_eq!(
            tree_key(KeyCode::Char('g'), KeyModifiers::CONTROL),
            Some(Action::ToggleLeftPane),
            "Ctrl+G controls the shared requirement tree"
        );
    }

    #[test]
    fn jump_to_completed_chat_shortcut_works_globally_and_in_ai_modes() {
        // Alt+N works globally from Explore, AI Input, and AI Normal modes.
        for context in [
            KeyContext {
                active_tab: MainTab::Explore,
                ..requirements_tree_context()
            },
            KeyContext {
                active_tab: MainTab::Ai,
                ai_input_focused: true,
                ..requirements_tree_context()
            },
            KeyContext {
                active_tab: MainTab::Ai,
                ai_input_focused: false,
                ..requirements_tree_context()
            },
        ] {
            assert_eq!(
                Action::from_key_event(
                    KeyEvent::new(KeyCode::Char('n'), KeyModifiers::ALT),
                    context
                ),
                Some(Action::AgentNextCompleted)
            );
        }

        // Alt+W locates the current directory from the same global contexts.
        for context in [
            KeyContext {
                active_tab: MainTab::Explore,
                ..requirements_tree_context()
            },
            KeyContext {
                active_tab: MainTab::Ai,
                ai_input_focused: true,
                ..requirements_tree_context()
            },
            KeyContext {
                active_tab: MainTab::Requirements,
                requirements_editor_mode: crate::authoring_tab::RequirementsEditorMode::Insert,
                ..requirements_tree_context()
            },
        ] {
            assert_eq!(
                Action::from_key_event(
                    KeyEvent::new(KeyCode::Char('w'), KeyModifiers::ALT),
                    context
                ),
                Some(Action::WorkspacePanelLocate)
            );
        }
        // Active project/workspace overlays keep ownership; Alt+W must not steal.
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('w'), KeyModifiers::ALT),
                KeyContext {
                    project_switch_active: true,
                    ..requirements_tree_context()
                }
            ),
            None
        );

        // Plain `n` works in AI Normal mode and AI Sidebar mode, without stealing composer typing.
        let ai_normal = KeyContext {
            active_tab: MainTab::Ai,
            ai_input_focused: false,
            ..requirements_tree_context()
        };
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE),
                ai_normal
            ),
            Some(Action::AgentNextCompleted)
        );
        let ai_sidebar = KeyContext {
            active_tab: MainTab::Ai,
            ai_input_focused: false,
            ai_sidebar_focused: true,
            ..requirements_tree_context()
        };
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE),
                ai_sidebar
            ),
            Some(Action::AgentNextCompleted)
        );
        let ai_input = KeyContext {
            active_tab: MainTab::Ai,
            ai_input_focused: true,
            ..requirements_tree_context()
        };
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE),
                ai_input
            ),
            Some(Action::AiSendChar('n'))
        );
    }

    #[test]
    fn requirements_linked_mindmap_two_mode_routing() {
        use crate::authoring_tab::LinkedMindMapMode;

        // Default Readonly mode: `e` enters edit mode, `Enter` does NOT, `h`/`l` still switch panes,
        // and `a` starts a linked point directly from either preview.
        let readonly = KeyContext {
            active_tab: MainTab::Requirements,
            requirements_focus: RequirementsFocus::LinkedTestPoints,
            requirements_linked_mode: LinkedMindMapMode::Readonly,
            ..requirements_tree_context()
        };
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('e'), KeyModifiers::NONE),
                readonly
            ),
            Some(Action::ReqLinkedEnterEdit)
        );
        assert_ne!(
            Action::from_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), readonly),
            Some(Action::ReqLinkedEnterEdit)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE),
                readonly
            ),
            Some(Action::FocusPrevColumn)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE),
                readonly
            ),
            Some(Action::FocusNextColumn)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('0'), KeyModifiers::NONE),
                readonly
            ),
            Some(Action::TpCenterCanvas)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
                readonly
            ),
            Some(Action::TpAddChild)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
                KeyContext {
                    requirements_focus: RequirementsFocus::Editor,
                    requirements_editor_mode: crate::authoring_tab::RequirementsEditorMode::Preview,
                    ..readonly
                }
            ),
            Some(Action::TpAddChild)
        );

        // Edit mode: mindmap navigation & CRUD keys are independently routed, `Esc` exits.
        let edit = KeyContext {
            requirements_linked_mode: LinkedMindMapMode::Edit,
            ..readonly
        };
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE), edit),
            Some(Action::MoveLeft)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE), edit),
            Some(Action::MoveRight)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE), edit),
            Some(Action::TpAddChild)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE), edit),
            Some(Action::TpAddSibling)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE), edit),
            Some(Action::TpDeleteNode)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE), edit),
            Some(Action::TpToggleFullscreen)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Char('0'), KeyModifiers::NONE), edit),
            Some(Action::TpCenterCanvas)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), edit),
            Some(Action::ReqLinkedExitEdit)
        );

        // InlineEdit mode: printable chars insert into node buffer, Esc/Enter exit inline edit.
        let inline = KeyContext {
            requirements_linked_mode: LinkedMindMapMode::InlineEdit,
            ..readonly
        };
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE),
                inline
            ),
            Some(Action::Insert('x'))
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), inline),
            Some(Action::TpCancelInsert)
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), inline),
            Some(Action::TpExitInsert)
        );
    }

    #[test]
    fn test_ai_composer_send_immediately_keybindings() {
        let context = KeyContext {
            active_tab: MainTab::Ai,
            ai_input_focused: true,
            ..requirements_tree_context()
        };
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT), context),
            Some(Action::AiSendImmediately),
            "Alt+Enter must trigger immediate send"
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL),
                context
            ),
            Some(Action::AiSendImmediately),
            "Ctrl+Enter must trigger immediate send"
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL | KeyModifiers::SHIFT),
                context
            ),
            Some(Action::AiSendImmediately),
            "Ctrl+Shift+Enter must trigger immediate send"
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT), context),
            Some(Action::AiNewline),
            "Shift+Enter must remain newline"
        );
        assert_eq!(
            Action::from_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), context),
            Some(Action::AiSendMessage),
            "Enter must remain normal send/queue"
        );
    }
}
