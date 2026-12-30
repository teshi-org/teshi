//! Lightweight TUI string catalogs keyed by the effective UI locale.
//!
//! English strings live in source as the fallback. The Chinese catalog is a
//! static table consulted only when the effective locale is `zh-CN`. Keys that
//! are missing from a catalog fall back to English rather than failing render.

use std::cell::Cell;

use teshi_engine::{EffectiveUiLocale, UiLocalePreference};

thread_local! {
    /// Effective locale for the thread that paints the TUI.
    ///
    /// A process-wide value would leak between parallel tests and between
    /// independent hosts: `set_ui_locale` runs on the event-loop thread, which
    /// is also the thread that calls [`t`] while rendering. Threads that never
    /// install a locale read English.
    static EFFECTIVE: Cell<EffectiveUiLocale> = const { Cell::new(EffectiveUiLocale::En) };
}

/// Install the effective locale used by subsequent [`t`] lookups on this thread.
pub fn set_effective_locale(locale: EffectiveUiLocale) {
    EFFECTIVE.with(|cell| cell.set(locale));
}

/// Current effective locale for this thread (English until installed).
pub fn effective_locale() -> EffectiveUiLocale {
    EFFECTIVE.with(Cell::get)
}

/// Resolve `preference` against the host OS and install it for [`t`].
pub fn apply_preference(preference: UiLocalePreference) {
    let system = sys_locale::get_locale();
    set_effective_locale(teshi_engine::resolve_effective_ui_locale(
        preference,
        system.as_deref(),
    ));
}

/// Look up a UI string. Unknown keys return `key` so typos stay visible.
pub fn t(key: &str) -> &str {
    let locale = effective_locale();
    match locale {
        EffectiveUiLocale::ZhCn => zh_cn(key).unwrap_or_else(|| en(key).unwrap_or(key)),
        EffectiveUiLocale::En => en(key).unwrap_or(key),
    }
}

fn en(key: &str) -> Option<&'static str> {
    Some(match key {
        "tab.requirements" => " Requirements [1] ",
        "tab.test_points" => " Test Points [2] ",
        "tab.ai" => " AI [3] ",
        "tab.explore" => " Explore [4] ",
        "tab.mindmap" => " MindMap [5] ",
        "tab.requirements.compact" => "Req [1]",
        "tab.test_points.compact" => "Points [2]",
        "tab.ai.compact" => "AI [3]",
        "tab.explore.compact" => "Explore [4]",
        "tab.mindmap.compact" => "Map [5]",
        "tab.requirements.mobile" => "Req",
        "tab.test_points.mobile" => "Pts",
        "tab.ai.mobile" => "AI",
        "tab.explore.mobile" => "Exp",
        "tab.mindmap.mobile" => "Map",
        "settings.title" => " Settings ",
        "settings.section.requirements" => " Requirements ",
        "settings.requirement_linkage" => "Link requirement views",
        "settings.requirement_linkage.hint" => {
            "Locate test points and filter Explore and MindMap by the selected requirement."
        }
        "settings.tab.general" => " General ",
        "settings.subtitle" => "Control what Teshi adds to every AI conversation.",
        "settings.section.ai_chat" => " AI Chat ",
        "settings.section.language" => " Language ",
        "settings.section.interface" => " Interface ",
        "settings.show_exit_button" => "Show exit button",
        "settings.show_exit_button.hint" => {
            "Pin the Exit button to the bottom-right footer. Ctrl+Q and :q always work."
        }
        "settings.ui_theme" => "Color theme",
        "settings.ui_theme.hint" => {
            "Auto follows NO_COLOR; switch between Dark, Light, High Contrast, ANSI, or No Color."
        }
        "settings.theme.auto" => "Auto (Dark / NO_COLOR)",
        "settings.theme.dark" => "Dark",
        "settings.theme.light" => "Light",
        "settings.theme.high_contrast" => "High Contrast",
        "settings.theme.ansi" => "Terminal ANSI",
        "settings.theme.no_color" => "No Color",
        "settings.status.ui_theme" => "Color theme set to {value}",
        "settings.inject_prompt" => "Inject Teshi prompt context",
        "settings.inject_prompt.hint" => {
            "Adds project context, the authoring pipeline, generation status, \
             exploration, ACP task instructions, and the Teshi authoring MCP \
             server. Off sends only the agent profile prompt to Native models \
             and raw user messages without Teshi MCP to ACP agents."
        }
        "settings.ai_sidebar_group_limit" => "Chats per sidebar group",
        "settings.ai_sidebar_group_limit.hint" => {
            "Default conversation cards shown per workspace group in the AI \
             sidebar before +N more collapses the rest (3 or 5)."
        }
        "settings.ui_locale" => "UI Language",
        "settings.ui_locale.hint" => {
            "TUI labels and the default features/<locale>/ directory. Switching \
             language retargets that directory when the project uses locale \
             folders. Does not rewrite Gherkin keywords inside .feature files."
        }
        "settings.locale.system" => "System",
        "settings.locale.en" => "English",
        "settings.locale.zh_cn" => "简体中文",
        "settings.status.open" => "Settings: ↑↓ move · Enter/Space toggle or change · Esc close",
        "settings.status.inject_on" => "System-prompt sections: On",
        "settings.status.inject_off" => {
            "System-prompt sections: Off (ACP raw prompts, no Teshi MCP)"
        }
        "settings.status.exit_button_on" => "Exit button: Shown",
        "settings.status.exit_button_off" => "Exit button: Hidden (use Ctrl+Q or :q to quit)",
        "settings.status.ai_sidebar_group_limit" => "Chats per sidebar group: {value}",
        "settings.status.locale" => "UI language: {value}",
        "settings.status.locale_dir_switched" => "Feature directory: {path}",
        "settings.status.locale_dir_missing" => "No Feature directory matches the UI language",
        "settings.status.locale_dir_dirty" => {
            "UI language saved; save or discard Feature edits to switch directories"
        }
        "settings.close_btn" => " Close ",
        "settings.autosave" => " Changes are saved as you make them ",
        "footer.exit" => "Exit [Ctrl+Q]",
        "footer.exit.compact" => "Exit",
        "footer.settings" => " Settings [F10]",
        "footer.settings.compact" => " Settings",
        "footer.help" => " Help [?]",
        "footer.help.compact" => " Help",
        "footer.sessions" => " Sessions",
        "footer.agents" => " Agents",
        "footer.models" => " Models",
        "footer.save" => " Save",
        "footer.save_key" => " Save",
        "topbar.workspace" => " Workspaces ",
        "topbar.workspace.mobile" => " WS ",
        "topbar.workspace_named" => " Workspace: {name} ",
        "topbar.workspace_directory_suffix" => " ({directory})",
        "topbar.req_link.linked" => " ◈ Req: {title}",
        "topbar.req_link.linked.compact" => " ◈ Req",
        "topbar.req_link.unlinked" => " + Link Req ",
        "topbar.req_link.unlinked.compact" => " + Req ",
        "req.picker.title" => " Link Requirement · / search ",
        "req.picker.linked_status" => " Linked: {title} ",
        "req.picker.unlinked_status" => " Not linked — pick a requirement to link ",
        "req.picker.btn.link" => " Link [Enter] ",
        "req.picker.btn.open_tab" => " Open Req [o] ",
        "req.picker.btn.unlink" => " Unlink [x] ",
        "req.picker.btn.close" => " Close [Esc] ",
        "status.req_linked" => "Linked requirement: {title}",
        "status.req_unlinked" => "Requirement linkage cleared",
        "mobile.pane.req.tree" => "Tree",
        "mobile.pane.req.doc" => "Doc",
        "mobile.pane.req.linked" => "Linked",
        "mobile.pane.explore.features" => "Files",
        "mobile.pane.explore.scenarios" => "Cases",
        "mobile.pane.explore.steps" => "Steps",
        "mobile.pane.explore.details" => "Details",
        "mobile.pane.explore.source" => "Source",
        "mobile.pane.tp.canvas" => "Map",
        "mobile.pane.tp.inspector" => "Detail",
        "mobile.pane.mindmap.tree" => "Tree",
        "mobile.pane.mindmap.ai" => "AI",
        "overflow.more" => "⋯",
        "overflow.title" => " More Actions ",
        "overflow.run" => "Run [Enter]",
        "footer.explore.focus" => " Focus [Tab/←→] ",
        "footer.explore.navigate" => " Navigate [↑↓] ",
        "footer.explore.edit" => " Edit [e/→] ",
        "footer.explore.detail" => " Detail [Enter] ",
        "footer.explore.run" => " Run [r] ",
        "footer.explore.ai" => " AI [a] ",
        "footer.mindmap.navigate" => " Navigate [↑↓] ",
        "footer.mindmap.toggle" => " Toggle [Space] ",
        "footer.mindmap.expand" => " Expand [→] ",
        "footer.mindmap.collapse" => " Collapse [←] ",
        "footer.mindmap.focus_panel" => " Focus Panel [Enter] ",
        "footer.mindmap.toggle_panel" => " Toggle Panel [p] ",
        "footer.mindmap.show_panel" => " Show Panel [p] ",
        "footer.ai.input" => {
            "[INPUT] Enter send · Alt+Enter send now · Shift+Enter newline · Esc normal · Ctrl+v paste"
        }
        "footer.ai.normal_sidebar" => {
            "[NORMAL] i/Enter input · h chats · j/k/l/Arrows scroll · [/] agent · a new · x close"
        }
        "footer.ai.normal" => {
            "[NORMAL] i/Enter input · hjkl/Arrows scroll · [/] agent · a new · x close"
        }
        // ── Mode badges ─────────────────────────────────────
        "mode.preview" => "[PREVIEW]",
        "mode.browse" => "[BROWSE]",
        "mode.insert" => "[INSERT]",
        "mode.insert.bar" => "[INSERT] ",
        "mode.visual" => "[VISUAL]",
        "mode.visual_line" => "[V-LINE]",
        "mode.normal" => "[NORMAL] ",
        "mode.normal.edit" => "[NORMAL] i edit ",
        "mode.input" => "[INPUT] ",
        "mode.badge.normal" => " NORMAL ",
        "mode.badge.insert" => " INSERT ",
        "mode.badge.input" => " INPUT ",
        "mode.badge.preview" => " PREVIEW ",
        "mode.badge.browse" => " BROWSE ",
        "mode.badge.visual" => " VISUAL ",
        "mode.badge.visual_line" => " V-LINE ",
        "mode.badge.search" => " SEARCH ",
        // ── Pane breadcrumbs ────────────────────────────────
        "pane.crumb.explore.features" => "Explore › Features",
        "pane.crumb.explore.scenarios" => "Explore › Scenarios",
        "pane.crumb.explore.steps" => "Explore › Steps",
        "pane.crumb.explore.details" => "Explore › Details",
        "pane.crumb.explore.source" => "Explore › Source",
        "pane.crumb.mindmap.tree" => "MindMap › Tree",
        "pane.crumb.mindmap.ai" => "MindMap › AI Panel",
        "pane.crumb.ai.chats" => "AI › Chats",
        "pane.crumb.ai.chat" => "AI › Chat",
        "pane.crumb.req.tree" => "Requirements › Tree",
        "pane.crumb.req.doc" => "Requirements › Doc",
        "pane.crumb.req.linked" => "Requirements › Linked",
        "pane.crumb.tp.tree" => "Test Points › MindMap",
        "pane.crumb.tp.details" => "Test Points › Inspector",
        "pane.crumb.tp.excerpts" => "Test Points › Links",
        // ── Editor and MindMap pane strips ──────────────────
        "editor.btn.back" => "Back",
        "editor.btn.back.key" => "‹ Back [Esc]",
        "editor.btn.save" => "Save",
        "editor.btn.save.key" => "✓ Save [Ctrl+S]",
        "editor.btn.run" => "Run",
        "editor.btn.run.key" => "▸ Run [F5]",
        "editor.btn.fold" => "Fold",
        "editor.btn.fold.key" => "▾ Fold [Space]",
        "editor.btn.commit" => "Commit",
        "editor.btn.commit.key" => "✓ Commit [Enter]",
        "editor.btn.normal" => "Normal",
        "editor.btn.normal.key" => "‹ Normal [Esc]",
        "mindmap.btn.toggle" => "Toggle",
        "mindmap.btn.toggle.key" => "▾ Toggle [Space]",
        "mindmap.btn.ai_panel" => "Panel",
        "mindmap.btn.ai_panel.key" => "◆ Panel [p]",
        "mindmap.btn.ai_chat" => "AI Chat",
        "mindmap.btn.ai_chat.key" => "◆ AI Chat [Enter]",
        "mindmap.btn.open_explore" => "Explore",
        "mindmap.btn.open_explore.key" => "Open in Explore [e]",
        "mindmap.btn.go_explore" => "Explore",
        "mindmap.btn.go_explore.key" => "Explore [4]",
        "mindmap.btn.ask_ai" => "AI draft",
        "mindmap.btn.ask_ai.key" => "› AI draft [a]",
        "mindmap.btn.locations" => "Locations",
        "mindmap.btn.locations.key" => "◦ Locations [o]",
        "mindmap.btn.locations_count" => "Switch ({n})",
        "mindmap.btn.locations_count.key" => "◦ Switch ({n}) [o]",
        "chat.new.key" => "+ New [a]",
        "chat.close.key" => "✗ Close [x]",
        // ── Shared action-bar labels ────────────────────────
        "action.model" => " Model",
        "action.select" => " Select",
        "action.dismiss" => " Dismiss",
        // ── Test Points action bar ──────────────────────────
        "tp.insert.save" => " Save",
        "tp.insert.normal" => " Normal",
        "tp.approve" => " Approve",
        "tp.approve.key" => " Approve [a]",
        "tp.reject" => " Reject",
        "tp.reject.key" => " Reject [r]",
        "tp.batch" => " Batch",
        "tp.batch.key" => " Batch [A]",
        "tp.continue" => " Continue",
        "tp.continue.key" => " Continue [c]",
        "tp.filter" => " Filter",
        "tp.filter.key" => " Filter [f]",
        "tp.btn.add_child" => " +Child",
        "tp.btn.add_child.key" => " +Child [a]",
        "tp.btn.add_sibling" => " +Sib",
        "tp.btn.add_sibling.key" => " +Sib [n]",
        "tp.btn.edit" => " Edit",
        "tp.btn.edit.key" => " Edit [i]",
        "tp.btn.delete" => " Del",
        "tp.btn.delete.key" => " Del [d]",
        "tp.btn.gen" => " Gen",
        "tp.btn.gen.key" => " Gen [g]",
        "tp.btn.scaffold" => " Scaffold",
        "tp.btn.scaffold.key" => " Scaffold [g]",
        "tp.btn.open" => " Open",
        "tp.btn.open.key" => " Open [o]",
        "tp.btn.add_point" => " +Test point",
        "tp.btn.add_point.key" => " +Test point [a]",
        "tp.btn.extract" => " Extract",
        "tp.btn.extract.key" => " Extract [S]",
        "tp.btn.run" => " Run",
        "tp.btn.run.key" => " Run [r]",
        "tp.btn.sync" => " Sync",
        "tp.btn.sync.key" => " Sync [S]",
        "tp.btn.zoom" => " Zoom",
        "tp.btn.zoom.key" => " Zoom [z]",
        "tp.btn.center" => " Center",
        "tp.btn.center.key" => " Center [0]",
        "tp.inline.save" => " Save [Enter]",
        "tp.inline.cancel" => " Cancel [Esc]",
        "tp.inline.done" => " Done [Esc]",
        "tp.inline.title_input" => "Title",
        "tp.inline.branch_input" => "Branch",
        // ── Explore footer ──────────────────────────────────
        "explore.run" => " Run",
        "explore.run.key" => " Run [r]",
        "explore.detail" => " Detail",
        "explore.run.feature" => "Run feature [r]",
        "explore.run.case" => "Run case [r]",
        "explore.run.title" => "Run Details",
        "inspect.back" => "Back",
        "inspect.next" => "Next",
        "inspect.section" => "Section",
        "inspect.search" => "Search",
        "inspect.copy" => "Copy",
        "inspect.image" => "View image",
        "inspect.pan" => "Pan",
        "inspect.scroll" => "Scroll",
        "inspect.private" => "PLAINTEXT · p to hide",
        "inspect.title" => "Inspect",
        "inspect.no_match" => "No match. Press / to search again.",
        "inspect.line" => "line",
        "inspect.hide" => "Hide",
        "explore.run.passed" => "PASSED",
        "explore.run.failed" => "FAILED",
        "explore.run.running" => "RUNNING",
        "explore.run.blocked" => "BLOCKED",
        "explore.run.skipped" => "SKIPPED",
        "explore.run.cancelled" => "CANCELLED",
        "explore.run.idle" => "IDLE",
        "explore.run.latest" => "LATEST",
        "explore.run.history" => "History [H]",
        "evidence.all" => "All",
        "evidence.cli" => "Commands",
        "evidence.validation" => "Checks",
        "evidence.screenshots" => "Screenshots",
        "evidence.logs" => "Logs",
        "evidence.metrics" => "Metrics",
        "evidence.files" => "Files",
        "evidence.api" => "API",
        "evidence.exit" => "Exit code",
        "evidence.expected" => "Expected",
        "evidence.actual" => "Actual",
        "evidence.value" => "Value",
        "evidence.stdout" => "Standard output",
        "evidence.stderr" => "Standard error",
        "evidence.empty" => "Empty",
        "evidence.unavailable" => "Unavailable, invalid or over 8 MiB",
        "evidence.copy" => "Copy [y]",
        "evidence.elapsed" => "Elapsed",
        "evidence.process" => "Process",
        "evidence.command" => "Command",
        "evidence.source" => "Source",
        "explore.run.inspect" => "Inspect [Enter]",
        "explore.run.expand" => "Expand [Space]",
        "explore.run.collapse" => "Collapse [Space]",
        "explore.run.assertion" => "assertion failed",
        "explore.empty.run" => "Press r to run or select a recorded case.",
        "explore.empty.step" => "No evidence for this step. Select another step.",
        "explore.empty.case" => "Only the scenario result was recorded.",
        "explore.empty.active" => "Waiting for evidence…",
        "explore.empty.retry" => "Check the target, then retry with r.",
        "explore.empty.config" => "Check the runner configuration, then retry with r.",
        "explore.empty.cancel" => "Press r to start a new run.",
        "explore.details.hide" => " Hide ▸ ",
        "explore.details.hide.key" => " Hide [d] ",
        "explore.details.show" => " ◂ Details ",
        "explore.details.show.key" => " ◂ Details [d] ",
        "explore.edit" => " Edit",
        "explore.edit.key" => " Edit [e]",
        "explore.summary" => "{passed}/{total} passed, {failed} failed",
        "explore.summary.blocked" => "{passed}/{total} passed, {failed} failed, {blocked} blocked",
        "explore.summary.idle" => "No run yet",
        "explore.summary.not_started" => "0/{total} started",
        "explore.summary.progress" => "{completed}/{total} finished",
        "explore.summary.skipped" => "{skipped} skipped",
        "explore.summary.unmapped" => "{unmapped} unmapped",
        "explore.run.queued" => "QUEUED",
        "explore.run.not_started" => "NOT STARTED",
        "explore.run.scenario" => "Scenario",
        "explore.run.waiting" => "Waiting for the runner to start this scenario",
        // ── Editor and MindMap AI footer hints ──────────────
        "editor.hint.insert" => "[INSERT] Enter commit · Esc normal · Ctrl+s save · Arrows move",
        "editor.hint.edit" => "[NORMAL] Edit [i/Enter] ",
        "editor.hint.keyword" => " Given/Then/And [Ctrl+g/t/a] ",
        "editor.hint.step" => " Step [o/O] ",
        "editor.hint.delete" => " Delete [dd] ",
        "editor.hint.copy_paste" => " Copy/Paste [yy/p] ",
        "editor.hint.move_step" => " MoveStep [Ctrl+j/k] ",
        "editor.hint.fold" => " Fold [Space] ",
        "editor.hint.fold_all" => " FoldAll [Ctrl+Space] ",
        "editor.hint.save" => " Save [Ctrl+s] ",
        "mindmap.ai.hint.send" => "[INPUT] Send [Enter] ",
        "mindmap.ai.hint.back" => " Back/Browse [Esc] ",
        "mindmap.ai.hint.newline" => " Newline [Shift+Enter] ",
        "mindmap.ai.hint.return_tree" => "[NORMAL] Return Tree [Esc] ",
        "mindmap.ai.hint.input" => " Input [i/Enter] ",
        "mindmap.ai.hint.scroll" => " Scroll [hjkl/Arrows] ",
        // ── Confirmation dialogs ────────────────────────────
        "dialog.close.title" => "Confirm close",
        "dialog.close.verb" => "Close",
        "dialog.close.body" => "Its history stays available in the session list.",
        "dialog.close.confirm" => "Close [Enter/y]",
        "dialog.delete.title" => "Confirm deletion",
        "dialog.delete.verb" => "Delete",
        "dialog.delete.body" => "This cannot be undone.",
        "dialog.delete.active_conversation" => {
            "active conversation '{title}' (closing will interrupt the running session)"
        }
        "dialog.delete.confirm" => "Delete [Enter/y]",
        "dialog.cancel" => "Cancel [Esc/n]",
        "dialog.cancel.esc" => "Cancel [Esc]",
        "dialog.close.esc" => "Close [Esc]",
        "dialog.error" => "Could not {action}: {error}",
        "dialog.quit.title" => "Quit Teshi?",
        "dialog.quit.body" => "Quit Teshi and return to the shell?",
        "dialog.quit.body_dirty" => "You have unsaved changes, quit anyway?",
        "dialog.quit.body_daemon" => {
            "Exit Teshi UI and return to the shell? The background daemon keeps running."
        }
        "dialog.quit.body_daemon_dirty" => {
            "You have unsaved changes. Exit Teshi UI anyway? (Background daemon keeps running.)"
        }
        "dialog.quit.body_daemon_active" => {
            "{active} agent(s) are running in the background. Exiting the UI will not interrupt them; reopen teshi anytime to resume."
        }
        "dialog.quit.body_daemon_active_approval" => {
            "{active} agent(s) running in the background ({approval} awaiting approval). Exiting the UI will not interrupt them; reopen teshi anytime to resume."
        }
        "dialog.quit.yes" => "[Yes]",
        "dialog.quit.no" => "[No]",
        "status.daemon_build_mismatch" => {
            "Agent daemon is running a different build; run 'teshi daemon restart' when idle"
        }
        "dialog.interrupt.title" => "Interrupt the current run?",
        "dialog.interrupt.body" => "The turn ends; the session and its answer are kept.",
        "dialog.interrupt.hint" => "Enter select · y interrupt · Esc/n keep running",
        "dialog.interrupt.confirm" => "[Interrupt]",
        "dialog.interrupt.continue" => "[Continue]",
        "approval.title" => " Approval Mode ",
        "approval.title_override" => " Approvals (environment override: Auto) ",
        "approval.badge.prefix" => "Approval: ",
        "approval.badge.env" => "env",
        "approval.mode.manual" => "Manual",
        "approval.mode.auto" => "Auto",
        "approval.mode.bypass" => "Bypass",
        "approval.desc.manual" => "Queue changes and wait for user approval (Y/N)",
        "approval.desc.auto" => "Auto-accept all changes without manual intervention",
        "approval.desc.bypass" => "Bypass approval entirely — changes applied immediately",
        // ── External change and change summary overlays ─────
        "external_change.title" => "Feature changed on disk",
        "external_change.body" => "Detected external updates for {file}.",
        "external_change.reload" => "Reload [Enter] ",
        "external_change.keep" => "Keep [Esc]",
        "change_summary.title" => "Change Summary",
        "change_summary.jump" => "Jump [Enter] ",
        // ── Requirements action bar ─────────────────────────
        "req.edit" => " Edit",
        "req.edit.key" => " Edit [e]",
        "req.preview" => " Preview",
        "req.preview.esc" => " Preview [Esc]",
        "req.actions" => " Actions",
        "req.actions.space" => " Actions [Space]",
        "req.new" => " New",
        "req.new.doc.key" => " New doc [n]",
        "req.new.doc.ctrl" => " New doc [Ctrl+n]",
        "req.point" => " Point",
        "req.point.key" => " Point [n]",
        "req.filter" => " Filter",
        "req.filter.key" => " Filter [i]",
        "req.issue_filter.open" => "Open",
        "req.issue_filter.all" => "All",
        "req.issue_filter.bug" => "Bug",
        "req.issue_filter.chip.open" => " Open",
        "req.issue_filter.chip.all" => " All",
        "req.issue_filter.chip.bug" => " Bug",
        "req.issue_filter.key.open" => " Open [f]",
        "req.issue_filter.key.all" => " All [f]",
        "req.issue_filter.key.bug" => " Bug [f]",
        "req.issue_filter.title.open" => " · Open",
        "req.issue_filter.title.all" => " · All",
        "req.issue_filter.title.bug" => " · Bug",
        "req.iteration" => " Iteration",
        "req.iteration.key" => " Iteration [I]",
        "req.priority" => " Priority",
        "req.priority.key" => " Priority [Ctrl+p]",
        "req.scope" => " Scope",
        "req.scope.key" => " Scope [o]",
        "req.view" => " View",
        "req.view.key" => " View [g]",
        "req.completed" => " Completed",
        "req.completed.key" => " Completed [H]",
        "req.reload" => " Reload",
        "req.reload.key" => " Reload [R]",
        "req.save.ctrl" => " Save [Ctrl+s]",
        // ── Slash command descriptions ──────────────────────
        "command.new" => "Start a new session",
        "command.help" => "Open the User Guide and shortcut reference",
        "command.exit" => "Exit Teshi",
        "command.resume" => "Resume the most recent session",
        "command.retry" => "Continue an interrupted ACP task",
        "command.copy" => "Copy last N assistant responses to clipboard",
        "command.copy-code" => "Copy code block N from the last assistant response",
        "command.auth" => "Authenticate or manage credentials for the active provider",
        "command.paste" => "Paste clipboard text or image into the composer",
        "command.details" => "Expand or collapse thinking and tool details",
        "command.fold" => "Expand or collapse the latest turn's process",
        "command.unqueue" => "Restore the latest queued message for editing",
        "command.rename" => "Rename this conversation (/rename --clear to reset)",
        "command.models" => "Open model settings",
        "command.sessions" => "Browse saved sessions",
        "command.project" => "Open or switch the active project",
        "command.worktree" => "Create a git worktree and work in it from this chat",
        "command.workspace" => "Inspect and switch workspaces",
        "command.dir" => "Pick a working directory for this chat",
        "command.approval" => "Agent approval settings (/approval local for Teshi policy)",
        "command.agent" => "Select session Agent (Native or installed ACP)",
        "command.acp" => "Manage installed ACP Agents",
        "command.settings" => "Select ACP model, mode, thinking and other settings",
        "command.preferences" => "Teshi settings: UI language and AI prompt sections",
        "command.agent-profile" => "Select Native agent profile",
        "command.generate" => "Start requirements → test points → scenarios generation",
        "command.continue" => "Continue generation after approving test points",
        // ── Explore and MindMap content panes ───────────────
        "features.title.search" => "Features [/] Search",
        "features.title.count" => "Features ({count}) [/] File search",
        "features.title.prefix" => "Features ",
        "features.loading" => "Loading...",
        "features.empty.scanning" => "Scanning Feature files...",
        "features.empty.none" => "(no features)",
        "features.empty.indexing" => "Indexing tags...",
        "features.empty.tags_search" => "No files match both tags and search",
        "features.empty.tags" => "No files match the selected tags",
        "features.empty.requirement" => "No Features linked to the selected requirement.",
        "features.empty.search" => "No files match the search",
        "scenarios.title" => "Scenarios ({count})",
        "scenarios.empty.select" => "Select a Feature; content loads on demand",
        "scenarios.deleted" => " (deleted Feature; see Git diff)",
        "pane.feature_content" => "Feature content",
        "steps.pane" => "Steps",
        "steps.empty" => " (no steps)",
        "explore.feature" => " Feature",
        "explore.background" => " Background",
        "explore.background_label" => " Background:",
        "explore.examples" => " Examples:",
        "mindmap.pane.current" => "MindMap [current Feature]",
        "mindmap.pane" => "MindMap",
        "mindmap.filtered" => "[filtered]",
        "mindmap.highlighted" => "[highlighted]",
        "mindmap.budget" => {
            "This Feature exceeds the interactive MindMap budget. Its scenarios \
             and steps remain available in Explore."
        }
        "mindmap.empty.title" => "No Gherkin steps to map yet.",
        "mindmap.empty.hint" => {
            "Press [4] to browse or create .feature files in Explore, or press [p] to open the AI panel."
        }
        "mindmap.preview.empty" => "Select a step in the MindMap tree to preview its scenario.",
        "mindmap.dropdown.title" => "Switch Scenario Location",
        "mindmap.dropdown.open" => "Open ",
        "mindmap.dropdown.open.key" => "Open [Enter] ",
        "mindmap.dropdown.scenario" => "Scenario",
        "mindmap.dropdown.background" => "Background",
        "mindmap.ai.select" => "Select a Gherkin step first to prepare an AI draft",
        "mindmap.ai.review" => {
            "Review this Gherkin step and its scenario context. Suggest edge cases or improvements."
        }
        "mindmap.status.select_step" => "Select a Gherkin step node first",
        "mindmap.status.single_location" => {
            "This step appears in only one scenario (press [e] to open in Explore)"
        }
        "mindmap.status.opened_in_explore" => "Opened {scenario} in Explore ({file})",
        "preview.pane" => "Scenario Preview",
        // ── Session browser ─────────────────────────────────
        "sessions.title" => " Sessions · {project} · {count} ",
        "sessions.title.legacy" => " Legacy / Unassigned · {count} ",
        "sessions.hint.legacy" => " Loading keeps history unassigned.",
        "sessions.hint.scope" => " Active project only. /sessions legacy for old history.",
        "sessions.empty" => "  No saved sessions.",
        "sessions.empty.hint" => "  Type /new to start a session that will be saved.",
        "sessions.row" => " {marker} {title}  ·  {count} msgs  ·  {size}",
        "sessions.row.meta" => "     {dir}  ·  {age}  ·  {model}",
        "sessions.unassigned" => "unassigned",
        "sessions.load" => "Load [Enter] ",
        "sessions.delete" => "Delete [dd/Del] ",
        "age.just_now" => "just now",
        "age.minutes" => "{n}m ago",
        "age.hours" => "{n}h ago",
        "age.days" => "{n}d ago",
        // ── Test Points tab ─────────────────────────────────
        "tp.tree.title" => "Test points ({filter})",
        "tp.canvas.title" => "Test Points MindMap ({filter})",
        "tp.canvas.empty" => {
            "No test points yet. Press [a] to add one or [S] to sync from features."
        }
        "tp.filter.all" => "all",
        "tp.filter.uncovered" => "uncovered",
        "tp.filter.linked" => "linked",
        "tp.filter.passed" => "passed",
        "tp.filter.failed" => "failed",
        "tp.filter.proposed" => "proposed",
        "tp.filter.approved" => "approved",
        "tp.filter.rejected" => "rejected",
        "tp.filter.needs_review" => "needs review",
        "tp.tree.empty" => "No test points yet. Press [a] to add or [S] to sync.",
        "tp.fe.title" => "FE Requirements [/] Search",
        "tp.fe.all" => "All requirements",
        "tp.fe.empty" => "No test point links a requirement yet.",
        "tp.fe.no_match" => "No FE requirement matches the search.",
        "tp.fe.btn.toggle" => " FE Sidebar",
        "tp.fe.btn.toggle.key" => " FE [Ctrl+G]",
        "tp.canvas.empty_filter" => {
            "No test points match filter \"{filter}\". Press [f] to cycle filter."
        }
        "tp.canvas.empty_fe_filter" => {
            "No test points match the active requirement / \"{filter}\" filter."
        }
        "tp.canvas.badge.zoom" => "[ZOOM]",
        "tp.canvas.badge.edit" => "[EDIT]",
        "tp.canvas.wheel_horizontal" => "Canvas swipe/wheel axis: horizontal (↔)",
        "tp.canvas.wheel_vertical" => "Canvas swipe/wheel axis: vertical (↕)",
        "pane.crumb.tp.fe" => "Test Points › FE",
        "tp.status.uncovered" => "Uncovered",
        "tp.status.linked" => "Linked",
        "tp.status.running" => "Running",
        "tp.status.passed" => "Passed",
        "tp.status.failed" => "Failed",
        "tp.status.blocked" => "Blocked",
        "tp.review.proposed" => "Proposed",
        "tp.review.approved" => "Approved",
        "tp.review.rejected" => "Rejected",
        "tp.review.needs_review" => "Needs review",
        "tp.details.title.edit" => "Inspector [INSERT]",
        "tp.details.title" => "Inspector",
        "tp.details.empty" => "Select a node on the MindMap canvas.",
        "tp.details.empty_project" => {
            "Add a test point with [a] or extract scenarios from .feature files with [S]."
        }
        "tp.details.unavailable" => "Selected test point is unavailable.",
        "tp.branch.root" => "Project root",
        "tp.branch.group" => "Branch",
        "tp.branch.points_total" => "{total} test points · {linked} linked · {uncovered} uncovered",
        "tp.branch.exec_summary" => "{passed} passed · {failed} failed",
        "tp.branch.children" => "Direct children: {n}",
        "tp.branch.scenarios" => "{n} linked scenarios",
        "tp.branch.empty" => "No test points in this project yet.",
        "tp.branch.hint" => {
            "Use [g] to scaffold uncovered points, [r] to run linked scenarios, or [a] to add a child."
        }
        "tp.steps.more" => "… +{n} more steps",
        "tp.field.title" => "Title",
        "tp.field.note" => "Note",
        "tp.field.objective" => "Objective",
        "tp.field.preconditions" => "Preconditions",
        "tp.field.expected" => "Expected",
        "tp.field.hierarchy" => "Path",
        "tp.no_scenario_hint" => {
            "No scenario linked yet. Press [g] to scaffold a Gherkin scenario."
        }
        "tp.realized" => "Realized scenarios [o]:",
        "tp.line" => "line {n}",
        "tp.excerpts.title" => "Requirement links [Enter]:",
        "tp.excerpts.empty" => "No linked requirements",
        "tp.excerpt.ok" => "ok",
        "tp.excerpt.stale" => "stale",
        "tp.status.no_points" => {
            "No test points yet — press [a] to add one or [S] to extract from features"
        }
        "tp.status.no_selection" => "No test points under selection — press [a] to add one",
        "tp.status.already_linked" => {
            "Selected test point(s) already have linked scenarios ([o] open / [r] run)"
        }
        "tp.status.scaffolded" => {
            "Scaffolded {count} scenario(s) in {file} — press [o] to open or [r] to run"
        }
        "tp.status.all_synced" => {
            "All existing .feature scenarios are already linked to test points"
        }
        "tp.status.synced" => "Extracted {count} scenario(s) from .feature files into MindMap",
        "tp.status.no_linked_to_run" => "No linked scenarios yet — press [g] to scaffold one",
        "tp.status.no_scenario_to_open" => {
            "No linked scenario for this test point — press [g] to scaffold one"
        }
        "tp.status.feature_not_found" => "Linked feature '{file}' was not found in the project",
        "tp.status.load_feature_failed" => "Could not open '{file}': {err}",
        "tp.status.no_excerpt" => "No linked requirement for this test point",
        "tp.status.select_node_to_edit" => "Select a branch or test point node to edit",
        "tp.status.deleted_node" => "Deleted test point node '{name}' ([u] undo)",
        "tp.status.undid" => "Undid Test Points edit ([Ctrl+R] redo)",
        "tp.status.redid" => "Redid Test Points edit",
        "tp.status.running_first_feature" => {
            "Running {count} scenario(s) in {file} ({other} more in other features)"
        }
        // ── Model profiles ──────────────────────────────────
        "model.panel.title" => " Model Profiles ",
        "model.panel.add" => " Add Model Profile ",
        "model.panel.edit" => " Edit Model Profile ",
        "model.empty" => "  No model profiles found.",
        "model.empty.hint" => "  Press 'a' to add one, or place a TOML file in",
        "model.active" => "  [ACTIVE]",
        "model.add" => "Add [a] ",
        "model.edit" => "Edit [e] ",
        "model.delete" => "Del [dd/Del] ",
        "model.use" => "Use [Enter] ",
        "model.form.save" => "Save [Enter] ",
        "model.form.type_here" => "(type here...)",
        "model.form.empty" => "(empty)",
        "model.field.name" => "Name",
        "model.field.provider" => "Provider",
        "model.field.model" => "Model",
        "model.field.base_url" => "Base URL",
        "model.field.api_key" => "API Key",
        "model.field.max_tokens" => "Max Tokens",
        "model.field.temperature" => "Temperature",
        // ── Auth overlay ────────────────────────────────────
        "auth.title" => " Auth Management ",
        "auth.add.title" => "Add Provider",
        "auth.add.hint" => "Use 'teshi auth login' from the CLI to add a provider API key.",
        "auth.remove.title" => "Remove Provider: {provider}",
        "auth.remove.hint" => "Use 'teshi auth remove <provider>' from the CLI to remove.",
        "auth.overview.title" => "Model Profiles (shared store)",
        "auth.empty" => "  No model profiles configured.",
        "auth.empty.hint" => "  Use 'teshi auth login' or press m to add one.",
        "auth.active_id" => "  Active id: ",
        "auth.key" => " key: ",
        // ── Project picker and switch overlays ──────────────
        "project.recent.empty" => "No recent projects",
        "project.picker.hint" => {
            "[O] Open path · [W] Workspaces · ↑/↓ select · Enter open · Esc cancel"
        }
        "project.open" => " Open project ",
        "project.open_path" => " Open project path ",
        "project.open_path.prompt" => "Type a project directory and press Enter:",
        "project.open_path.hint" => "Enter open · Backspace edit · Esc cancel",
        "project.dirty.title" => " Resolve project state ",
        "project.dirty.body" => "Unsaved project state must be resolved first.",
        "project.dirty.hint" => "[S] Save and switch   [D] Discard and switch   [Esc] Cancel",
        "project.busy.title" => " Stop project tasks ",
        "project.busy.body" => "A project-owned task is still running.",
        "project.busy.hint" => "[S] Stop tasks and switch   [Esc] Cancel",
        "project.busy.wait" => "Wait for owned tasks to exit before switching.",
        // ── Workspace overlay ────────────────────────────────
        "workspace.panel.browse" => " Workspaces ",
        "workspace.panel.detail" => " {name} ",
        "workspace.panel.empty" => "No workspaces yet",
        "workspace.panel.open_short" => "Open [↵]",
        "workspace.panel.new" => "New [n]",
        "workspace.panel.inspect" => "Inspect [i]",
        "workspace.panel.add_member_btn" => "+Dir [m]",
        "workspace.panel.create_worktree_btn" => "+Worktree [w]",
        "workspace.panel.archive_member_btn" => "-Dir [x]",
        "workspace.panel.add_ref_btn" => "+Ref [a]",
        "workspace.panel.remove_ref_btn" => "-Ref [x]",
        "workspace.panel.rename_btn" => "Rename [r]",
        "workspace.panel.delete_btn" => "Delete [d]",
        "workspace.panel.back" => "Back [Esc]",
        "workspace.panel.counts" => "({members} directories, {refs} refs)",
        "workspace.panel.meta" => "ID: {id} · Ports: {ports}",
        "workspace.panel.meta_target" => " · Target: {dir}",
        "workspace.panel.initializing" => "Running workspace.toml initialization…",
        "workspace.panel.missing" => "missing",
        "workspace.panel.ref" => "ref",
        "workspace.panel.create" => " New workspace ",
        "workspace.panel.create.name" => "Name",
        "workspace.panel.create.dir" => "Directory",
        "workspace.panel.create.notes" => {
            "Tab/↑↓ switch fields · Ctrl+U clear · Enter create · Esc cancel"
        }
        "workspace.panel.create.confirm" => "Create [Enter]",
        "workspace.panel.add_member" => " Add directory to {name} ",
        "workspace.panel.add_member.dir" => "Directory",
        "workspace.panel.add_member.notes" => "Ctrl+U clear · Enter attach · Esc cancel",
        "workspace.panel.add_member.confirm" => "Add [Enter]",
        "workspace.panel.create_worktree" => " Create worktree ",
        "workspace.panel.create_worktree.branch" => "Branch",
        "workspace.panel.create_worktree.base" => "Base",
        "workspace.panel.create_worktree.path" => "Path",
        "workspace.panel.create_worktree.notes" => {
            "Tab/↑↓ switch fields · Base empty = HEAD · Enter create & open · Esc cancel"
        }
        "workspace.panel.create_worktree.confirm" => "Create & Enter [Enter]",
        "workspace.panel.rename" => " Rename {name} ",
        "workspace.panel.rename.field" => "Name",
        "workspace.panel.rename.notes" => "Ctrl+U clear · Enter save · Esc cancel",
        "workspace.panel.rename.confirm" => "Rename [Enter]",
        "workspace.panel.add_ref" => " Add reference directory ",
        "workspace.panel.add_ref.path" => "Path",
        "workspace.panel.add_ref.label" => "Label",
        "workspace.panel.add_ref.notes" => {
            "Tab/↑↓ switch fields · Ctrl+U clear · Enter add · Esc cancel"
        }
        "workspace.panel.add_ref.confirm" => "Add [Enter]",
        "workspace.panel.delete" => " Unregister workspace ",
        "workspace.panel.delete.body" => "Unregister '{name}'? Directories stay on disk.",
        "workspace.panel.remove_ref" => " Remove reference ",
        "workspace.panel.remove_ref.body" => "Remove reference '{label}'?",
        "workspace.panel.remove_ref.confirm" => "Remove [Enter/y]",
        "workspace.panel.archive_member" => " Remove directory ",
        "workspace.panel.archive_member.body_plain" => {
            "Remove '{name}' from this workspace? The directory stays on disk."
        }
        "workspace.panel.archive_member.body_worktree" => {
            "Archive worktree '{name}'? The worktree directory will be removed; its git branch is kept."
        }
        "workspace.panel.archive_member.confirm" => "Remove [Enter/y]",
        "workspace.sidebar.unspecified" => "Unspecified",
        // ── Lightweight directory picker ───────────────────
        "dir.picker.title" => " Working directory ",
        "dir.picker.empty" => "No directories found",
        "dir.picker.worktree_tag" => "worktree",
        "dir.picker.unassigned_hint" => "No directory (shared across workspaces)",
        "dir.picker.open_btn" => "Select [↵]",
        "dir.picker.input_btn" => "Path [o]",
        "dir.picker.worktree_btn" => "+Worktree [w]",
        "dir.picker.input_title" => " Enter directory path ",
        "dir.picker.input_field" => "Directory",
        "dir.picker.input_notes" => "Ctrl+U clear · Ctrl+W delete word · Enter select · Esc back",
        "dir.picker.input_confirm" => "Use [Enter]",
        "dir.picker.error.empty" => "Directory path cannot be empty",
        "dir.picker.error.invalid" => "Directory unavailable: {error}",
        "project.switch.to" => "Switch to {path}",
        // ── Requirements tree and editor ────────────────────
        "req.scope.all" => "All projects",
        "req.scope.none" => "No project",
        "req.scope.current" => "Current project",
        "req.scope.workspace" => "Workspace {name}",
        "req.view.iteration" => "Iteration",
        "req.view.folders" => "Folders",
        "req.view.path" => "Path",
        "req.iteration.all" => "All",
        "req.iteration.unassigned" => "Unassigned",
        "req.states.all" => " · All states",
        "req.states.pending" => " · Pending only",
        "req.tree.title" => "{status} · [/] Search",
        "req.tree.status" => "{scope} · {view} · Iteration: {iteration}",
        "req.tree.identity_error" => "Project identity: {error}",
        "req.tree.none" => {
            "No requirement artifacts. Ctrl+n to create. Scope [o]: all / no project."
        }
        "req.tree.no_match" => {
            "No requirements match /{query}\nEsc: clear search   Enter: keep filter"
        }
        "req.tree.empty" => {
            "No requirements in this scope.\no: change scope   b: link selected\n\
             Ctrl+n: create for current project"
        }
        "req.tree.empty_workspace" => {
            "No requirements in workspace {name}.\no: change scope   b: link selected\n\
             Ctrl+n: create for workspace {name}"
        }
        "req.editor.title" => "Requirement",
        "req.source.title" => "Source",
        "req.missing_suffix" => " (missing file)",
        "req.missing_file" => "Indexed document file is missing on disk.",
        "req.priority.title" => " Priority: {value} ",
        "req.priority.unset" => "Unset",
        "req.linked.title" => "Linked test points",
        "req.linked.select" => "Select a requirement to see its test points.",
        "req.linked.restore" => "Restore the missing file and reload [R].",
        "req.linked.save_first" => "Save the requirement [Ctrl+S] before adding a point.",
        "req.linked.content" => "Add a heading or body, then save [Ctrl+S].",
        "req.linked.empty" => "No test points yet. New points link to this requirement.",
        "req.linked.add" => "Add test point",
        "req.linked.add.key" => "Add test point [a]",
        "req.linked.edit" => "[EDIT]",
        "req.linked.title_input" => "Title",
        "req.linked.cancel" => "Cancel [Esc]",
        "req.linked.cancelled" => "Empty title · no changes saved",
        "req.linked.done" => "Save [Enter]",
        "req.linked.back" => "Back [Esc]",
        "req.linked.preview" => "Choose a document in the tree or create a requirement.",
        "req.status.planned" => "[planned]",
        "req.status.implemented" => "[implemented]",
        "req.status.verified" => "[verified]",
        // ── Agent panels ────────────────────────────────────
        "agent.panel.select" => " Select Agent for this session ",
        "agent.panel.installed" => " Installed ACP Agents ({count}) ",
        "agent.panel.registry" => " Official ACP Registry ({count} agents) ",
        "agent.panel.title" => " Agents ",
        "agent.install" => "Install [Enter] ",
        "agent.use" => "Use [Enter] ",
        "agent.registry.browse" => "Registry [i] ",
        "agent.native" => "Teshi Native",
        "agent.selected" => " [selected]",
        "agent.installed" => "[installed]",
        "agent.available" => "[available]",
        "agent.no_description" => "No description",
        "agent.registry.loading" => "Loading official ACP Registry...",
        "agent.registry.empty" => "No agents published in the registry",
        "agent.installed.empty" => "No ACP agents installed · press i to browse the Registry",
        "agent.empty" => "No agents available",
        "agent.config.title" => " Agent Configuration ",
        "agent.apply" => "Apply [Enter] ",
        "agent.profile.no_desc" => "(no description)",
        "agent.profile.none" => "  No profiles",
        "agent.profile.empty" => "No profile selected",
        "agent.profile.section" => "Profile",
        "agent.profile.name" => "  Name: ",
        "agent.profile.description" => "  Description: ",
        "agent.profile.empty_value" => "(empty)",
        "agent.prompt.section" => "System Prompt (preview)",
        "agent.config.section" => "Configuration",
        "agent.tools.all" => "all tools",
        "agent.tools.none" => "none",
        "agent.tools.enabled" => "{count} enabled",
        "agent.tools.label" => "  Tools: ",
        "agent.skills.hint" => "(configured in agent.yaml)",
        "agent.skills.label" => "  Skills: ",
        "agent.model.active" => "(active model profile)",
        "agent.model.label" => "  Model: ",
        "agent.apply_hint" => "Enter apply · Esc close",
        // ── Chat panel and composer ─────────────────────────
        "chat.panel.title" => " AI Chat ",
        "chat.context.default_prompt" => "Analyze the attached context.",
        "draft.pasted_text" => "Pasted text #{number}",
        "draft.pasted_text_lines" => "Pasted text #{number} +{lines} lines",
        "chat.mention.last_fail_empty" => "No failed runs yet",
        "chat.mention.category.issue" => "Requirements ({count})",
        "chat.mention.category.tp" => "Test Points ({count})",
        "chat.mention.category.feature" => "Features ({count})",
        "chat.mention.current" => "[Viewing]",
        "chat.mention.no_matches" => "No matching context",
        "chat.session.prefix" => "· Session: ",
        "chat.agent.suffix" => "· Agent: {name} ",
        "chat.greeting" => "Welcome to AI Chat! Type a message below and press Enter.",
        "chat.greeting.embedded" => "Welcome to AI Chat!",
        "chat.hint.preselected" => {
            "Agent preselected; not connected. Focus the input to start, or use /agent."
        }
        "chat.hint.no_agent" => {
            "No agent selected. Use /agent to choose, or focus the input to use Teshi Native."
        }
        "chat.hint.auth" => {
            "Note: Run 'teshi auth login' or set TESHI_LLM_API_KEY to enable AI responses."
        }
        "chat.ready" => "Ready",
        "chat.agent_native" => " Agent Native ▾ ",
        "chat.agent" => " Agent ▾ ",
        "chat.model" => " Model {model} ▾ ",
        "chat.model.select" => "Select",
        "chat.waiting" => "Waiting for agent…",
        "chat.activity" => "Activity",
        "chat.thinking" => "Thinking",
        "chat.thought" => "Thought",
        "chat.replying" => "Replying…",
        "chat.stream.tokens.one" => " ({tokens} token)",
        "chat.stream.tokens.other" => " ({tokens} tokens)",
        "chat.stream.speed.one" => " ({tokens} token · {speed} tok/s)",
        "chat.stream.speed.other" => " ({tokens} tokens · {speed} tok/s)",
        "chat.role.you" => "You",
        "chat.role.teshi" => "Teshi",
        "chat.queued" => "Queued {count}: ",
        "chat.queued.tail" => " · /unqueue to edit · {state}",
        "chat.queue.more" => "Enter queues · Alt+Enter send now",
        "chat.queue.resume" => "Enter to resume queue",
        "chat.queue.btn.send_now" => " ▶ Now ",
        "chat.queue.btn.edit" => " Edit ",
        "chat.queue.overflow" => "… +{count} more queued",
        "chat.sessions_loading" => "Loading conversations…",
        "chat.image.loading" => "Loading image…",
        "chat.image.error" => "Cannot show image: {reason}",
        "chat.image.scroll" => "Scroll to show the image",
        "chat.scroll.jump_bottom" => " ↓ Jump to bottom ",
        "chat.scroll.jump_streaming" => " ↓ New output · Jump to bottom ",
        "chat.scroll.jump_compact" => " ↓ Latest ",
        "chat.composer.send" => " Send ↵  ",
        "chat.composer.send.compact" => " ↵ ",
        "chat.composer.queue" => " Queue ↵ ",
        "chat.composer.queue.compact" => " +↵ ",
        "chat.composer.send_now" => " ⚡ Now ",
        "chat.composer.send_now.compact" => " ⚡ ",
        "chat.composer.stop" => " ■ Stop  ",
        "chat.composer.stop.compact" => " ■ ",
        "chat.queue.btn.send_now.compact" => " ⚡ ",
        "chat.queue.btn.edit.compact" => " ✎ ",
        "chat.chats_back" => " ‹ Chat ",
        "chat.new.compact" => "+ New",
        "chat.close.compact" => "Close",
        "chat.agent.compact" => "Agent",
        "chat.model.compact" => "Model",
        "chat.composer.placeholder" => "Type a message (Ctrl+O open editor)",
        "chat.composer.placeholder.busy" => "Type follow-up (Enter queue · Alt+Enter send now)",
        "chat.composer.trigger.acp" => "# ACP",
        "chat.composer.trigger.model" => "$ Model",
        "chat.composer.trigger.slash" => "/ Command",
        "chat.composer.newline_hint" => "Ctrl+J newline",
        "chat.history.title" => " Prompt history ",
        "chat.history.scope.session" => " Current chat ",
        "chat.history.scope.all" => " All chats ",
        "chat.history.filter" => "Filter: ",
        "chat.history.empty.session" => "No prompts in this chat yet (Tab for all chats)",
        "chat.history.empty.all" => "No matches",
        "chat.history.select" => "Enter select  ",
        "chat.history.toggle_all" => "Tab all chats  ",
        "chat.history.toggle_session" => "Tab current chat  ",
        "chat.history.cancel" => "Esc cancel",
        "chat.continue_button" => " ▶ Continue ",
        "chat.chats.title" => " Chats ",
        "chat.new" => " New [a]",
        "chat.close" => " Close [x]",
        "chat.settle" => " Settle",
        "chat.settle.key" => "✓ Settle [s]",
        "chat.reopen" => " Reopen",
        "chat.reopen.key" => "↺ Reopen [s]",
        "chat.sidebar.search" => "Filter chats…",
        "chat.sidebar.working" => "Working",
        "chat.sidebar.draft" => "Draft",
        "chat.sidebar.awaiting_approval" => "◆ Approval",
        "chat.sidebar.awaiting_approval_compact" => "◆ Ask",
        "chat.sidebar.settled" => "Settled",
        "chat.sidebar.done" => "✓ Done",
        "chat.sidebar.no_matches" => "No matching sessions",
        "chat.sidebar.show_more" => "▾ +{count} more",
        "chat.sidebar.show_less" => "▴ Collapse",
        "chat.pick_session" => "Select a conversation",
        "chat.send" => " Send",
        "chat.send.key" => " Send [Enter]",
        "chat.focus" => " Focus",
        "chat.focus.key" => " Focus [i/Enter]",
        "chat.blur" => " Blur",
        "chat.blur.key" => " Blur [Esc]",
        "chat.model_chip" => " Model",
        "chat.model_chip.key" => " Model [m]",
        "chat.chats_chip" => " Chats",
        "chat.chats_chip.key" => " Chats [Ctrl+g]",
        "mode.chats" => "[CHATS] ",
        "chat.hint.chats_normal" => "Esc then j/k scroll",
        "chat.hint.chats_browse" => {
            "j/k move · h/l level · Space fold · Enter open · n attention · s settle · / search · z settled"
        }
        "chat.hint.chats_search" => "Type to filter chats · ↑↓ select · Enter open · Esc clear",
        "chat.hint.normal_sidebar" => {
            "h chats · j/k/l/Arrows scroll · g/G ends · Ctrl+D/U half · [/] chat"
        }
        "chat.hint.normal" => "hjkl/Arrows scroll · g/G ends · [/] chat · n/Alt+N attention",
        "chat.pending.title" => " Pending Agent Change ",
        "chat.permission.unknown" => "Agent supplied no tool details",
        "dialog.switch.title" => "Stop this turn and switch agents?",
        "dialog.switch.body" => "Switching resets the ACP session. Chat history is kept.",
        "dialog.switch.confirm" => "[Stop & switch]",
        "editor.source" => " Source [F4]",
        "explore.stop" => " Stop [x]",
        "status.run_stopped" => "Test run stopped",
        "status.stopping" => "Stopping test run…",
        "status.no_run" => "No active run",
        "status.no_failed" => "No failed scenarios in this selection",
        "chat.permission.title" => " ACP permission requested ",
        "chat.change.accept" => " Accept",
        "chat.change.reject" => " Reject",
        "chat.change.diff" => " Diff",
        "chat.change.summary" => " Summary",
        "chat.change.more_lines" => "… +{n} more lines",
        "chat.permission.inline_title" => "  ◆ ACP agent requests permission",
        "chat.permission.allow" => " Allow [Enter]",
        "chat.permission.allow_compact" => " [Enter]",
        "chat.permission.remember" => " Remember [w]",
        "chat.permission.remember_compact" => " [w]",
        "chat.permission.reject" => " Reject [Esc]",
        "chat.permission.reject_compact" => " [Esc]",
        "chat.permission.hint" => "    Enter: allow · w: remember · Esc: reject · j/k: move",
        "chat.permission.scope.workspace" => "workspace",
        "chat.permission.scope.folder" => "folder",
        // ── Requirement overlays ────────────────────────────
        "req.overlay.unsaved.title" => "Unsaved requirement",
        "req.overlay.unsaved.body" => "{title} has unsaved changes.",
        "req.overlay.save" => "[S] Save",
        "req.overlay.discard" => "[D] Discard",
        "req.overlay.cancel" => "[Esc] Cancel",
        "req.overlay.select" => "Select [Enter]",
        "req.overlay.toggle" => "Toggle [Space]",
        "req.overlay.save_enter" => "Save [Enter]",
        "req.overlay.add" => "Add [Enter]",
        "req.overlay.confirm" => "Confirm [Enter]",
        "req.overlay.delete" => "Delete [Enter]",
        "req.overlay.color" => "Color [c]",
        "req.overlay.front" => "Front [f]",
        "req.overlay.next_field" => "Next field [Tab]",
        "req.overlay.field.name" => "Name",
        "req.overlay.field.condition" => "Condition",
        "req.overlay.filter.title" => "Filter iteration",
        "req.overlay.folders.title" => "Folders of {title}",
        "req.overlay.folders.none" => {
            "No folders yet. Close, select Inbox, and choose New folder…."
        }
        "req.overlay.folders.none_checked" => {
            "No folder checked: the requirement is listed in Inbox."
        }
        "req.overlay.folders.checked" => "The requirement is listed in every checked folder.",
        "req.overlay.tags.title" => "Tags of {title}",
        "req.overlay.tags.new" => " ＋ New tag…",
        "req.overlay.tags.new_buffer" => " New tag: {buffer}",
        "req.overlay.tags.none" => "No tags yet.",
        "req.overlay.tags.note" => {
            "Tags belong to the document, so every project sees the same set."
        }
        "req.overlay.tags.no_color" => "no color",
        "req.overlay.tags.before" => "before title",
        "req.overlay.tags.after" => "after title",
        "req.overlay.folder.new" => "New folder",
        "req.overlay.folder.new_child" => "New subfolder in {parent}",
        "req.overlay.folder.hint" => "Use / to create nested folders, e.g. Chat/Archive.",
        "req.overlay.rename.query" => "Rename saved query",
        "req.overlay.rename.folder" => "Rename folder",
        "req.overlay.rename.hint" => "Requirements and queries keep their references.",
        "req.overlay.query.matches_one" => "Matches 1 requirement",
        "req.overlay.query.matches" => "Matches {count} requirements",
        "req.overlay.query.error" => "! {error}",
        "req.overlay.query.help1" => "Fields: status, priority, iteration, title, folder",
        "req.overlay.query.help2" => "& = and, | = or, ! = not; & binds tighter than |",
        "req.overlay.query.help3" => "Example: status=planned & priority=P1 | folder=AI/Chat",
        "req.overlay.query.edit" => "Edit saved query",
        "req.overlay.query.new" => "New saved query",
        "req.overlay.query.delete.title" => "Delete saved query",
        "req.overlay.query.delete.body" => "Delete saved query '{name}'?",
        "req.overlay.query.delete.note" => "Requirements are not changed.",
        "req.overlay.folder.delete.title" => "Delete folder",
        "req.overlay.folder.delete.body" => "Delete folder '{name}' and its subfolders?",
        "req.overlay.folder.delete.none" => "No requirement returns to Inbox.",
        "req.overlay.folder.delete.one" => "1 requirement returns to Inbox.",
        "req.overlay.folder.delete.many" => "{n} requirements return to Inbox.",
        "req.overlay.folder.delete.note" => "Requirement documents are never deleted.",
        "req.overlay.requirement.delete.title" => "Delete requirement",
        "req.overlay.requirement.delete.body" => "Delete requirement '{title}' ({id})?",
        "req.overlay.requirement.delete.note1" => {
            "This removes it from the global requirement library."
        }
        "req.overlay.requirement.delete.note2" => {
            "Linked test points stay and become missing-source links."
        }
        "req.overlay.iteration.title" => "Set iteration",
        "req.overlay.iteration.field" => "Iteration",
        "req.overlay.iteration.hint" => "Leave it empty to mark the requirement Unassigned.",
        "req.overlay.priority.title" => "Requirement priority",
        "req.overlay.scope.title" => " Confirm generation source scope ",
        "req.overlay.scope.store" => "Requirement store: {path}",
        "req.overlay.scope.store_id" => "Store ID: {id}",
        "req.overlay.scope.iteration" => "Iteration scope: {filter}",
        "req.overlay.scope.project" => "Project scope: {scope}",
        "req.overlay.scope.confirm" => "Confirm [Enter] ",
        "req.overlay.scope.iteration_key" => "Iteration [i] ",
        "req.overlay.scope.uninitialized" => "(uninitialized)",
        "status.a_project_switch_is_already_being_prepared" => {
            "A project switch is already being prepared"
        }
        "status.acp_agents_move_enter_select_i_registry_esc_close" => {
            "ACP Agents: ↑↓ move · Enter select · i Registry · Esc close"
        }
        "status.acp_registry_unavailable_fetch_worker_stopped" => {
            "ACP Registry unavailable: fetch worker stopped"
        }
        "status.acp_registry_move_enter_install_esc_close" => {
            "ACP Registry: ↑↓ move · Enter install · Esc close"
        }
        "status.acp_agent_requests_permission_enter_to_allow_esc_to_reject" => {
            "ACP agent requests permission — Enter to allow, w to remember, Esc to reject"
        }
        "status.acp_install_failed_worker_stopped" => "ACP install failed: worker stopped",
        "status.acp_permission_request_is_no_longer_pending" => {
            "ACP permission request is no longer pending"
        }
        "status.acp_permission_has_no_allow_option" => "ACP permission has no allowing option",
        "status.acp_permission_remembered" => "Remembered ACP permission for this {scope}",
        "status.acp_permission_remember_failed" => "Could not remember ACP permission: {error}",
        "status.ai_cleared_filter" => "AI cleared filter",
        "status.ai_cleared_highlights" => "AI cleared highlights",
        "status.ai_error_llm_handle_not_available" => "AI error: LLM handle not available",
        "status.ai_error_background_llm_thread_has_exited" => {
            "AI error: background LLM thread has exited"
        }
        "status.ai_error_model_kept_calling_tools_after_final_response_limit" => {
            "AI error: model kept calling tools after final-response limit"
        }
        "status.ai_not_configured" => "AI not configured",
        "status.ai_preview_panel_closed" => "AI preview panel closed",
        "status.ai_request_cancelled" => "AI request cancelled",
        "explore.ai" => "AI draft [a]",
        "explore.ai.review" => "Review this Gherkin scenario and suggest a missing test case.",
        "explore.ai.diagnose" => {
            "Use the attached evidence to explain this result and suggest the next check."
        }
        "explore.ai.select" => "Select a scenario before preparing an AI draft.",
        "explore.ai.project" => {
            "Choose an AI conversation in this project, then press a in Explore."
        }
        "status.add_model" => "Add model",
        "status.agent_profiles_select_enter_apply_esc_close" => {
            "Agent profiles: ↑↓ select · Enter apply · Esc close"
        }
        "status.all_scenarios_folded" => "All scenarios folded",
        "status.already_on_that_project_active_work_was_preserved" => {
            "Already on that project; active work was preserved"
        }
        "status.approval_mode" => "Approval mode",
        "status.auth_panel_opened_press_esc_to_close" => "Auth panel opened. Press Esc to close.",
        "status.auth_showing_provider_status" => "Auth: showing provider status.",
        "status.back_to_tree_preview" => "Back to tree + preview",
        "status.background_run_started" => "Background run started",
        "status.cannot_approve_resolve_stale_links_or_review_state" => {
            "Cannot approve: resolve stale links or review state"
        }
        "status.cannot_close_the_last_agent" => "Cannot close the last agent",
        "status.cannot_reject_this_test_point" => "Cannot reject this test point",
        "status.chat_selection_is_no_longer_available" => "Chat selection is no longer available",
        "status.chat_sidebar_hidden" => "Chat sidebar hidden",
        "status.chat_sidebar_shown" => "Chat sidebar shown",
        "status.left_pane_hidden" => "Left pane hidden",
        "status.left_pane_shown" => "Left pane shown",
        "status.clipboard_is_empty" => "Clipboard is empty",
        "status.code_block_is_no_longer_available" => "Code block is no longer available",
        "status.completed_filter_applies_to_current_project_only" => {
            "Completed filter applies to Current project only"
        }
        "status.confirm_generation_source_scope_enter_confirm_esc_cancel_i_c" => {
            "Confirm generation source scope (Enter confirm · Esc cancel · i change iteration)"
        }
        "status.conversation_title_cannot_be_empty" => "Conversation title cannot be empty",
        "status.copy_works_on_steps_only" => "Copy works on steps only",
        "status.cycled_test_point_review_filter" => "Cycled test-point review filter",
        "status.delete_works_on_steps_or_scenario_headers" => {
            "Delete works on steps or scenario headers"
        }
        "status.deleted_feature_cannot_be_edited" => "Deleted Feature cannot be edited",
        "status.deleted_feature_cannot_be_run" => "Deleted Feature cannot be run",
        "status.deleted_step_is_read_only" => "Deleted Step is read-only",
        "status.deleted_node" => "Deleted node",
        "status.diff_view_explore_tab_shows_changes_d_to_close" => {
            "Diff view — explore tab shows changes. [D] to close."
        }
        "status.direct_no_review_generation_has_no_test_points_review_gate_s" => {
            "Direct (no-review) generation has no Test Points review gate; send the generation request to continue."
        }
        "status.edit_committed" => "Edit committed",
        "status.edit_the_fields_and_press_enter_to_save" => {
            "Edit the fields and press Enter to save."
        }
        "status.editing_active" => "Editing active",
        "status.enter_a_project_directory_or_press_esc_to_cancel" => {
            "Enter a project directory or press Esc to cancel"
        }
        "status.enter_editor_mode_first" => "Enter editor mode first",
        "status.exited_diff_view" => "Exited diff view",
        "status.explore_edit_mode" => "Explore edit mode",
        "status.explore_mode" => "Explore mode",
        "status.feature_load_deferred_save_edits_and_finish_pending_work_the" => {
            "Feature load deferred: save edits and finish pending work, then select again"
        }
        "status.feature_loaded_ast_and_mindmap_scope_current_feature" => {
            "Feature loaded; AST and MindMap scope: current Feature"
        }
        "status.fill_in_the_fields_and_press_enter_to_save" => {
            "Fill in the fields and press Enter to save."
        }
        "status.focus_returned_to_tree" => "Focus returned to tree",
        "status.focused_scenario" => "Focused scenario",
        "status.fold_works_inside_a_scenario" => "Fold works inside a scenario",
        "status.generation_canceled" => "Generation canceled",
        "status.generation_source_scope_confirmed" => "Generation source scope confirmed",
        "status.hiding_plaintext_secrets" => "Hiding plaintext secrets",
        "status.image_attached" => "Image attached",
        "status.image_removed" => "Image removed",
        "status.input_cleared" => "Input cleared",
        "status.input_deactivated" => "Input deactivated",
        "status.input_state_cleared" => "Input state cleared",
        "status.inserted_new_step_line" => "Inserted new step line",
        "status.inserted_scenario" => "Inserted scenario",
        "status.inserted_step_above" => "Inserted step above",
        "status.inserted_step_below" => "Inserted step below",
        "status.interrupt_the_current_run" => "Interrupt the current run?",
        "status.keep_or_clear_the_current_draft_before_editing_a_queued_mess" => {
            "Keep or clear the current draft before editing a queued message"
        }
        "status.llm_not_configured_set_an_api_key_on_a_model_profile_or_tesh" => {
            "LLM not configured: set an API key on a model profile or TESHI_LLM_API_KEY"
        }
        "status.legacy_unassigned_loading_keeps_history_unassigned_enter_loa" => {
            "Legacy / Unassigned. Loading keeps history unassigned. Enter load · Esc close"
        }
        "status.linked_requirement_to_current_project" => "Linked requirement to current project",
        "status.loaded_legacy_session_history_remains_unassigned" => {
            "Loaded legacy session; history remains unassigned"
        }
        "status.loading_official_acp_registry" => "Loading official ACP Registry...",
        "status.location_switched" => "Location switched",
        "status.mindmap_is_display_only" => "MindMap is display-only",
        "status.model_identifier_is_required" => "Model identifier is required.",
        "status.model_profiles_m_a_add_e_edit_select_enter_activate_esc_clos" => {
            "Model profiles [m]. a add · e edit · ↑↓ select · Enter activate · Esc close"
        }
        "status.moved_step_down" => "Moved step down",
        "status.moved_step_up" => "Moved step up",
        "status.name_is_required" => "Name is required.",
        "status.new_line_is_available_on_step_lines_only" => {
            "New line is available on step lines only"
        }
        "status.new_session_started" => "New session started",
        "status.no_http_exchanges_to_expand" => "No HTTP exchanges to expand",
        "status.no_assistant_response_to_copy_a_code_block_from" => {
            "No assistant response to copy a code block from"
        }
        "status.no_capture_for_this_step_showing_the_first_one" => {
            "No capture for this step; showing the first one"
        }
        "status.no_captured_screenshots_for_this_scenario" => {
            "No captured screenshots for this scenario"
        }
        "status.no_chat_selection_to_copy" => "No chat selection to copy",
        "status.no_completed_assistant_responses_to_copy" => {
            "No completed assistant responses to copy"
        }
        "status.no_custom_conversation_title_to_clear" => "No custom conversation title to clear",
        "status.no_editable_text_region_on_this_line" => "No editable text region on this line",
        "status.no_file_path_run_with_cargo_run_path_to_file_feature" => {
            "No file path: run with `cargo run -- path/to/file.feature`"
        }
        "status.no_interrupted_acp_task_to_continue" => "No interrupted ACP task to continue",
        "status.no_queued_messages" => "No queued messages",
        "status.no_recent_project_is_available" => "No recent project is available",
        "status.workspace_locked" => "Workspace locked. Chat changes keep the top bar pinned.",
        "status.workspace_unlocked" => {
            "Workspace unlocked. Project views follow the selected chat."
        }
        "status.workspace_panel_closed" => "Workspace panel closed",
        "status.workspace_panel_empty" => "No workspace is available",
        "status.workspace_panel_select_enter_open_esc_close" => {
            "Workspace: Enter open · n new · i inspect · r rename · d delete · Esc close"
        }
        "status.workspace_panel_detail_hint" => {
            "Workspace: Enter open · m add directory · w new worktree · a add ref · x remove · r rename · d delete · Esc back"
        }
        "status.workspace_registry_unavailable" => "Workspace registry unavailable: {error}",
        "status.workspace_open_failed" => "Cannot open workspace: {error}",
        "status.workspace_unknown" => "Unknown workspace: {error}",
        "status.workspace_name_cannot_be_empty" => "Workspace name cannot be empty",
        "status.workspace_dir_cannot_be_empty" => "Directory path cannot be empty",
        "status.workspace_created" => "Created workspace {name}",
        "status.workspace_create_failed" => "Cannot create workspace: {error}",
        "status.workspace_member_added" => "Attached workspace directory",
        "status.workspace_member_add_failed" => "Cannot attach directory: {error}",
        "status.workspace_member_initializing" => {
            "Attached directory; running workspace.toml initialization…"
        }
        "status.workspace_member_init_done" => "Workspace directory initialization completed",
        "status.workspace_member_init_failed" => {
            "Attached directory, but workspace.toml init failed: {error}"
        }
        "status.workspace_archive_last_member" => {
            "Cannot remove the only directory; unregister the workspace instead"
        }
        "status.workspace_select_member_to_archive" => "Select a directory to remove",
        "status.workspace_member_archived" => "Removed directory {name} (kept on disk)",
        "status.workspace_member_archived_worktree" => "Archived worktree {name} (branch kept)",
        "status.workspace_member_archived_target_cleared" => {
            "Archived worktree {name} (branch kept; shared target dir cleared)"
        }
        "status.workspace_member_archive_failed" => "Cannot remove directory: {error}",
        "status.workspace_archive_active_worktree_dirty_or_busy" => {
            "Save or discard unsaved changes and stop running tasks before archiving the active worktree"
        }
        "status.workspace_archive_active_worktree_no_fallback" => {
            "No other available workspace directory to switch to before archiving this worktree"
        }
        "status.workspace_archive_member_agent_busy" => {
            "Stop the running conversation in {name} before archiving its worktree"
        }
        "status.workspace_select_ref_to_remove" => "Select a reference directory to remove",
        "status.workspace_renamed_to" => "Renamed workspace to {name}",
        "status.workspace_rename_failed" => "Cannot rename workspace: {error}",
        "status.workspace_deleted" => "Unregistered workspace {name}",
        "status.workspace_delete_failed" => "Cannot delete workspace: {error}",
        "status.workspace_ref_added" => "Added reference directory",
        "status.workspace_ref_add_failed" => "Cannot add reference directory: {error}",
        "status.workspace_ref_removed" => "Removed reference directory",
        "status.workspace_ref_remove_failed" => "Cannot remove reference directory: {error}",
        "status.workspace_ref_path_cannot_be_empty" => "Reference directory path cannot be empty",
        "status.workspace_ref_is_context_only" => {
            "Reference directories are agent context only; open a workspace directory instead"
        }
        "status.workspace_refs_missing" => "Workspace reference directories are missing: {paths}",
        "status.workspace_primary_member_missing" => {
            "Workspace {name} primary directory is missing: {path}"
        }
        "status.dir_picker_hint" => {
            "Directory: ↑/↓ select · Enter use · o enter path · w new worktree · Esc close"
        }
        "status.dir_picker_closed" => "Closed directory picker",
        "status.dir_selected" => "Working directory set to {path}",
        "status.dir_selected_new_chat" => "Started new chat in {path}",
        "status.dir_selected_unassigned" => {
            "Conversation set to Unspecified (shared across workspaces)"
        }
        "status.dir_selected_unassigned_new_chat" => {
            "Started new Unspecified chat (shared across workspaces)"
        }
        "status.workspace_member_missing" => "Workspace {name} directory is missing: {path}",
        "status.explore_details_hidden" => "Run Details collapsed",
        "status.explore_details_shown" => "Run Details expanded",
        "status.no_run_details_for_selection" => "No run details for selection",
        "status.no_saved_sessions_found" => "No saved sessions found",
        "status.no_scenario_selected" => "No scenario selected",
        "status.no_scenario_selected_for_step_insertion" => {
            "No scenario selected for step insertion"
        }
        "status.no_scenario_selected_to_run" => "No scenario selected to run",
        "status.no_scenarios_to_run" => "No scenarios to run",
        "status.no_selection_to_copy" => "No selection to copy",
        "status.no_step_to_edit" => "No step to edit",
        "status.nothing_to_redo" => "Nothing to redo",
        "status.nothing_to_undo" => "Nothing to undo",
        "status.open_run_details_first_enter_then_press_p_to_expand_secrets" => {
            "Open run details first (Enter), then press p to expand secrets"
        }
        "status.paste_works_inside_a_scenario" => "Paste works inside a scenario",
        "status.pending_command" => "Pending command",
        "status.permission_sent_to_acp_agent" => "Permission sent to ACP agent...",
        "status.preview_closed" => "Preview closed",
        "status.profile_not_found_for_editing" => "Profile not found for editing.",
        "status.project_picker_select_enter_open_esc_cancel" => {
            "Project picker: ↑/↓ select · Enter open · Esc cancel"
        }
        "status.project_switch_canceled" => "Project switch canceled",
        "status.project_switch_needs_running_tasks_stopped_s_stop_esc_cancel" => {
            "Project switch needs running tasks stopped: S stop · Esc cancel"
        }
        "status.project_owned_sessions_cannot_be_loaded_from_the_legacy_view" => {
            "Project-owned sessions cannot be loaded from the Legacy view"
        }
        "status.project_owned_tasks_must_stop_before_switching" => {
            "Project-owned tasks must stop before switching"
        }
        "status.queued_message_paused_configure_an_agent_then_send_a_message" => {
            "Queued message paused: configure an Agent, then send a message to resume"
        }
        "status.queued_message_restored_for_editing" => "Queued message restored for editing",
        "status.removed_externally_deleted_feature_on_disk_run_evidence_reta" => {
            "Removed externally deleted Feature; on-disk run evidence retained"
        }
        "status.requirement_changed_on_disk_unsaved_edits_kept" => {
            "Requirement changed on disk; unsaved edits kept"
        }
        "status.requirement_library_refreshed" => "Requirement library refreshed",
        "status.requirement_library_reloaded" => "Requirement library reloaded",
        "status.requirement_link_is_stale_resolve_in_requirements_tab" => {
            "Requirement link is stale — resolve in Requirements tab"
        }
        "status.requirements_view_updated" => "Requirements view updated",
        "status.review_proposed_test_points_in_test_points_tab_5_then_press" => {
            "Review proposed test points in Test Points tab [5], then press c to continue generation"
        }
        "status.run_started" => "Run started",
        "status.already_showing_the_latest_run" => "Already showing the latest run",
        "status.no_older_runs_for_this_scenario" => "No older runs recorded for this scenario",
        "status.no_newer_runs_for_this_scenario" => "No newer runs recorded for this scenario",
        "status.runner_already_active" => "Runner already active",
        "status.runner_exited_with_error" => "Runner exited with error",
        "status.runner_is_still_active_wait_for_its_owned_process_to_exit" => {
            "Runner is still active; wait for its owned process to exit"
        }
        "status.save_current_edits_and_finish_pending_work_before_switching" => {
            "Save current edits and finish pending work before switching Feature"
        }
        "status.saved_requirement_document" => "Saved requirement document",
        "status.saved_test_points" => "Saved test points",
        "status.scenario_expanded" => "Scenario expanded",
        "status.scenario_folded" => "Scenario folded",
        "status.select_agent_move_enter_select_esc_close" => {
            "Select Agent: ↑↓ move · Enter select · Esc close"
        }
        "status.select_a_feature_and_wait_for_it_to_load_before_editing" => {
            "Select a Feature and wait for it to load before editing"
        }
        "status.select_a_feature_and_wait_for_it_to_load_before_running" => {
            "Select a Feature and wait for it to load before running"
        }
        "status.select_a_requirement_document_to_set_its_iteration" => {
            "Select a requirement document to set its iteration"
        }
        "status.select_a_requirement_document_to_set_its_priority" => {
            "Select a requirement document to set its priority"
        }
        "status.select_a_test_point_to_approve" => "Select a test point to approve",
        "status.select_a_test_point_to_reject" => "Select a test point to reject",
        "status.select_non_empty_requirement_text_to_create_a_test_point" => {
            "Select non-empty requirement text to create a test point"
        }
        "status.select_step_keyword_enter_esc_cancel" => {
            "Select step keyword (↑↓ Enter, Esc cancel)"
        }
        "status.selected_teshi_native_remembered_for_new_sessions" => {
            "Selected Teshi Native; remembered for new sessions"
        }
        "status.sending_mindmap_context_to_ai" => "Sending MindMap context to AI...",
        "status.sending_message_to_ai" => "Sending message to AI...",
        "status.interrupting_and_sending" => "Interrupting current turn and sending message...",
        "status.daemon_session_not_ready" => {
            "Conversation is not ready yet; try sending again in a moment"
        }
        "status.sessions_for_the_active_project_sessions_legacy_shows_unassi" => {
            "Sessions for the active project. /sessions legacy shows unassigned history"
        }
        "status.showing_implemented_and_verified_requirements" => {
            "Showing implemented and verified requirements"
        }
        "status.showing_pending_requirements_only" => "Showing pending requirements only",
        "status.showing_plaintext_secrets_p_to_hide" => "Showing plaintext secrets (p to hide)",
        "status.step_cannot_move_further_down" => "Step cannot move further down",
        "status.step_cannot_move_further_up" => "Step cannot move further up",
        "status.step_copied" => "Step copied",
        "status.step_keyword_list_is_available_on_step_lines_only" => {
            "Step keyword list is available on step lines only"
        }
        "status.step_keyword_selection_canceled" => "Step keyword selection canceled",
        "status.step_keyword_shortcuts_work_on_step_lines_only" => {
            "Step keyword shortcuts work on step lines only"
        }
        "status.step_keyword_updated" => "Step keyword updated",
        "status.step_pasted" => "Step pasted",
        "status.stop_requested_for_the_project_owned_runner_waiting_for_exit" => {
            "Stop requested for the project-owned runner; waiting for exit"
        }
        "status.switched_back_to_strict_review_human_approval_required_resta" => {
            "Switched back to Strict review (human approval required). Restart generation with /generate to follow the review flow."
        }
        "status.switched_to_ai_tab" => "Switched to AI tab",
        "status.switched_to_explore_tab" => "Switched to Explore tab",
        "status.switched_to_mindmap_tab" => "Switched to MindMap tab",
        "status.switched_to_requirements_tab" => "Switched to Requirements tab",
        "status.switched_to_test_points_tab" => "Switched to Test Points tab",
        "status.task_interrupted_retry_to_continue" => "Task interrupted — /retry to continue",
        "status.tasks_stopped_resolve_unsaved_state_before_switching" => {
            "Tasks stopped; resolve unsaved state before switching"
        }
        "status.the_clipboard_holds_no_text_or_image" => "The clipboard holds no text or image",
        "status.the_project_directory_has_no_feature_files_add_one_to_begin" => {
            "The project directory has no .feature files. Add one to begin."
        }
        "status.thinking_and_tool_details_toggled" => "Thinking and tool details toggled",
        "status.chat_process_expanded" => "Turn process expanded",
        "status.chat_process_collapsed" => "Turn process collapsed",
        "status.no_foldable_chat_process" => "There is no foldable process in the latest turn",
        "status.tool_call_limit_reached_requesting_final_response" => {
            "Tool call limit reached, requesting final response…"
        }
        "status.type_a_project_directory_and_press_enter_to_open_it_esc_canc" => {
            "Type a project directory and press Enter to open it; Esc cancels"
        }
        "status.type_q_w_wq_or_x" => "Type q, w, wq, or x",
        "status.unassigned_session_use_sessions_legacy_to_load_it_explicitly" => {
            "Unassigned session: use /sessions legacy to load it explicitly"
        }
        "status.unknown_slash_command_try_new_exit_resume_retry_copy_copy_co" => {
            "Unknown slash command. Try /new, /exit, /resume, /retry, /copy, /copy-code, /models, /sessions, /project, /workspace, /approval, /agent, /preferences, /generate, /generate-direct, /review-strict, /continue"
        }
        "status.unlinked_requirement_from_current_project" => {
            "Unlinked requirement from current project"
        }
        "status.usage_acp_add_id_program_arg" => "Usage: /acp add <id> [\"program\",\"arg\",...]",
        "status.usage_copy_n_where_n_is_a_positive_integer" => {
            "Usage: /copy [N] where N is a positive integer"
        }
        "status.usage_copy_code_n_where_n_is_a_positive_integer" => {
            "Usage: /copy-code [N] where N is a positive integer"
        }
        "status.usage_rename_title_rename_clear" => "Usage: /rename <title> · /rename --clear",
        "status.usage_worktree_branch_path" => "Usage: /worktree [<branch> [path]]",
        "status.vim_pending_command" => "Vim pending command",
        "status.vim_pending_dd_delete" => "Vim pending: dd delete",
        "status.vim_pending_gg_top" => "Vim pending: gg top",
        "status.vim_pending_yy_yank" => "Vim pending: yy yank",
        "status.waiting_for_project_owned_agent_backends_to_exit" => {
            "Waiting for project-owned Agent backends to exit"
        }
        "status.waiting_for_the_previous_agent_to_exit_before_loading_histor" => {
            "Waiting for the previous Agent to exit before loading history; Esc cancels"
        }
        "status.yanked_requirement_line" => "Yanked requirement line",
        "status.yanked_requirement_selection" => "Yanked requirement selection",
        "status.dd_to_delete" => "`dd` to delete",
        "status.yy_to_copy" => "`yy` to copy",
        "status.acp_registry_unavailable" => "ACP Registry unavailable: {error}",
        "status.acp_approval_preference_could_not_be_restored" => {
            "ACP approval preference could not be restored: {error}"
        }
        "status.acp_install_failed" => "ACP install failed: {error}",
        "status.acp_installations_unavailable" => "ACP installations unavailable: {error}",
        "status.acp_storage_unavailable" => "ACP storage unavailable: {error}",
        "status.ai_applied_change_in" => "AI applied change \"{arg0}\" in {arg1}",
        "status.ai_applied_filter" => "AI applied filter: {desc}",
        "status.ai_applied_highlight_rule_s" => "AI applied {count} highlight rule(s)",
        "status.ai_backend_unavailable" => "AI backend unavailable: {error}",
        "status.ai_created_file" => "AI created file: {file_name}",
        "status.ai_error" => "AI error: {error}",
        "status.ai_error_message" => "AI error: {message}",
        "status.ai_error_generic" => {
            "AI error — check TESHI_LLM_API_KEY and your network connection."
        }
        "status.ai_response_received" => "AI response received ({model})",
        "status.ai_wants_to_y_accept_n_reject" => "AI wants to {arg0}. [Y] accept [N] reject",
        "status.added_and_activated_profile" => "Added and activated profile: {arg0}",
        "status.added_custom_acp_agent_use_agent_to_select_it" => {
            "Added custom ACP Agent {name}. Use /agent to select it."
        }
        "status.advanced_to_scenario_planning_with_approved_test_point_s" => {
            "Advanced to Scenario Planning with {arg0} approved test point(s)"
        }
        "status.agent_selected_but_preference_could_not_be_saved" => {
            "Agent selected, but preference could not be saved: {error}"
        }
        "status.approved_test_point" => "Approved test point {tp_id}",
        "status.batch_approved_test_point_s" => "Batch approved {count} test point(s)",
        "status.cannot_derive_a_worktree_path_for_pass_one_explicitly" => {
            "Cannot derive a worktree path for {arg0}; pass one explicitly"
        }
        "status.cannot_open" => "Cannot open {noun}: {error}",
        "status.cannot_resolve_session_project" => "Cannot resolve session project: {error}",
        "status.cannot_save_before_switching" => "Cannot save before switching: {error}",
        "status.cannot_send_queued_message" => "Cannot send queued message: {error}",
        "status.change_summary_change_s_navigate_enter_jump_esc_close" => {
            "Change Summary — {arg0} change(s). ↑↓ navigate, Enter jump, Esc close."
        }
        "status.closed" => "Closed {name}",
        "status.agent_settled" => "Settled '{name}'",
        "status.agent_reopened" => "Reopened '{name}'",
        "status.cannot_settle_working" => "Wait for the active run to finish before settling",
        "status.cannot_open_session_project" => {
            "Cannot open session project '{path}': directory not found"
        }
        "status.context_compacted_message_s_summary_token_window" => {
            "Context compacted: {removed_count} message(s) → summary ({arg0} token window)"
        }
        "status.conversation_renamed_to" => "Conversation renamed to '{title}'",
        "status.could_not_rename_conversation" => "Could not rename conversation: {error}",
        "status.conversation_title_reset_to" => "Conversation title reset to '{arg0}'",
        "status.copied_code_block_line_s" => "Copied code block ({lines} line(s))",
        "status.copied_code_block_line_s_2" => "Copied code block {arg0} ({lines} line(s))",
        "status.copied_message" => "Copied message ({lines} line(s))",
        "status.message_is_no_longer_available" => "Message is no longer available",
        "status.copied_last_assistant_response_s_to_clipboard" => {
            "Copied last {arg0} assistant response(s) to clipboard"
        }
        "status.copied_session_id" => "Copied session ID {id}",
        "status.copied_character_s" => "Copied {arg0} character(s)",
        "status.copied_line_s" => "Copied {line_count} line(s)",
        "status.clipboard_terminal_passthrough" => "sent to terminal clipboard",
        "status.clipboard_terminal_too_large" => "over 64 KiB; terminal passthrough skipped",
        "status.clipboard_terminal_unavailable" => "terminal clipboard passthrough unavailable",
        "status.could_not_apply_acp_file_change" => "Could not apply ACP file change: {error}",
        "status.could_not_checkpoint_project_a" => "Could not checkpoint project A: {error}",
        "status.could_not_copy_to_clipboard" => "Could not copy to clipboard: {error}",
        "status.could_not_create_requirement" => "Could not create requirement: {error}",
        "status.could_not_delete_requirement" => "Could not delete requirement: {error}",
        "status.could_not_prepare_project_b" => "Could not prepare project B: {error}",
        "status.could_not_reconnect_acp_for_profile" => {
            "Could not reconnect ACP for profile {arg0}: {error}"
        }
        "status.could_not_resolve_project" => "Could not resolve project: {error}",
        "status.could_not_save_requirement" => "Could not save requirement: {error}",
        "status.could_not_save_test_point" => "Could not save test point: {error}",
        "status.created_agent" => "Created agent {id}",
        "status.created_proposed_test_point" => "Created proposed test point {id}",
        "status.created_requirement_document_md" => "Created requirement document {id}.md",
        "status.custom_acp_agent_failed" => "Custom ACP Agent failed: {error}",
        "status.cut_character_s" => "Cut {arg0} character(s)",
        "status.deleted_global_requirement" => "Deleted global requirement {document_id}",
        "status.deleted_profile" => "Deleted profile: {name}",
        "status.deleted_session" => "Deleted session {id}",
        "status.direct_no_review_generation_traceability_confirm_source_scop" => {
            "Direct (no-review) generation, traceability: {arg0} — confirm source scope (Enter confirm · Esc cancel · i change iteration)"
        }
        "status.exploration_terminated_url_is_not_in_the_whitelist" => {
            "Exploration terminated: URL '{arg0}' is not in the whitelist"
        }
        "status.exploration_terminated_step_limit_exceeded" => {
            "Exploration terminated: step limit ({arg0}) exceeded"
        }
        "status.failed_to_activate_profile" => "Failed to activate profile: {e}",
        "status.failed_to_delete_profile" => "Failed to delete profile: {e}",
        "status.failed_to_delete_session" => "Failed to delete session: {e}",
        "status.failed_to_reload" => "Failed to reload {arg0}: {err}",
        "status.failed_to_restore_generation_state" => "Failed to restore generation state: {e}",
        "status.failed_to_save_active_profile" => "Failed to save active profile: {e}",
        "status.failed_to_save_profile" => "Failed to save profile: {e}",
        "status.feature_changed_on_disk_reload_enter_r_or_keep_local_esc_k" => {
            "Feature changed on disk: {arg0}. Reload [Enter/r] or keep local [Esc/k]."
        }
        "status.feature_discovery_failed" => "Feature discovery failed: {error}",
        "status.feature_loading_failed" => "Feature loading failed: {error}",
        "status.generation_paused" => "Generation paused: {err}",
        "status.installed_use_agent_to_select_it" => "Installed {arg0}. Use /agent to select it.",
        "status.installing" => "Installing {arg0}...",
        "status.iteration_is_not_in_the_current_requirement_store_choose_ano" => {
            "Iteration '{name}' is not in the current requirement store; choose another scope"
        }
        "status.kept_local_buffer_for" => "Kept local buffer for {arg0}",
        "status.llm_configured_model_base_url_provider" => {
            "LLM configured: model={arg0}, base_url={arg1}, provider={arg2}"
        }
        "status.llm_not_configured" => "LLM not configured: {e}",
        "status.loaded_session_with_messages" => "Loaded session with {arg0} messages",
        "status.message_queued_unqueue_to_edit" => "Message queued ({arg0}) — /unqueue to edit",
        "status.no_code_block_in_the_last_assistant_response" => {
            "No code block {arg0} in the last assistant response"
        }
        "status.opened_requirement_excerpt_in" => "Opened requirement excerpt in {arg0}",
        "status.opened_scenario_in" => "Opened scenario {arg0} in {arg1}",
        "status.opened_in_the_system_viewer" => "Opened {noun} in the system viewer",
        "status.plaintext_expand_needs_a_running_api_sidecar" => {
            "Plaintext expand needs a running API sidecar: {err}"
        }
        "status.profile_has_no_api_key_set_one_or_use_teshi_llm_api_key" => {
            "Profile '{arg0}' has no API key; set one or use TESHI_LLM_API_KEY"
        }
        "status.profile_saved_but_failed_to_activate" => {
            "Profile saved but failed to activate: {e}"
        }
        "status.project_directory_does_not_exist" => "Project directory does not exist: {arg0}",
        "status.project_switch_could_not_continue" => "Project switch could not continue: {error}",
        "status.project_switch_stopped_owned_task_did_not_exit_within_s_proj" => {
            "Project switch stopped: owned task did not exit within {arg0}s; project A remains active"
        }
        "status.rejected_ai_change" => "Rejected AI change: {desc}",
        "status.rejected_test_point" => "Rejected test point {tp_id}",
        "status.reloaded_from_disk" => "Reloaded from disk: {arg0}",
        "status.requirement_library_refresh_failed" => {
            "Requirement library refresh failed: {error}"
        }
        "status.requirement_library_reload_failed" => "Requirement library reload failed: {error}",
        "status.requirement_scope" => "Requirement scope: {arg0}",
        "status.requirement_outside_workspace_switched_to_all" => {
            "Document is outside the active scope; switched to All projects"
        }
        "status.issue_filter" => "Requirements filter: {arg0}",
        "status.context_attached" => "Attached context: {arg0}",
        "status.context_removed" => "Removed context: {arg0}",
        "status.mention_empty_last_fail" => "No failed run recorded yet",
        "status.mention_empty_source" => "No items available in {arg0}",
        "status.resumed_session_from_messages" => "Resumed session from {arg0} messages",
        "status.reused_blank_agent" => "Reused blank conversation {title}",
        "status.run_complete_passed_failed" => "Run complete: {passed} passed, {failed} failed",
        "status.run_complete_passed_failed_blocked" => {
            "Run complete: {passed} passed, {failed} failed, {blocked} blocked"
        }
        "status.run_not_started" => "Run not started: {first_line}",
        "status.runner_error" => "Runner error: {message}",
        "status.saved" => "Saved {arg0}",
        "status.update_exit_requested" => {
            "An update is waiting; Teshi will close so it can replace its files"
        }
        "status.selected_acp_agent_remembered_for_new_sessions" => {
            "Selected ACP Agent {arg0}; remembered for new sessions"
        }
        "status.session_belongs_to_another_project" => "Session belongs to another project: {arg0}",
        "status.settings_applied_but_not_saved" => "Settings applied but not saved: {error}",
        "status.step_keyword_set_to" => "Step keyword set to {keyword}",
        "status.switched_project_but_recent_history_was_not_saved" => {
            "Switched project, but recent history was not saved: {error}"
        }
        "status.switched_project" => "Switched project: {arg0}",
        "status.switched_to_agent" => "Switched to agent: {arg0}",
        "status.switched_to_model" => "Switched to model: {arg0}",
        "status.switched_to" => "Switched to {arg0}",
        "status.jumped_to_attention_chat" => "Jumped to conversation needing attention: {arg0}",
        "status.jumped_to_attention_chat_more" => {
            "Jumped to conversation needing attention: {arg0} ({more} more)"
        }
        "status.no_attention_chat_waiting" => "No conversations need attention",
        "status.unknown_auth_subcommand_try_auth_auth_add_auth_status_auth_r" => {
            "Unknown auth subcommand: '{arg0}'. Try: auth, auth add, auth status, auth remove <provider>"
        }
        "status.unknown_command" => "Unknown command: {other}",
        "status.unsaved_project_state_s_save_switch_d_discard_switch_esc_can" => {
            "Unsaved project state: {arg0} · S save & switch · D discard & switch · Esc cancel"
        }
        "status.updated_profile" => "Updated profile: {arg0}",
        "status.view" => "View: {arg0}",
        "status.workspace_has_a_single_member" => "Workspace {arg0} has a single directory",
        "status.worktree_not_created" => "Worktree not created: {error}",
        "status.worktree_branch_cannot_be_empty" => "Branch name cannot be empty",
        "status.worktree_created_and_entered" => "Created and entered worktree {label} ({path})",
        "status.worktree_created_workspace_and_entered" => {
            "Created and entered worktree {label} in workspace {workspace} ({path})"
        }
        "status.already_works_in_this_member_press_a_for_a_new_agent_in_anot" => {
            "{arg0} already works in this directory; press a for a new agent in another directory"
        }
        "status.belongs_to_no_workspace" => "{arg0} belongs to no workspace",
        "status.is_already_installed_use_agent_to_select_it" => {
            "{arg0} is already installed. Use /agent to select it."
        }
        "status.now_works_in" => "{arg0} now works in {label}",
        "status.now_works_in_workspace_created_for_it" => {
            "{arg0} now works in {label}; workspace {arg1} created for it"
        }
        "status.detail_with_error" => "{detail} — {error}",
        "status.images_attached" => "{count} images attached",
        "status.opened_directory" => "Opened directory with {count} feature file(s)",
        "status.undo" => "Undo",
        "status.redo" => "Redo",
        "status.feature_refresh_requested" => {
            "Feature refresh requested; active runs and pending edits defer synchronization"
        }
        _ => return None,
    })
}

fn zh_cn(key: &str) -> Option<&'static str> {
    Some(match key {
        "tab.requirements" => " 需求 [1] ",
        "tab.test_points" => " 测试点 [2] ",
        "tab.ai" => " 灵犀 [3] ",
        "tab.explore" => " 探索 [4] ",
        "tab.mindmap" => " 思维导图 [5] ",
        "tab.requirements.compact" => "需求 [1]",
        "tab.test_points.compact" => "测试点 [2]",
        "tab.ai.compact" => "灵犀 [3]",
        "tab.explore.compact" => "探索 [4]",
        "tab.mindmap.compact" => "导图 [5]",
        "tab.requirements.mobile" => "需求",
        "tab.test_points.mobile" => "测点",
        "tab.ai.mobile" => "灵犀",
        "tab.explore.mobile" => "探索",
        "tab.mindmap.mobile" => "导图",
        "settings.title" => " 设置 ",
        "settings.section.requirements" => " 需求 ",
        "settings.requirement_linkage" => "需求联动",
        "settings.requirement_linkage.hint" => "用所选需求定位测试点，并筛选探索和思维导图。",
        "settings.tab.general" => " 通用 ",
        "settings.subtitle" => "控制 Teshi 向每次 AI 对话附加的内容。",
        "settings.section.ai_chat" => " AI 对话 ",
        "settings.section.language" => " 语言 ",
        "settings.section.interface" => " 界面 ",
        "settings.show_exit_button" => "显示退出按钮",
        "settings.show_exit_button.hint" => {
            "在底部右侧固定显示退出按钮；隐藏后仍可使用 Ctrl+Q 或 :q 退出。"
        }
        "settings.ui_theme" => "界面主题",
        "settings.ui_theme.hint" => {
            "自动模式尊重 NO_COLOR；可切换深色、浅色、高对比、终端原生 ANSI 或无色模式。"
        }
        "settings.theme.auto" => "自动（深色 / NO_COLOR）",
        "settings.theme.dark" => "深色",
        "settings.theme.light" => "浅色",
        "settings.theme.high_contrast" => "高对比",
        "settings.theme.ansi" => "终端原生 ANSI",
        "settings.theme.no_color" => "无色 (NO_COLOR)",
        "settings.status.ui_theme" => "界面主题已切换为 {value}",
        "settings.inject_prompt" => "注入 Teshi 提示上下文",
        "settings.inject_prompt.hint" => {
            "向每次 AI 对话附加项目上下文、编写流水线、生成状态、探索说明、ACP 任务指令与 Teshi authoring MCP 服务。关闭后 Native 仅发送 Agent 配置提示词，ACP 仅发送原始用户消息且不挂载 Teshi MCP。"
        }
        "settings.ai_sidebar_group_limit" => "左侧分组默认显示对话数",
        "settings.ai_sidebar_group_limit.hint" => {
            "AI 页左侧每个工作区分组默认显示的对话数，超出后折叠为 +N 更多（可选 3 或 5）。"
        }
        "settings.ui_locale" => "界面语言",
        "settings.ui_locale.hint" => {
            "影响 TUI 文案，以及存在 features/<locale>/ 时默认打开的目录。切换语言会立即改换该目录。不会改写 .feature 文件中的 Gherkin 关键字。"
        }
        "settings.locale.system" => "跟随系统",
        "settings.locale.en" => "English",
        "settings.locale.zh_cn" => "简体中文",
        "settings.status.open" => "设置：↑↓ 移动 · Enter/Space 切换或更改 · Esc 关闭",
        "settings.status.inject_on" => "系统提示附加段：开",
        "settings.status.inject_off" => "系统提示附加段：关（ACP 仅发原始消息，不挂载 Teshi MCP）",
        "settings.status.exit_button_on" => "退出按钮：显示",
        "settings.status.exit_button_off" => "退出按钮：隐藏（仍可使用 Ctrl+Q 或 :q 退出）",
        "settings.status.ai_sidebar_group_limit" => "左侧分组默认显示对话数：{value}",
        "settings.status.locale" => "界面语言：{value}",
        "settings.status.locale_dir_switched" => "Feature 目录：{path}",
        "settings.status.locale_dir_missing" => "没有与界面语言匹配的 Feature 目录",
        "settings.status.locale_dir_dirty" => {
            "界面语言已保存；请先保存或放弃 Feature 编辑后再切换目录"
        }
        "settings.close_btn" => " 关闭 ",
        "settings.autosave" => " 更改会立即保存 ",
        "footer.exit" => "退出 [Ctrl+Q]",
        "footer.exit.compact" => "退出",
        "footer.settings" => " 设置 [F10]",
        "footer.settings.compact" => " 设置",
        "footer.help" => " 帮助 [?]",
        "footer.help.compact" => " 帮助",
        "footer.sessions" => " 会话",
        "footer.agents" => " Agents",
        "footer.models" => " 模型",
        "footer.save" => " 保存",
        "footer.save_key" => " 保存",
        "topbar.workspace" => " 工作区 ",
        "topbar.workspace.mobile" => " 工作区 ",
        "topbar.workspace_named" => " 工作区：{name} ",
        "topbar.workspace_directory_suffix" => "（{directory}）",
        "topbar.req_link.linked" => " ◈ 需求：{title}",
        "topbar.req_link.linked.compact" => " ◈ 需求",
        "topbar.req_link.unlinked" => " + 关联需求 ",
        "topbar.req_link.unlinked.compact" => " + 需求 ",
        "req.picker.title" => " 联动需求 · / 搜索 ",
        "req.picker.linked_status" => " 当前联动：{title} ",
        "req.picker.unlinked_status" => " 未联动 — 选择一个需求进行联动 ",
        "req.picker.btn.link" => " 联动 [Enter] ",
        "req.picker.btn.open_tab" => " 跳转需求页 [o] ",
        "req.picker.btn.unlink" => " 取消联动 [x] ",
        "req.picker.btn.close" => " 关闭 [Esc] ",
        "status.req_linked" => "已联动需求：{title}",
        "status.req_unlinked" => "已取消需求联动",
        "mobile.pane.req.tree" => "目录",
        "mobile.pane.req.doc" => "文档",
        "mobile.pane.req.linked" => "关联",
        "mobile.pane.explore.features" => "功能",
        "mobile.pane.explore.scenarios" => "场景",
        "mobile.pane.explore.steps" => "步骤",
        "mobile.pane.explore.details" => "详情",
        "mobile.pane.explore.source" => "源码",
        "mobile.pane.tp.canvas" => "导图",
        "mobile.pane.tp.inspector" => "检查器",
        "mobile.pane.mindmap.tree" => "导图",
        "mobile.pane.mindmap.ai" => "AI 面板",
        "overflow.more" => "⋯",
        "overflow.title" => " 更多操作 ",
        "overflow.run" => "执行 [Enter]",
        "footer.explore.focus" => " 焦点 [Tab/←→] ",
        "footer.explore.navigate" => " 导航 [↑↓] ",
        "footer.explore.edit" => " 编辑 [e/→] ",
        "footer.explore.detail" => " 详情 [Enter] ",
        "footer.explore.run" => " 运行 [r] ",
        "footer.explore.ai" => " AI [a] ",
        "footer.mindmap.navigate" => " 导航 [↑↓] ",
        "footer.mindmap.toggle" => " 展开/折叠 [Space] ",
        "footer.mindmap.expand" => " 展开 [→] ",
        "footer.mindmap.collapse" => " 折叠 [←] ",
        "footer.mindmap.focus_panel" => " 聚焦面板 [Enter] ",
        "footer.mindmap.toggle_panel" => " 切换面板 [p] ",
        "footer.mindmap.show_panel" => " 显示面板 [p] ",
        "footer.ai.input" => {
            "[输入] Enter 发送 · Alt+Enter 立即发送 · Shift+Enter 换行 · Esc 普通模式 · Ctrl+v 粘贴"
        }
        "footer.ai.normal_sidebar" => {
            "[普通] i/Enter 输入 · h 会话 · j/k/l/方向键 滚动 · [/] Agent · a 新建 · x 关闭"
        }
        "footer.ai.normal" => {
            "[普通] i/Enter 输入 · hjkl/方向键 滚动 · [/] Agent · a 新建 · x 关闭"
        }
        // ── Mode badges ─────────────────────────────────────
        "mode.preview" => "[预览]",
        "mode.browse" => "[浏览]",
        "mode.insert" => "[插入]",
        "mode.insert.bar" => "[插入] ",
        "mode.visual" => "[可视]",
        "mode.visual_line" => "[可视行]",
        "mode.normal" => "[普通] ",
        "mode.normal.edit" => "[普通] i 编辑 ",
        "mode.input" => "[输入] ",
        "mode.badge.normal" => " 普通 ",
        "mode.badge.insert" => " 插入 ",
        "mode.badge.input" => " 输入 ",
        "mode.badge.preview" => " 预览 ",
        "mode.badge.browse" => " 浏览 ",
        "mode.badge.visual" => " 可视 ",
        "mode.badge.visual_line" => " 可视行 ",
        "mode.badge.search" => " 搜索 ",
        // ── Pane breadcrumbs ────────────────────────────────
        "pane.crumb.explore.features" => "探索 › 功能",
        "pane.crumb.explore.scenarios" => "探索 › 场景",
        "pane.crumb.explore.steps" => "探索 › 步骤",
        "pane.crumb.explore.details" => "探索 › 详情",
        "pane.crumb.explore.source" => "探索 › 源码",
        "pane.crumb.mindmap.tree" => "思维导图 › 树",
        "pane.crumb.mindmap.ai" => "思维导图 › AI 面板",
        "pane.crumb.ai.chats" => "灵犀 › 会话列表",
        "pane.crumb.ai.chat" => "灵犀 › 对话",
        "pane.crumb.req.tree" => "需求 › 目录",
        "pane.crumb.req.doc" => "需求 › 文档",
        "pane.crumb.req.linked" => "需求 › 关联测试点",
        "pane.crumb.tp.tree" => "测试点 › 思维导图",
        "pane.crumb.tp.details" => "测试点 › 检查器",
        "pane.crumb.tp.excerpts" => "测试点 › 需求关联",
        // ── Editor and MindMap pane strips ──────────────────
        "editor.btn.back" => "返回",
        "editor.btn.back.key" => "‹ 返回 [Esc]",
        "editor.btn.save" => "保存",
        "editor.btn.save.key" => "✓ 保存 [Ctrl+S]",
        "editor.btn.run" => "运行",
        "editor.btn.run.key" => "▸ 运行 [F5]",
        "editor.btn.fold" => "折叠",
        "editor.btn.fold.key" => "▾ 折叠 [Space]",
        "editor.btn.commit" => "提交",
        "editor.btn.commit.key" => "✓ 提交 [Enter]",
        "editor.btn.normal" => "普通",
        "editor.btn.normal.key" => "‹ 普通 [Esc]",
        "mindmap.btn.toggle" => "展开",
        "mindmap.btn.toggle.key" => "▾ 展开 [Space]",
        "mindmap.btn.ai_panel" => "侧栏",
        "mindmap.btn.ai_panel.key" => "◆ 侧栏 [p]",
        "mindmap.btn.ai_chat" => "AI 对话",
        "mindmap.btn.ai_chat.key" => "◆ AI 对话 [Enter]",
        "mindmap.btn.open_explore" => "打开场景",
        "mindmap.btn.open_explore.key" => "在探索中打开 [e]",
        "mindmap.btn.go_explore" => "前往探索",
        "mindmap.btn.go_explore.key" => "前往探索 [4]",
        "mindmap.btn.ask_ai" => "AI 草稿",
        "mindmap.btn.ask_ai.key" => "› AI 草稿 [a]",
        "mindmap.btn.locations" => "位置",
        "mindmap.btn.locations.key" => "◦ 位置 [o]",
        "mindmap.btn.locations_count" => "切换({n})",
        "mindmap.btn.locations_count.key" => "◦ 切换({n}) [o]",
        "chat.new.key" => "+ 新建 [a]",
        "chat.close.key" => "✗ 关闭 [x]",
        // ── Shared action-bar labels ────────────────────────
        "action.model" => " 模型",
        "action.select" => " 选择",
        "action.dismiss" => " 忽略",
        // ── Test Points action bar ──────────────────────────
        "tp.insert.save" => " 保存",
        "tp.insert.normal" => " 普通",
        "tp.approve" => " 批准",
        "tp.approve.key" => " 批准 [a]",
        "tp.reject" => " 驳回",
        "tp.reject.key" => " 驳回 [r]",
        "tp.batch" => " 批量",
        "tp.batch.key" => " 批量 [A]",
        "tp.continue" => " 继续",
        "tp.continue.key" => " 继续 [c]",
        "tp.filter" => " 筛选",
        "tp.filter.key" => " 筛选 [f]",
        "tp.btn.add_child" => " +子节点",
        "tp.btn.add_child.key" => " +子节点 [a]",
        "tp.btn.add_sibling" => " +同级",
        "tp.btn.add_sibling.key" => " +同级 [n]",
        "tp.btn.edit" => " 编辑",
        "tp.btn.edit.key" => " 编辑 [i]",
        "tp.btn.delete" => " 删除",
        "tp.btn.delete.key" => " 删除 [d]",
        "tp.btn.gen" => " 生成",
        "tp.btn.gen.key" => " 生成 [g]",
        "tp.btn.scaffold" => " 生成场景",
        "tp.btn.scaffold.key" => " 生成场景 [g]",
        "tp.btn.open" => " 打开场景",
        "tp.btn.open.key" => " 打开场景 [o]",
        "tp.btn.add_point" => " +新建测试点",
        "tp.btn.add_point.key" => " +新建测试点 [a]",
        "tp.btn.extract" => " 从场景提取",
        "tp.btn.extract.key" => " 从场景提取 [S]",
        "tp.btn.run" => " 运行",
        "tp.btn.run.key" => " 运行 [r]",
        "tp.btn.sync" => " 提取",
        "tp.btn.sync.key" => " 提取 [S]",
        "tp.btn.zoom" => " 全屏",
        "tp.btn.zoom.key" => " 全屏 [z]",
        "tp.btn.center" => " 居中",
        "tp.btn.center.key" => " 居中 [0]",
        "tp.inline.save" => " 保存 [Enter]",
        "tp.inline.cancel" => " 取消 [Esc]",
        "tp.inline.done" => " 完成 [Esc]",
        "tp.inline.title_input" => "标题",
        "tp.inline.branch_input" => "分支",
        // ── Explore footer ──────────────────────────────────
        "explore.run" => " 运行",
        "explore.run.key" => " 运行 [r]",
        "explore.detail" => " 详情",
        "explore.run.feature" => "运行功能 [r]",
        "explore.run.case" => "运行场景 [r]",
        "explore.run.title" => "运行详情",
        "inspect.back" => "返回",
        "inspect.next" => "下一个",
        "inspect.section" => "切换分区",
        "inspect.search" => "搜索",
        "inspect.copy" => "复制",
        "inspect.image" => "查看图片",
        "inspect.pan" => "横移",
        "inspect.scroll" => "滚动",
        "inspect.private" => "明文 · 按 p 隐藏",
        "inspect.title" => "查看证据",
        "inspect.no_match" => "未找到匹配项，按 / 重新搜索。",
        "inspect.line" => "行",
        "inspect.hide" => "隐藏",
        "explore.run.passed" => "通过",
        "explore.run.failed" => "失败",
        "explore.run.running" => "运行中",
        "explore.run.blocked" => "阻塞",
        "explore.run.skipped" => "已跳过",
        "explore.run.cancelled" => "已取消",
        "explore.run.idle" => "未运行",
        "explore.run.latest" => "最新",
        "explore.run.history" => "历史 [H]",
        "evidence.all" => "全部",
        "evidence.cli" => "命令执行",
        "evidence.validation" => "验证结果",
        "evidence.screenshots" => "截图",
        "evidence.logs" => "日志",
        "evidence.metrics" => "性能指标",
        "evidence.files" => "文件",
        "evidence.api" => "接口请求",
        "evidence.exit" => "退出码",
        "evidence.expected" => "预期值",
        "evidence.actual" => "实际值",
        "evidence.value" => "结果值",
        "evidence.stdout" => "标准输出",
        "evidence.stderr" => "标准错误",
        "evidence.empty" => "空",
        "evidence.unavailable" => "无法读取、格式无效或超过 8 MiB",
        "evidence.copy" => "复制 [y]",
        "evidence.elapsed" => "耗时",
        "evidence.process" => "进程信息",
        "evidence.command" => "命令",
        "evidence.source" => "源代码",
        "explore.run.inspect" => "查看 [Enter]",
        "explore.run.expand" => "展开 [Space]",
        "explore.run.collapse" => "收起 [Space]",
        "explore.run.assertion" => "断言失败",
        "explore.empty.run" => "按 r 运行，或选择已有记录的场景。",
        "explore.empty.step" => "此步骤没有证据，请选择其他步骤。",
        "explore.empty.case" => "仅记录了场景结果。",
        "explore.empty.active" => "等待执行证据…",
        "explore.empty.retry" => "请检查目标环境，再按 r 重试。",
        "explore.empty.config" => "请检查执行器配置，再按 r 重试。",
        "explore.empty.cancel" => "按 r 重新运行。",
        "explore.details.hide" => " 收起 ▸ ",
        "explore.details.hide.key" => " 收起 [d] ",
        "explore.details.show" => " ◂ 详情 ",
        "explore.details.show.key" => " ◂ 详情 [d] ",
        "explore.edit" => " 编辑",
        "explore.edit.key" => " 编辑 [e]",
        "explore.summary" => "{passed}/{total} 通过，{failed} 失败",
        "explore.summary.blocked" => "{passed}/{total} 通过，{failed} 失败，{blocked} 阻塞",
        "explore.summary.idle" => "尚未运行",
        "explore.summary.not_started" => "0/{total} 已启动",
        "explore.summary.progress" => "{completed}/{total} 已结束",
        "explore.summary.skipped" => "{skipped} 跳过",
        "explore.summary.unmapped" => "{unmapped} 未接入",
        "explore.run.queued" => "排队中",
        "explore.run.not_started" => "未启动",
        "explore.run.scenario" => "场景",
        "explore.run.waiting" => "等待执行程序启动此场景",
        // ── Editor and MindMap AI footer hints ──────────────
        "editor.hint.insert" => "[插入] Enter 提交 · Esc 普通 · Ctrl+s 保存 · 方向键移动",
        "editor.hint.edit" => "[普通] 编辑 [i/Enter] ",
        "editor.hint.keyword" => " 关键字 [Ctrl+g/t/a] ",
        "editor.hint.step" => " 步骤 [o/O] ",
        "editor.hint.delete" => " 删除 [dd] ",
        "editor.hint.copy_paste" => " 复制/粘贴 [yy/p] ",
        "editor.hint.move_step" => " 移动步骤 [Ctrl+j/k] ",
        "editor.hint.fold" => " 折叠 [Space] ",
        "editor.hint.fold_all" => " 全部折叠 [Ctrl+Space] ",
        "editor.hint.save" => " 保存 [Ctrl+s] ",
        "mindmap.ai.hint.send" => "[输入] 发送 [Enter] ",
        "mindmap.ai.hint.back" => " 返回/浏览 [Esc] ",
        "mindmap.ai.hint.newline" => " 换行 [Shift+Enter] ",
        "mindmap.ai.hint.return_tree" => "[普通] 返回树 [Esc] ",
        "mindmap.ai.hint.input" => " 输入 [i/Enter] ",
        "mindmap.ai.hint.scroll" => " 滚动 [hjkl/方向键] ",
        // ── Confirmation dialogs ────────────────────────────
        "dialog.close.title" => "确认关闭",
        "dialog.close.verb" => "关闭",
        "dialog.close.body" => "历史仍可在会话列表中恢复。",
        "dialog.close.confirm" => "关闭 [Enter/y]",
        "dialog.delete.title" => "确认删除",
        "dialog.delete.verb" => "删除",
        "dialog.delete.body" => "此操作无法撤销。",
        "dialog.delete.active_conversation" => "运行中的对话「{title}」（关闭将中断当前任务）",
        "dialog.delete.confirm" => "删除 [Enter/y]",
        "dialog.cancel" => "取消 [Esc/n]",
        "dialog.cancel.esc" => "取消 [Esc]",
        "dialog.close.esc" => "关闭 [Esc]",
        "dialog.error" => "无法{action}：{error}",
        "dialog.quit.title" => "退出 Teshi？",
        "dialog.quit.body" => "退出 Teshi 并返回终端？",
        "dialog.quit.body_dirty" => "有未保存的修改，仍要退出吗？",
        "dialog.quit.body_daemon" => "退出 Teshi 界面并返回终端？后台守护进程会继续保持运行。",
        "dialog.quit.body_daemon_dirty" => {
            "有未保存的修改，仍要退出界面吗？（后台守护进程会继续保持运行）"
        }
        "dialog.quit.body_daemon_active" => {
            "当前有 {active} 个 Agent 正在后台运行。退出界面不会中断它们，重新运行 teshi 可随时接管。"
        }
        "dialog.quit.body_daemon_active_approval" => {
            "当前有 {active} 个 Agent 正在后台运行（{approval} 个待审批）。退出界面不会中断它们，重新运行 teshi 可随时接管。"
        }
        "dialog.quit.yes" => "[是]",
        "dialog.quit.no" => "[否]",
        "status.daemon_build_mismatch" => {
            "后台守护进程版本与当前 CLI 不同，空闲时可执行 `teshi daemon restart` 重启"
        }
        "dialog.interrupt.title" => "中断当前运行？",
        "dialog.interrupt.body" => "本轮会结束；会话与其回答会保留。",
        "dialog.interrupt.hint" => "Enter 选择 · y 中断 · Esc/n 继续运行",
        "dialog.interrupt.confirm" => "[中断]",
        "dialog.interrupt.continue" => "[继续]",
        "approval.title" => " 审批模式 ",
        "approval.title_override" => " 审批（环境变量覆盖：自动） ",
        "approval.badge.prefix" => "审批: ",
        "approval.badge.env" => "env",
        "approval.mode.manual" => "手动",
        "approval.mode.auto" => "自动",
        "approval.mode.bypass" => "免审批",
        "approval.desc.manual" => "修改入队并等待用户确认（Y/N）",
        "approval.desc.auto" => "自动接受所有修改，无需手动确认",
        "approval.desc.bypass" => "跳过全部审批——立即执行并应用修改",
        // ── External change and change summary overlays ─────
        "external_change.title" => "磁盘上的 Feature 已改变",
        "external_change.body" => "检测到 {file} 的外部更新。",
        "external_change.reload" => "重新加载 [Enter] ",
        "external_change.keep" => "保留本地 [Esc]",
        "change_summary.title" => "变更摘要",
        "change_summary.jump" => "跳转 [Enter] ",
        // ── Requirements action bar ─────────────────────────
        "req.edit" => " 编辑",
        "req.edit.key" => " 编辑 [e]",
        "req.preview" => " 预览",
        "req.preview.esc" => " 预览 [Esc]",
        "req.actions" => " 操作",
        "req.actions.space" => " 操作 [Space]",
        "req.new" => " 新建",
        "req.new.doc.key" => " 新建文档 [n]",
        "req.new.doc.ctrl" => " 新建文档 [Ctrl+n]",
        "req.point" => " 测试点",
        "req.point.key" => " 测试点 [n]",
        "req.filter" => " 筛选",
        "req.filter.key" => " 筛选 [i]",
        "req.issue_filter.open" => "未关闭",
        "req.issue_filter.all" => "全部",
        "req.issue_filter.bug" => "缺陷",
        "req.issue_filter.chip.open" => " 未关闭",
        "req.issue_filter.chip.all" => " 全部",
        "req.issue_filter.chip.bug" => " 缺陷",
        "req.issue_filter.key.open" => " 未关闭 [f]",
        "req.issue_filter.key.all" => " 全部 [f]",
        "req.issue_filter.key.bug" => " 缺陷 [f]",
        "req.issue_filter.title.open" => " · 未关闭",
        "req.issue_filter.title.all" => " · 全部",
        "req.issue_filter.title.bug" => " · 缺陷",
        "req.iteration" => " 迭代",
        "req.iteration.key" => " 迭代 [I]",
        "req.priority" => " 优先级",
        "req.priority.key" => " 优先级 [Ctrl+p]",
        "req.scope" => " 范围",
        "req.scope.key" => " 范围 [o]",
        "req.view" => " 视图",
        "req.view.key" => " 视图 [g]",
        "req.completed" => " 已完成",
        "req.completed.key" => " 已完成 [H]",
        "req.reload" => " 重新加载",
        "req.reload.key" => " 重新加载 [R]",
        "req.save.ctrl" => " 保存 [Ctrl+s]",
        // ── Slash command descriptions ──────────────────────
        "command.new" => "新建会话",
        "command.help" => "打开使用指南与快捷键速查",
        "command.exit" => "退出 Teshi",
        "command.resume" => "恢复最近的会话",
        "command.retry" => "继续被中断的 ACP 任务",
        "command.copy" => "复制最近 N 条助手回答到剪贴板",
        "command.copy-code" => "复制最近一条助手回答中的第 N 个代码块",
        "command.auth" => "登录或管理当前模型提供商的认证凭据",
        "command.paste" => "从剪贴板粘贴文本或截图到输入框",
        "command.details" => "展开或折叠思考与工具详情",
        "command.fold" => "展开或折叠最近一轮的执行过程",
        "command.unqueue" => "取回最近一条排队消息继续编辑",
        "command.rename" => "重命名此会话（/rename --clear 可重置）",
        "command.models" => "打开模型设置",
        "command.sessions" => "浏览已保存的会话",
        "command.project" => "打开或切换当前项目",
        "command.worktree" => "创建 git worktree 并在其中对话",
        "command.workspace" => "查看并切换工作区",
        "command.dir" => "为当前对话选择工作目录",
        "command.approval" => "Agent 审批设置（/approval local 使用 Teshi 策略）",
        "command.agent" => "选择会话 Agent（Native 或已安装的 ACP）",
        "command.acp" => "管理已安装的 ACP Agent",
        "command.settings" => "选择 ACP 模型、模式、思考等设置",
        "command.preferences" => "Teshi 设置：界面语言与 AI 提示附加段",
        "command.agent-profile" => "选择 Native Agent 配置",
        "command.generate" => "启动 需求 → 测试点 → 场景 生成",
        "command.continue" => "批准测试点后继续生成",
        // ── Explore and MindMap content panes ───────────────
        "features.title.search" => "功能 [/] 搜索",
        "features.title.count" => "功能（{count}）[/] 文件搜索",
        "features.title.prefix" => "功能 ",
        "features.loading" => "加载中...",
        "features.empty.scanning" => "正在扫描 Feature 文件...",
        "features.empty.none" => "(没有功能文件)",
        "features.empty.indexing" => "正在索引标签...",
        "features.empty.tags_search" => "没有文件同时匹配标签与搜索",
        "features.empty.tags" => "没有文件匹配所选标签",
        "features.empty.requirement" => "所选需求没有关联的 Feature。",
        "features.empty.search" => "没有文件匹配搜索",
        "scenarios.title" => "场景（{count}）",
        "scenarios.empty.select" => "选择一个功能；内容按需加载",
        "scenarios.deleted" => " （已删除的功能；见 Git 差异）",
        "pane.feature_content" => "功能内容",
        "steps.pane" => "步骤",
        "steps.empty" => " (无步骤)",
        "explore.feature" => " 功能",
        "explore.background" => " 背景",
        "explore.background_label" => " 背景：",
        "explore.examples" => " 示例：",
        "mindmap.pane.current" => "思维导图 [当前功能]",
        "mindmap.pane" => "思维导图",
        "mindmap.filtered" => "[已筛选]",
        "mindmap.highlighted" => "[已高亮]",
        "mindmap.budget" => "该功能超出交互式思维导图预算，其场景与步骤仍可在“探索”中查看。",
        "mindmap.empty.title" => "暂无可展示的 Gherkin 步骤。",
        "mindmap.empty.hint" => "按 [4] 前往探索浏览或创建 .feature 文件，或按 [p] 打开 AI 面板。",
        "mindmap.preview.empty" => "在左侧思维导图选择一个步骤以预览所属场景。",
        "mindmap.dropdown.title" => "切换场景位置",
        "mindmap.dropdown.open" => "打开 ",
        "mindmap.dropdown.open.key" => "打开 [Enter] ",
        "mindmap.dropdown.scenario" => "场景",
        "mindmap.dropdown.background" => "背景",
        "mindmap.ai.select" => "请先选择一个 Gherkin 步骤节点，再生成 AI 草稿",
        "mindmap.ai.review" => "请结合这个 Gherkin 步骤与场景上下文，分析潜在边界条件或优化建议。",
        "mindmap.status.select_step" => "请先选择一个 Gherkin 步骤节点",
        "mindmap.status.single_location" => "该步骤仅出现在当前场景中（按 [e] 可在探索中打开）",
        "mindmap.status.opened_in_explore" => "已在探索中打开 {scenario}（{file}）",
        "preview.pane" => "场景预览",
        // ── Session browser ─────────────────────────────────
        "sessions.title" => " 会话 · {project} · {count} ",
        "sessions.title.legacy" => " 旧版 / 未分配 · {count} ",
        "sessions.hint.legacy" => " 加载后历史仍保持未分配。",
        "sessions.hint.scope" => " 仅当前项目。旧历史请用 /sessions legacy。",
        "sessions.empty" => "  没有已保存的会话。",
        "sessions.empty.hint" => "  输入 /new 开始一个将被保存的会话。",
        "sessions.row" => " {marker} {title}  ·  {count} 条消息  ·  {size}",
        "sessions.row.meta" => "     {dir}  ·  {age}  ·  {model}",
        "sessions.unassigned" => "未分配",
        "sessions.load" => "加载 [Enter] ",
        "sessions.delete" => "删除 [dd/Del] ",
        "age.just_now" => "刚刚",
        "age.minutes" => "{n} 分钟前",
        "age.hours" => "{n} 小时前",
        "age.days" => "{n} 天前",
        // ── Test Points tab ─────────────────────────────────
        "tp.tree.title" => "测试点（{filter}）",
        "tp.canvas.title" => "测试点思维导图（{filter}）",
        "tp.canvas.empty" => "暂无测试点。按 [a] 新建节点，或按 [S] 从 Feature 反向提取。",
        "tp.filter.all" => "全部",
        "tp.filter.uncovered" => "未覆盖",
        "tp.filter.linked" => "已关联",
        "tp.filter.passed" => "通过",
        "tp.filter.failed" => "失败",
        "tp.filter.proposed" => "待批准",
        "tp.filter.approved" => "已批准",
        "tp.filter.rejected" => "已驳回",
        "tp.filter.needs_review" => "需复审",
        "tp.tree.empty" => "暂无测试点。按 [a] 新建节点或按 [S] 从场景提取。",
        "tp.fe.title" => "FE 需求 [/] 搜索",
        "tp.fe.all" => "全部需求",
        "tp.fe.empty" => "暂无测试点关联需求。",
        "tp.fe.no_match" => "没有匹配的 FE 需求。",
        "tp.fe.btn.toggle" => " FE 侧栏",
        "tp.fe.btn.toggle.key" => " FE [Ctrl+G]",
        "tp.canvas.empty_filter" => "当前筛选“{filter}”下没有测试点。按 [f] 切换筛选。",
        "tp.canvas.empty_fe_filter" => "当前需求 / “{filter}”筛选下没有测试点。",
        "tp.canvas.badge.zoom" => "[全屏]",
        "tp.canvas.badge.edit" => "[编辑]",
        "tp.canvas.wheel_horizontal" => "导图滑动/滚轮方向：横向 (↔)",
        "tp.canvas.wheel_vertical" => "导图滑动/滚轮方向：竖向 (↕)",
        "pane.crumb.tp.fe" => "测试点 › 需求",
        "tp.status.uncovered" => "未生成场景",
        "tp.status.linked" => "已关联场景",
        "tp.status.running" => "运行中",
        "tp.status.passed" => "运行通过",
        "tp.status.failed" => "运行失败",
        "tp.status.blocked" => "已阻塞",
        "tp.review.proposed" => "待批准",
        "tp.review.approved" => "已批准",
        "tp.review.rejected" => "已驳回",
        "tp.review.needs_review" => "需复审",
        "tp.details.title.edit" => "检查器 [编辑]",
        "tp.details.title" => "检查器",
        "tp.details.empty" => "在左侧思维导图中选择一个节点。",
        "tp.details.empty_project" => "按 [a] 新建测试点，或按 [S] 从 .feature 场景反向提取。",
        "tp.details.unavailable" => "选中的测试点不可用。",
        "tp.branch.root" => "项目根节点",
        "tp.branch.group" => "分组",
        "tp.branch.points_total" => "共 {total} 个测试点 · {linked} 已关联 · {uncovered} 未覆盖",
        "tp.branch.exec_summary" => "{passed} 通过 · {failed} 失败",
        "tp.branch.children" => "直接子节点：{n}",
        "tp.branch.scenarios" => "已关联场景：{n}",
        "tp.branch.empty" => "当前项目还没有测试点。",
        "tp.branch.hint" => {
            "按 [g] 为未覆盖测试点生成场景，按 [r] 运行已关联场景，或按 [a] 添加子节点。"
        }
        "tp.steps.more" => "… 其余 {n} 步",
        "tp.field.title" => "标题",
        "tp.field.note" => "备注",
        "tp.field.objective" => "目标",
        "tp.field.preconditions" => "前置条件",
        "tp.field.expected" => "预期结果",
        "tp.field.hierarchy" => "层级路径",
        "tp.no_scenario_hint" => "尚未生成场景。按 [g] 一键生成 Gherkin 场景框架。",
        "tp.realized" => "已关联场景 [o]：",
        "tp.line" => "第 {n} 行",
        "tp.excerpts.title" => "需求来源 [Enter]：",
        "tp.excerpts.empty" => "无关联需求",
        "tp.excerpt.ok" => "有效",
        "tp.excerpt.stale" => "已过期",
        "tp.status.no_points" => "暂无测试点 — 按 [a] 新建，或按 [S] 从 .feature 提取",
        "tp.status.no_selection" => "当前节点下没有测试点 — 按 [a] 新建",
        "tp.status.already_linked" => "选中测试点均已关联场景（按 [o] 打开或 [r] 运行）",
        "tp.status.scaffolded" => "已在 {file} 生成 {count} 个场景 — 按 [o] 打开或 [r] 运行",
        "tp.status.all_synced" => "现有 .feature 场景均已关联到测试点",
        "tp.status.synced" => "已从 .feature 文件提取 {count} 个场景到思维导图",
        "tp.status.no_linked_to_run" => "尚未关联场景 — 按 [g] 一键生成场景",
        "tp.status.no_scenario_to_open" => "该测试点尚未关联场景 — 按 [g] 一键生成场景",
        "tp.status.feature_not_found" => "项目中未找到关联的功能文件：{file}",
        "tp.status.load_feature_failed" => "无法打开 {file}：{err}",
        "tp.status.no_excerpt" => "该测试点尚未关联需求文档",
        "tp.status.select_node_to_edit" => "请先选择一个分组或测试点节点再编辑",
        "tp.status.deleted_node" => "已删除测试点节点“{name}”（按 [u] 撤销）",
        "tp.status.undid" => "已撤销测试点修改（按 [Ctrl+R] 重做）",
        "tp.status.redid" => "已重做测试点修改",
        "tp.status.running_first_feature" => {
            "正在运行 {file} 中的 {count} 个场景（另有 {other} 个在其他功能文件）"
        }
        // ── Model profiles ──────────────────────────────────
        "model.panel.title" => " 模型配置 ",
        "model.panel.add" => " 添加模型配置 ",
        "model.panel.edit" => " 编辑模型配置 ",
        "model.empty" => "  未找到模型配置。",
        "model.empty.hint" => "  按 a 添加，或将 TOML 文件放到",
        "model.active" => "  [当前]",
        "model.add" => "添加 [a] ",
        "model.edit" => "编辑 [e] ",
        "model.delete" => "删除 [dd/Del] ",
        "model.use" => "使用 [Enter] ",
        "model.form.save" => "保存 [Enter] ",
        "model.form.type_here" => "(在此输入...)",
        "model.form.empty" => "(空)",
        "model.field.name" => "名称",
        "model.field.provider" => "提供方",
        "model.field.model" => "模型",
        "model.field.base_url" => "Base URL",
        "model.field.api_key" => "API Key",
        "model.field.max_tokens" => "最大 Token",
        "model.field.temperature" => "温度",
        // ── Auth overlay ────────────────────────────────────
        "auth.title" => " 认证管理 ",
        "auth.add.title" => "添加提供方",
        "auth.add.hint" => "请在命令行使用 'teshi auth login' 添加提供方 API Key。",
        "auth.remove.title" => "移除提供方：{provider}",
        "auth.remove.hint" => "请在命令行使用 'teshi auth remove <provider>' 移除。",
        "auth.overview.title" => "模型配置（共享存储）",
        "auth.empty" => "  尚未配置模型。",
        "auth.empty.hint" => "  使用 'teshi auth login' 或按 m 添加。",
        "auth.active_id" => "  当前 ID：",
        "auth.key" => " 密钥：",
        // ── Project picker and switch overlays ──────────────
        "project.recent.empty" => "没有最近项目",
        "project.picker.hint" => "[O] 打开路径 · [W] 工作区管理 · ↑/↓ 选择 · Enter 打开 · Esc 取消",
        "project.open" => " 打开项目 ",
        "project.open_path" => " 打开项目路径 ",
        "project.open_path.prompt" => "输入项目目录后按 Enter：",
        "project.open_path.hint" => "Enter 打开 · Backspace 编辑 · Esc 取消",
        "project.dirty.title" => " 处理项目状态 ",
        "project.dirty.body" => "需先处理未保存的项目状态。",
        "project.dirty.hint" => "[S] 保存并切换   [D] 放弃并切换   [Esc] 取消",
        "project.busy.title" => " 停止项目任务 ",
        "project.busy.body" => "仍有属于该项目的任务在运行。",
        "project.busy.hint" => "[S] 停止任务并切换   [Esc] 取消",
        "project.busy.wait" => "请等待所属任务退出后再切换。",
        // ── Workspace overlay ────────────────────────────────
        "workspace.panel.browse" => " 工作区 ",
        "workspace.panel.detail" => " {name} ",
        "workspace.panel.empty" => "还没有工作区",
        "workspace.panel.open_short" => "打开 [↵]",
        "workspace.panel.new" => "新建 [n]",
        "workspace.panel.inspect" => "查看 [i]",
        "workspace.panel.add_member_btn" => "+目录 [m]",
        "workspace.panel.create_worktree_btn" => "+Worktree [w]",
        "workspace.panel.archive_member_btn" => "-目录 [x]",
        "workspace.panel.add_ref_btn" => "+参考 [a]",
        "workspace.panel.remove_ref_btn" => "-参考 [x]",
        "workspace.panel.rename_btn" => "重命名 [r]",
        "workspace.panel.delete_btn" => "注销 [d]",
        "workspace.panel.back" => "返回 [Esc]",
        "workspace.panel.counts" => "({members} 个目录, {refs} 个参考)",
        "workspace.panel.meta" => "ID: {id} · 端口段: {ports}",
        "workspace.panel.meta_target" => " · 构建目录: {dir}",
        "workspace.panel.initializing" => "正在后台执行 workspace.toml 初始化…",
        "workspace.panel.missing" => "缺失",
        "workspace.panel.ref" => "参考",
        "workspace.panel.create" => " 新建工作区 ",
        "workspace.panel.create.name" => "名称",
        "workspace.panel.create.dir" => "目录",
        "workspace.panel.create.notes" => "Tab/↑↓ 切换字段 · Ctrl+U 清空 · Enter 创建 · Esc 取消",
        "workspace.panel.create.confirm" => "创建 [Enter]",
        "workspace.panel.add_member" => " 为 {name} 添加目录 ",
        "workspace.panel.add_member.dir" => "目录",
        "workspace.panel.add_member.notes" => "Ctrl+U 清空 · Enter 添加 · Esc 取消",
        "workspace.panel.add_member.confirm" => "添加 [Enter]",
        "workspace.panel.create_worktree" => " 创建 Worktree ",
        "workspace.panel.create_worktree.branch" => "分支名",
        "workspace.panel.create_worktree.base" => "基准分支",
        "workspace.panel.create_worktree.path" => "路径",
        "workspace.panel.create_worktree.notes" => {
            "Tab/↑↓ 切换字段 · 基准留空为 HEAD · Enter 创建并进入 · Esc 取消"
        }
        "workspace.panel.create_worktree.confirm" => "创建并进入 [Enter]",
        "workspace.panel.rename" => " 重命名 {name} ",
        "workspace.panel.rename.field" => "名称",
        "workspace.panel.rename.notes" => "Ctrl+U 清空 · Enter 保存 · Esc 取消",
        "workspace.panel.rename.confirm" => "重命名 [Enter]",
        "workspace.panel.add_ref" => " 添加参考目录 ",
        "workspace.panel.add_ref.path" => "路径",
        "workspace.panel.add_ref.label" => "标签",
        "workspace.panel.add_ref.notes" => "Tab/↑↓ 切换字段 · Ctrl+U 清空 · Enter 添加 · Esc 取消",
        "workspace.panel.add_ref.confirm" => "添加 [Enter]",
        "workspace.panel.delete" => " 注销工作区 ",
        "workspace.panel.delete.body" => "注销“{name}”？目录仍保留在磁盘上。",
        "workspace.panel.remove_ref" => " 移除参考目录 ",
        "workspace.panel.remove_ref.body" => "移除参考目录“{label}”？",
        "workspace.panel.remove_ref.confirm" => "移除 [Enter/y]",
        "workspace.panel.archive_member" => " 移除目录 ",
        "workspace.panel.archive_member.body_plain" => {
            "从当前工作区移除“{name}”？本地目录会保留，仅取消注册。"
        }
        "workspace.panel.archive_member.body_worktree" => {
            "归档 worktree “{name}”？将删除该 worktree 目录，并保留其 git 分支。"
        }
        "workspace.panel.archive_member.confirm" => "移除 [Enter/y]",
        "workspace.sidebar.unspecified" => "未指定",
        // ── Lightweight directory picker ───────────────────
        "dir.picker.title" => " 选择工作目录 ",
        "dir.picker.empty" => "暂无可用目录",
        "dir.picker.worktree_tag" => "工作树",
        "dir.picker.unassigned_hint" => "不绑定目录（跨工作区共享）",
        "dir.picker.open_btn" => "选用 [↵]",
        "dir.picker.input_btn" => "输入路径 [o]",
        "dir.picker.worktree_btn" => "+Worktree [w]",
        "dir.picker.input_title" => " 输入本地目录路径 ",
        "dir.picker.input_field" => "目录",
        "dir.picker.input_notes" => "Ctrl+U 清空 · Ctrl+W 删词 · Enter 选用 · Esc 返回",
        "dir.picker.input_confirm" => "使用 [Enter]",
        "dir.picker.error.empty" => "目录路径不能为空",
        "dir.picker.error.invalid" => "目录不可用：{error}",
        "project.switch.to" => "切换到 {path}",
        // ── Requirements tree and editor ────────────────────
        "req.scope.all" => "全部项目",
        "req.scope.none" => "无项目",
        "req.scope.current" => "当前项目",
        "req.scope.workspace" => "工作区 {name}",
        "req.view.iteration" => "迭代",
        "req.view.folders" => "文件夹",
        "req.view.path" => "路径",
        "req.iteration.all" => "全部",
        "req.iteration.unassigned" => "未分配",
        "req.states.all" => " · 全部状态",
        "req.states.pending" => " · 仅未完成",
        "req.tree.title" => "{status} · [/] 搜索",
        "req.tree.status" => "{scope} · {view} · 迭代：{iteration}",
        "req.tree.identity_error" => "项目标识：{error}",
        "req.tree.none" => "还没有需求文档。Ctrl+n 新建；范围 [o]：全部 / 无项目。",
        "req.tree.no_match" => "没有匹配 /{query} 的需求\nEsc：清除搜索   Enter：保留筛选",
        "req.tree.empty" => "此范围内没有需求。\no：切换范围   b：关联所选\nCtrl+n：为当前项目新建",
        "req.tree.empty_workspace" => {
            "工作区 {name} 暂无关联需求。\no：切换范围   b：关联所选\nCtrl+n：为工作区 {name} 新建"
        }
        "req.editor.title" => "需求",
        "req.source.title" => "源文件",
        "req.missing_suffix" => "（文件缺失）",
        "req.missing_file" => "索引的文档文件在磁盘上缺失。",
        "req.priority.title" => " 优先级：{value} ",
        "req.priority.unset" => "未设置",
        "req.linked.title" => "关联测试点",
        "req.linked.select" => "选择需求后，可查看和添加测试点。",
        "req.linked.restore" => "请恢复缺失的需求文件，按 R 重新加载。",
        "req.linked.save_first" => "先按 Ctrl+S 保存需求，再添加测试点。",
        "req.linked.content" => "请填写需求标题或正文，再按 Ctrl+S 保存。",
        "req.linked.empty" => "暂无测试点。新建后会自动关联当前需求。",
        "req.linked.add" => "添加测试点",
        "req.linked.add.key" => "添加测试点 [a]",
        "req.linked.edit" => "[编辑]",
        "req.linked.title_input" => "标题",
        "req.linked.cancel" => "取消 [Esc]",
        "req.linked.cancelled" => "标题为空，未保存更改",
        "req.linked.done" => "保存 [Enter]",
        "req.linked.back" => "返回 [Esc]",
        "req.linked.preview" => "从目录选择文档，或新建需求。",
        "req.status.planned" => "[计划中]",
        "req.status.implemented" => "[已实现]",
        "req.status.verified" => "[已验证]",
        // ── Agent panels ────────────────────────────────────
        "agent.panel.select" => " 为本次会话选择 Agent ",
        "agent.panel.installed" => " 已安装的 ACP Agent（{count}） ",
        "agent.panel.registry" => " 官方 ACP Registry（{count} 个 Agent） ",
        "agent.panel.title" => " Agent ",
        "agent.install" => "安装 [Enter] ",
        "agent.use" => "使用 [Enter] ",
        "agent.registry.browse" => "Registry [i] ",
        "agent.native" => "Teshi Native",
        "agent.selected" => " [已选]",
        "agent.installed" => "[已安装]",
        "agent.available" => "[可安装]",
        "agent.no_description" => "无描述",
        "agent.registry.loading" => "正在加载官方 ACP Registry...",
        "agent.registry.empty" => "Registry 中还没有 Agent",
        "agent.installed.empty" => "未安装 ACP Agent · 按 i 浏览 Registry",
        "agent.empty" => "没有可用的 Agent",
        "agent.config.title" => " Agent 配置 ",
        "agent.apply" => "应用 [Enter] ",
        "agent.profile.no_desc" => "(无描述)",
        "agent.profile.none" => "  没有配置",
        "agent.profile.empty" => "未选择配置",
        "agent.profile.section" => "配置",
        "agent.profile.name" => "  名称：",
        "agent.profile.description" => "  描述：",
        "agent.profile.empty_value" => "(空)",
        "agent.prompt.section" => "系统提示词（预览）",
        "agent.config.section" => "配置项",
        "agent.tools.all" => "全部工具",
        "agent.tools.none" => "无",
        "agent.tools.enabled" => "已启用 {count} 个",
        "agent.tools.label" => "  工具：",
        "agent.skills.hint" => "(在 agent.yaml 中配置)",
        "agent.skills.label" => "  技能：",
        "agent.model.active" => "(当前模型配置)",
        "agent.model.label" => "  模型：",
        "agent.apply_hint" => "Enter 应用 · Esc 关闭",
        // ── Chat panel and composer ─────────────────────────
        "chat.panel.title" => " AI 对话 ",
        "chat.context.default_prompt" => "请分析附带的上下文。",
        "draft.pasted_text" => "粘贴文本 #{number}",
        "draft.pasted_text_lines" => "粘贴文本 #{number} +{lines} 行",
        "chat.mention.last_fail_empty" => "暂无失败记录",
        "chat.mention.category.issue" => "需求（{count}）",
        "chat.mention.category.tp" => "测试点（{count}）",
        "chat.mention.category.feature" => "Feature 文件（{count}）",
        "chat.mention.current" => "[正在查看]",
        "chat.mention.no_matches" => "无匹配上下文",
        "chat.session.prefix" => "· 会话：",
        "chat.agent.suffix" => "· Agent：{name} ",
        "chat.greeting" => "欢迎使用 AI 对话！在下方输入消息后按 Enter。",
        "chat.greeting.embedded" => "欢迎使用 AI 对话！",
        "chat.hint.preselected" => "已预选 Agent，尚未连接。聚焦输入框开始，或使用 /agent。",
        "chat.hint.no_agent" => "未选择 Agent。用 /agent 选择，或聚焦输入框使用 Teshi Native。",
        "chat.hint.auth" => {
            "提示：运行 'teshi auth login' 或设置 TESHI_LLM_API_KEY 以启用 AI 回复。"
        }
        "chat.ready" => "就绪",
        "chat.agent_native" => " Agent Native ▾ ",
        "chat.agent" => " Agent ▾ ",
        "chat.model" => " 模型 {model} ▾ ",
        "chat.model.select" => "选择",
        "chat.waiting" => "等待 Agent…",
        "chat.activity" => "活动",
        "chat.thinking" => "思考中",
        "chat.thought" => "思考",
        "chat.replying" => "正在回复…",
        "chat.stream.tokens.one" => " ({tokens} token)",
        "chat.stream.tokens.other" => " ({tokens} tokens)",
        "chat.stream.speed.one" => " ({tokens} token · {speed} tok/s)",
        "chat.stream.speed.other" => " ({tokens} tokens · {speed} tok/s)",
        "chat.role.you" => "你",
        "chat.role.teshi" => "Teshi",
        "chat.queued" => "已排队 {count}：",
        "chat.queued.tail" => " · /unqueue 可编辑 · {state}",
        "chat.queue.more" => "Enter 继续排队 · Alt+Enter 立即发送",
        "chat.queue.resume" => "Enter 发送以恢复队列",
        "chat.queue.btn.send_now" => " ▶ 立即发 ",
        "chat.queue.btn.edit" => " 编辑 ",
        "chat.queue.overflow" => "… 还有 {count} 条排队中",
        "chat.sessions_loading" => "正在加载会话…",
        "chat.image.loading" => "正在加载图片…",
        "chat.image.error" => "无法显示图片：{reason}",
        "chat.image.scroll" => "滚动以显示图片",
        "chat.scroll.jump_bottom" => " ↓ 回到底部 ",
        "chat.scroll.jump_streaming" => " ↓ 正在输出 · 回到底部 ",
        "chat.scroll.jump_compact" => " ↓ 到底部 ",
        "chat.composer.send" => " 发送 ↵  ",
        "chat.composer.send.compact" => " 发送 ",
        "chat.composer.queue" => " 排队 ↵  ",
        "chat.composer.queue.compact" => " 排队 ",
        "chat.composer.send_now" => " ⚡ 立即发 ",
        "chat.composer.send_now.compact" => " ⚡ ",
        "chat.composer.stop" => " ■ 中断  ",
        "chat.composer.stop.compact" => " ■ ",
        "chat.queue.btn.send_now.compact" => " ⚡ ",
        "chat.queue.btn.edit.compact" => " ✎ ",
        "chat.chats_back" => " ‹ 返回 ",
        "chat.new.compact" => "+ 新建",
        "chat.close.compact" => "关闭",
        "chat.agent.compact" => "Agent",
        "chat.model.compact" => "模型",
        "chat.composer.placeholder" => "输入消息 (Ctrl+O 打开编辑器)",
        "chat.composer.placeholder.busy" => "输入追问 (Enter 排队 · Alt+Enter 立即发送)",
        "chat.composer.trigger.acp" => "# ACP",
        "chat.composer.trigger.model" => "$ 模型",
        "chat.composer.trigger.slash" => "/ 命令",
        "chat.composer.newline_hint" => "Ctrl+J 换行",
        "chat.history.title" => " 历史提示词 ",
        "chat.history.scope.session" => " 当前会话 ",
        "chat.history.scope.all" => " 全部会话 ",
        "chat.history.filter" => "筛选: ",
        "chat.history.empty.session" => "当前会话暂无历史提示词（按 Tab 查看全部会话）",
        "chat.history.empty.all" => "无匹配项",
        "chat.history.select" => "Enter 选用  ",
        "chat.history.toggle_all" => "Tab 全部会话  ",
        "chat.history.toggle_session" => "Tab 当前会话  ",
        "chat.history.cancel" => "Esc 取消",
        "chat.continue_button" => " ▶ 继续 ",
        "chat.chats.title" => " 会话 ",
        "chat.new" => " 新建 [a]",
        "chat.close" => " 关闭 [x]",
        "chat.settle" => " 收尾",
        "chat.settle.key" => "✓ 收尾 [s]",
        "chat.reopen" => " 恢复",
        "chat.reopen.key" => "↺ 恢复 [s]",
        "chat.sidebar.search" => "筛选会话列表…",
        "chat.sidebar.working" => "运行中",
        "chat.sidebar.draft" => "草稿",
        "chat.sidebar.awaiting_approval" => "◆ 待确认",
        "chat.sidebar.awaiting_approval_compact" => "◆ 问",
        "chat.sidebar.settled" => "已收尾",
        "chat.sidebar.done" => "✓ 已完成",
        "chat.sidebar.no_matches" => "无匹配会话",
        "chat.sidebar.show_more" => "▾ 还有 {count} 条",
        "chat.sidebar.show_less" => "▴ 收起",
        "chat.pick_session" => "选择一个会话",
        "chat.send" => " 发送",
        "chat.send.key" => " 发送 [Enter]",
        "chat.focus" => " 聚焦",
        "chat.focus.key" => " 聚焦 [i/Enter]",
        "chat.blur" => " 失焦",
        "chat.blur.key" => " 失焦 [Esc]",
        "chat.model_chip" => " 模型",
        "chat.model_chip.key" => " 模型 [m]",
        "chat.chats_chip" => " 会话",
        "chat.chats_chip.key" => " 会话 [Ctrl+g]",
        "mode.chats" => "[会话] ",
        "chat.hint.chats_normal" => "Esc 后 j/k 滚动",
        "chat.hint.chats_browse" => {
            "j/k 移动 · h/l 切层级 · Space 折叠 · Enter 打开 · n 需关注 · s 收尾 · / 搜索 · z 已收尾"
        }
        "chat.hint.chats_search" => "输入筛选会话 · ↑↓ 选择 · Enter 打开 · Esc 清除",
        "chat.hint.normal_sidebar" => {
            "h 会话 · j/k/l/方向键 滚动 · g/G 到首尾 · Ctrl+D/U 半页 · [/] 会话"
        }
        "chat.hint.normal" => "hjkl/方向键 滚动 · g/G 到首尾 · [/] 会话 · n/Alt+N 需关注",
        "chat.pending.title" => " 待确认的 Agent 变更 ",
        "chat.permission.unknown" => "Agent 未提供工具详情",
        "dialog.switch.title" => "中断当前回合并切换 Agent？",
        "dialog.switch.body" => "切换将重置 ACP 会话，聊天记录保留。",
        "dialog.switch.confirm" => "[中断并切换]",
        "editor.source" => " 源码 [F4]",
        "explore.stop" => " 停止 [x]",
        "status.run_stopped" => "已停止测试运行",
        "status.stopping" => "正在停止测试运行…",
        "status.no_run" => "当前没有运行中的测试",
        "status.no_failed" => "当前范围内没有失败场景",
        "chat.permission.title" => " ACP 请求权限 ",
        "chat.change.accept" => " 接受",
        "chat.change.reject" => " 驳回",
        "chat.change.diff" => " 差异",
        "chat.change.summary" => " 摘要",
        "chat.change.more_lines" => "… 还有 {n} 行",
        "chat.permission.inline_title" => "  ◆ ACP Agent 请求权限",
        "chat.permission.allow" => " 允许 [Enter]",
        "chat.permission.allow_compact" => " [Enter]",
        "chat.permission.remember" => " 记住 [w]",
        "chat.permission.remember_compact" => " [w]",
        "chat.permission.reject" => " 拒绝 [Esc]",
        "chat.permission.reject_compact" => " [Esc]",
        "chat.permission.hint" => "    Enter: 允许 · w: 记住 · Esc: 拒绝 · j/k: 移动",
        "chat.permission.scope.workspace" => "工作区",
        "chat.permission.scope.folder" => "文件夹",
        // ── Requirement overlays ────────────────────────────
        "req.overlay.unsaved.title" => "需求未保存",
        "req.overlay.unsaved.body" => "{title} 有未保存的更改。",
        "req.overlay.save" => "[S] 保存",
        "req.overlay.discard" => "[D] 放弃",
        "req.overlay.cancel" => "[Esc] 取消",
        "req.overlay.select" => "选择 [Enter]",
        "req.overlay.toggle" => "切换 [Space]",
        "req.overlay.save_enter" => "保存 [Enter]",
        "req.overlay.add" => "添加 [Enter]",
        "req.overlay.confirm" => "确认 [Enter]",
        "req.overlay.delete" => "删除 [Enter]",
        "req.overlay.color" => "颜色 [c]",
        "req.overlay.front" => "前缀 [f]",
        "req.overlay.next_field" => "下一字段 [Tab]",
        "req.overlay.field.name" => "名称",
        "req.overlay.field.condition" => "条件",
        "req.overlay.filter.title" => "筛选迭代",
        "req.overlay.folders.title" => "{title} 的文件夹",
        "req.overlay.folders.none" => "还没有文件夹。关闭后选择 Inbox，再选择“新建文件夹…”。",
        "req.overlay.folders.none_checked" => "未勾选文件夹：需求会列在 Inbox 中。",
        "req.overlay.folders.checked" => "需求会列在每一个勾选的文件夹中。",
        "req.overlay.tags.title" => "{title} 的标签",
        "req.overlay.tags.new" => " ＋ 新标签…",
        "req.overlay.tags.new_buffer" => " 新标签：{buffer}",
        "req.overlay.tags.none" => "还没有标签。",
        "req.overlay.tags.note" => "标签属于文档，所有项目看到的是同一组。",
        "req.overlay.tags.no_color" => "无颜色",
        "req.overlay.tags.before" => "标题前",
        "req.overlay.tags.after" => "标题后",
        "req.overlay.folder.new" => "新建文件夹",
        "req.overlay.folder.new_child" => "在 {parent} 中新建子文件夹",
        "req.overlay.folder.hint" => "用 / 创建嵌套文件夹，例如 Chat/Archive。",
        "req.overlay.rename.query" => "重命名保存的查询",
        "req.overlay.rename.folder" => "重命名文件夹",
        "req.overlay.rename.hint" => "需求与查询的引用保持不变。",
        "req.overlay.query.matches_one" => "匹配 1 条需求",
        "req.overlay.query.matches" => "匹配 {count} 条需求",
        "req.overlay.query.error" => "! {error}",
        "req.overlay.query.help1" => "字段：status、priority、iteration、title、folder",
        "req.overlay.query.help2" => "& = 与，| = 或，! = 非；& 优先级高于 |",
        "req.overlay.query.help3" => "示例：status=planned & priority=P1 | folder=AI/Chat",
        "req.overlay.query.edit" => "编辑保存的查询",
        "req.overlay.query.new" => "新建保存的查询",
        "req.overlay.query.delete.title" => "删除保存的查询",
        "req.overlay.query.delete.body" => "删除保存的查询“{name}”？",
        "req.overlay.query.delete.note" => "需求不会改变。",
        "req.overlay.folder.delete.title" => "删除文件夹",
        "req.overlay.folder.delete.body" => "删除文件夹“{name}”及其子文件夹？",
        "req.overlay.folder.delete.none" => "没有需求回到 Inbox。",
        "req.overlay.folder.delete.one" => "1 条需求回到 Inbox。",
        "req.overlay.folder.delete.many" => "{n} 条需求回到 Inbox。",
        "req.overlay.folder.delete.note" => "需求文档本身不会被删除。",
        "req.overlay.requirement.delete.title" => "删除需求",
        "req.overlay.requirement.delete.body" => "删除需求“{title}”（{id}）？",
        "req.overlay.requirement.delete.note1" => "这会将它从全局需求库中移除。",
        "req.overlay.requirement.delete.note2" => "关联的测试点会保留，并成为缺失来源的链接。",
        "req.overlay.iteration.title" => "设置迭代",
        "req.overlay.iteration.field" => "迭代",
        "req.overlay.iteration.hint" => "留空表示该需求未分配。",
        "req.overlay.priority.title" => "需求优先级",
        "req.overlay.scope.title" => " 确认生成来源范围 ",
        "req.overlay.scope.store" => "需求库：{path}",
        "req.overlay.scope.store_id" => "库 ID：{id}",
        "req.overlay.scope.iteration" => "迭代范围：{filter}",
        "req.overlay.scope.project" => "项目范围：{scope}",
        "req.overlay.scope.confirm" => "确认 [Enter] ",
        "req.overlay.scope.iteration_key" => "迭代 [i] ",
        "req.overlay.scope.uninitialized" => "(未初始化)",
        "status.a_project_switch_is_already_being_prepared" => "正在准备项目切换",
        "status.acp_agents_move_enter_select_i_registry_esc_close" => {
            "ACP Agent：↑↓ 移动 · Enter 选择 · i Registry · Esc 关闭"
        }
        "status.acp_registry_unavailable_fetch_worker_stopped" => {
            "ACP Registry 不可用：获取线程已停止"
        }
        "status.acp_registry_move_enter_install_esc_close" => {
            "ACP Registry：↑↓ 移动 · Enter 安装 · Esc 关闭"
        }
        "status.acp_agent_requests_permission_enter_to_allow_esc_to_reject" => {
            "ACP Agent 请求权限 — Enter 允许，w 记住，Esc 拒绝"
        }
        "status.acp_install_failed_worker_stopped" => "ACP 安装失败：线程已停止",
        "status.acp_permission_request_is_no_longer_pending" => "ACP 权限请求已失效",
        "status.acp_permission_has_no_allow_option" => "ACP 权限没有可允许的选项",
        "status.acp_permission_remembered" => "已记住此{scope}的 ACP 权限",
        "status.acp_permission_remember_failed" => "无法记住 ACP 权限：{error}",
        "status.ai_cleared_filter" => "AI 已清除筛选",
        "status.ai_cleared_highlights" => "AI 已清除高亮",
        "status.ai_error_llm_handle_not_available" => "AI 错误：LLM 句柄不可用",
        "status.ai_error_background_llm_thread_has_exited" => "AI 错误：后台 LLM 线程已退出",
        "status.ai_error_model_kept_calling_tools_after_final_response_limit" => {
            "AI 错误：模型在最终回复上限后仍持续调用工具"
        }
        "status.ai_not_configured" => "AI 未配置",
        "status.ai_preview_panel_closed" => "AI 预览面板已关闭",
        "status.ai_request_cancelled" => "AI 请求已取消",
        "explore.ai" => "AI 草稿 [a]",
        "explore.ai.review" => "请审查这个 Gherkin 场景，并建议一个遗漏的测试场景。",
        "explore.ai.diagnose" => "请根据所附证据解释执行结果，并建议下一步如何排查。",
        "explore.ai.select" => "请先选择场景，再准备 AI 草稿。",
        "explore.ai.project" => "请先在灵犀选择当前项目的对话，再回到探索按 a。",
        "status.add_model" => "添加模型",
        "status.agent_profiles_select_enter_apply_esc_close" => {
            "Agent 配置：↑↓ 选择 · Enter 应用 · Esc 关闭"
        }
        "status.all_scenarios_folded" => "已折叠全部场景",
        "status.already_on_that_project_active_work_was_preserved" => {
            "已在该项目中；现有工作已保留"
        }
        "status.approval_mode" => "审批模式",
        "status.auth_panel_opened_press_esc_to_close" => "已打开认证面板。按 Esc 关闭。",
        "status.auth_showing_provider_status" => "认证：正在显示提供方状态。",
        "status.back_to_tree_preview" => "返回树 + 预览",
        "status.background_run_started" => "后台运行已开始",
        "status.cannot_approve_resolve_stale_links_or_review_state" => {
            "无法批准：请先处理失效链接或评审状态"
        }
        "status.cannot_close_the_last_agent" => "无法关闭最后一个 Agent",
        "status.cannot_reject_this_test_point" => "无法驳回该测试点",
        "status.chat_selection_is_no_longer_available" => "聊天选区已失效",
        "status.chat_sidebar_hidden" => "会话侧栏已隐藏",
        "status.chat_sidebar_shown" => "会话侧栏已显示",
        "status.left_pane_hidden" => "左侧栏已隐藏",
        "status.left_pane_shown" => "左侧栏已显示",
        "status.clipboard_is_empty" => "剪贴板为空",
        "status.code_block_is_no_longer_available" => "代码块已失效",
        "status.completed_filter_applies_to_current_project_only" => "“已完成”筛选仅适用于当前项目",
        "status.confirm_generation_source_scope_enter_confirm_esc_cancel_i_c" => {
            "确认生成来源范围（Enter 确认 · Esc 取消 · i 修改迭代）"
        }
        "status.conversation_title_cannot_be_empty" => "会话标题不能为空",
        "status.copy_works_on_steps_only" => "只能在步骤上复制",
        "status.cycled_test_point_review_filter" => "已切换测试点评审筛选",
        "status.delete_works_on_steps_or_scenario_headers" => "只能删除步骤或场景标题",
        "status.deleted_feature_cannot_be_edited" => "已删除的功能无法编辑",
        "status.deleted_feature_cannot_be_run" => "已删除的功能无法运行",
        "status.deleted_step_is_read_only" => "已删除的步骤为只读",
        "status.deleted_node" => "已删除节点",
        "status.diff_view_explore_tab_shows_changes_d_to_close" => {
            "差异视图 — 探索页显示变更。[D] 关闭。"
        }
        "status.direct_no_review_generation_has_no_test_points_review_gate_s" => {
            "直接生成（免评审）没有测试点评审环节；发送生成请求即可继续。"
        }
        "status.edit_committed" => "编辑已提交",
        "status.edit_the_fields_and_press_enter_to_save" => "编辑字段后按 Enter 保存。",
        "status.editing_active" => "正在编辑",
        "status.enter_a_project_directory_or_press_esc_to_cancel" => "输入项目目录，或按 Esc 取消",
        "status.enter_editor_mode_first" => "请先进入编辑器模式",
        "status.exited_diff_view" => "已退出差异视图",
        "status.explore_edit_mode" => "探索编辑模式",
        "status.explore_mode" => "探索模式",
        "status.feature_load_deferred_save_edits_and_finish_pending_work_the" => {
            "功能加载已推迟：请保存编辑并完成待处理工作后重新选择"
        }
        "status.feature_loaded_ast_and_mindmap_scope_current_feature" => {
            "功能已加载；AST 与思维导图范围为当前功能"
        }
        "status.fill_in_the_fields_and_press_enter_to_save" => "填写字段后按 Enter 保存。",
        "status.focus_returned_to_tree" => "焦点已回到树",
        "status.focused_scenario" => "已聚焦场景",
        "status.fold_works_inside_a_scenario" => "折叠仅适用于场景内",
        "status.generation_canceled" => "生成已取消",
        "status.generation_source_scope_confirmed" => "生成来源范围已确认",
        "status.hiding_plaintext_secrets" => "正在隐藏明文密钥",
        "status.image_attached" => "已添加图片",
        "status.image_removed" => "已移除图片",
        "status.input_cleared" => "输入已清空",
        "status.input_deactivated" => "输入已失焦",
        "status.input_state_cleared" => "输入状态已清除",
        "status.inserted_new_step_line" => "已插入新步骤行",
        "status.inserted_scenario" => "已插入场景",
        "status.inserted_step_above" => "已在上方插入步骤",
        "status.inserted_step_below" => "已在下方插入步骤",
        "status.interrupt_the_current_run" => "中断当前运行？",
        "status.keep_or_clear_the_current_draft_before_editing_a_queued_mess" => {
            "编辑排队消息前，请保留或清除当前草稿"
        }
        "status.llm_not_configured_set_an_api_key_on_a_model_profile_or_tesh" => {
            "LLM 未配置：请在模型配置中设置 API Key，或设置 TESHI_LLM_API_KEY"
        }
        "status.legacy_unassigned_loading_keeps_history_unassigned_enter_loa" => {
            "旧版 / 未分配。加载后历史仍保持未分配。Enter 加载 · Esc 关闭"
        }
        "status.linked_requirement_to_current_project" => "已关联需求到当前项目",
        "status.loaded_legacy_session_history_remains_unassigned" => {
            "已加载旧版会话；历史仍保持未分配"
        }
        "status.loading_official_acp_registry" => "正在加载官方 ACP Registry...",
        "status.location_switched" => "位置已切换",
        "status.mindmap_is_display_only" => "思维导图仅供查看",
        "status.model_identifier_is_required" => "模型标识为必填项。",
        "status.model_profiles_m_a_add_e_edit_select_enter_activate_esc_clos" => {
            "模型配置 [m]。a 添加 · e 编辑 · ↑↓ 选择 · Enter 启用 · Esc 关闭"
        }
        "status.moved_step_down" => "步骤已下移",
        "status.moved_step_up" => "步骤已上移",
        "status.name_is_required" => "名称为必填项。",
        "status.new_line_is_available_on_step_lines_only" => "仅步骤行支持换行",
        "status.new_session_started" => "已开始新会话",
        "status.no_http_exchanges_to_expand" => "没有可展开的 HTTP 交互",
        "status.no_assistant_response_to_copy_a_code_block_from" => "没有可复制代码块的助手回复",
        "status.no_capture_for_this_step_showing_the_first_one" => "该步骤没有截图；显示第一张",
        "status.no_captured_screenshots_for_this_scenario" => "该场景没有截图",
        "status.no_chat_selection_to_copy" => "没有可复制的聊天选区",
        "status.no_completed_assistant_responses_to_copy" => "没有可复制的已完成助手回复",
        "status.no_custom_conversation_title_to_clear" => "没有可清除的自定义会话标题",
        "status.no_editable_text_region_on_this_line" => "该行没有可编辑的文本区域",
        "status.no_file_path_run_with_cargo_run_path_to_file_feature" => {
            "没有文件路径：请使用 `cargo run -- path/to/file.feature` 运行"
        }
        "status.no_interrupted_acp_task_to_continue" => "没有可继续的中断 ACP 任务",
        "status.no_queued_messages" => "没有排队消息",
        "status.no_recent_project_is_available" => "没有可用的最近项目",
        "status.workspace_locked" => "已锁定顶部工作区，切换会话时保持显示。",
        "status.workspace_unlocked" => "已解锁工作区，项目视图将跟随所选会话。",
        "status.workspace_panel_closed" => "已关闭工作区面板",
        "status.workspace_panel_empty" => "没有可用的工作区",
        "status.workspace_panel_select_enter_open_esc_close" => {
            "工作区：Enter 打开 · n 新建 · i 查看 · r 重命名 · d 注销 · Esc 关闭"
        }
        "status.workspace_panel_detail_hint" => {
            "工作区：Enter 打开 · m 添加目录 · w 新建 worktree · a 添加参考 · x 移除 · r 重命名 · d 注销 · Esc 返回"
        }
        "status.workspace_registry_unavailable" => "无法读取工作区注册表：{error}",
        "status.workspace_open_failed" => "无法打开工作区：{error}",
        "status.workspace_unknown" => "未知工作区：{error}",
        "status.workspace_name_cannot_be_empty" => "工作区名称不能为空",
        "status.workspace_dir_cannot_be_empty" => "目录路径不能为空",
        "status.workspace_created" => "已创建工作区 {name}",
        "status.workspace_create_failed" => "无法创建工作区：{error}",
        "status.workspace_member_added" => "已添加工作区目录",
        "status.workspace_member_add_failed" => "无法添加工作区目录：{error}",
        "status.workspace_member_initializing" => "已添加目录，正在后台执行 workspace.toml 初始化…",
        "status.workspace_member_init_done" => "工作区目录初始化完成",
        "status.workspace_member_init_failed" => {
            "已添加目录，但 workspace.toml 初始化失败：{error}"
        }
        "status.workspace_archive_last_member" => {
            "工作区仅剩最后一个目录，无法移除；如需清理请注销工作区"
        }
        "status.workspace_select_member_to_archive" => "请先选择要移除的目录",
        "status.workspace_member_archived" => "已移除目录 {name}（已保留在磁盘上）",
        "status.workspace_member_archived_worktree" => "已归档 worktree {name}（分支已保留）",
        "status.workspace_member_archived_target_cleared" => {
            "已归档 worktree {name}（分支已保留；共享构建目录已清除）"
        }
        "status.workspace_member_archive_failed" => "无法移除目录：{error}",
        "status.workspace_archive_active_worktree_dirty_or_busy" => {
            "归档当前 worktree 前请先保存或放弃未保存修改，并停止运行中的任务"
        }
        "status.workspace_archive_active_worktree_no_fallback" => {
            "工作区中没有其他可用的目录可切换，无法归档当前 worktree"
        }
        "status.workspace_archive_member_agent_busy" => {
            "归档 {name} 的 worktree 前请先停止该目录中运行中的会话"
        }
        "status.workspace_select_ref_to_remove" => "请先选择要移除的参考目录",
        "status.workspace_renamed_to" => "已将工作区重命名为 {name}",
        "status.workspace_rename_failed" => "无法重命名工作区：{error}",
        "status.workspace_deleted" => "已注销工作区 {name}",
        "status.workspace_delete_failed" => "无法删除工作区：{error}",
        "status.workspace_ref_added" => "已添加参考目录",
        "status.workspace_ref_add_failed" => "无法添加参考目录：{error}",
        "status.workspace_ref_removed" => "已移除参考目录",
        "status.workspace_ref_remove_failed" => "无法移除参考目录：{error}",
        "status.workspace_ref_path_cannot_be_empty" => "参考目录路径不能为空",
        "status.workspace_ref_is_context_only" => {
            "参考目录只给 Agent 当上下文，请打开一个工作区目录"
        }
        "status.workspace_refs_missing" => "工作区参考目录缺失：{paths}",
        "status.workspace_primary_member_missing" => "工作区 {name} 的主目录缺失：{path}",
        "status.dir_picker_hint" => {
            "目录：↑/↓ 选择 · Enter 选用 · o 输入路径 · w 新建 worktree · Esc 关闭"
        }
        "status.dir_picker_closed" => "已关闭目录选择器",
        "status.dir_selected" => "当前对话工作目录已设为 {path}",
        "status.dir_selected_new_chat" => "已在新对话中使用目录 {path}",
        "status.dir_selected_unassigned" => "当前对话已设为未指定目录（跨工作区共享）",
        "status.dir_selected_unassigned_new_chat" => "已新建未指定目录对话（跨工作区共享）",
        "status.workspace_member_missing" => "工作区 {name} 的目录缺失：{path}",
        "status.explore_details_hidden" => "运行详情已收起",
        "status.explore_details_shown" => "运行详情已展开",
        "status.no_run_details_for_selection" => "当前选择没有运行详情",
        "status.no_saved_sessions_found" => "未找到已保存的会话",
        "status.no_scenario_selected" => "未选择场景",
        "status.no_scenario_selected_for_step_insertion" => "未选择用于插入步骤的场景",
        "status.no_scenario_selected_to_run" => "未选择要运行的场景",
        "status.no_scenarios_to_run" => "没有可运行的场景",
        "status.no_selection_to_copy" => "没有可复制的选区",
        "status.no_step_to_edit" => "没有可编辑的步骤",
        "status.nothing_to_redo" => "没有可重做的操作",
        "status.nothing_to_undo" => "没有可撤销的操作",
        "status.open_run_details_first_enter_then_press_p_to_expand_secrets" => {
            "请先打开运行详情（Enter），再按 p 展开密钥"
        }
        "status.paste_works_inside_a_scenario" => "粘贴仅适用于场景内",
        "status.pending_command" => "待处理命令",
        "status.permission_sent_to_acp_agent" => "权限已发送给 ACP Agent...",
        "status.preview_closed" => "预览已关闭",
        "status.profile_not_found_for_editing" => "未找到要编辑的配置。",
        "status.project_picker_select_enter_open_esc_cancel" => {
            "项目选择：↑/↓ 选择 · Enter 打开 · Esc 取消"
        }
        "status.project_switch_canceled" => "项目切换已取消",
        "status.project_switch_needs_running_tasks_stopped_s_stop_esc_cancel" => {
            "切换项目前需停止运行中的任务：S 停止 · Esc 取消"
        }
        "status.project_owned_sessions_cannot_be_loaded_from_the_legacy_view" => {
            "属于项目的会话不能从旧版视图加载"
        }
        "status.project_owned_tasks_must_stop_before_switching" => "切换前必须停止属于该项目的任务",
        "status.queued_message_paused_configure_an_agent_then_send_a_message" => {
            "排队消息已暂停：请配置 Agent 后发送消息以继续"
        }
        "status.queued_message_restored_for_editing" => "排队消息已取回编辑",
        "status.removed_externally_deleted_feature_on_disk_run_evidence_reta" => {
            "已移除外部删除的功能；磁盘上的运行证据仍保留"
        }
        "status.requirement_changed_on_disk_unsaved_edits_kept" => {
            "需求在磁盘上已变更；未保存的编辑已保留"
        }
        "status.requirement_library_refreshed" => "需求库已刷新",
        "status.requirement_library_reloaded" => "需求库已重新加载",
        "status.requirement_link_is_stale_resolve_in_requirements_tab" => {
            "需求链接已失效 — 请在需求页处理"
        }
        "status.requirements_view_updated" => "需求视图已更新",
        "status.review_proposed_test_points_in_test_points_tab_5_then_press" => {
            "请在测试点页 [5] 审阅提议的测试点，然后按 c 继续生成"
        }
        "status.run_started" => "运行已开始",
        "status.already_showing_the_latest_run" => "已在最近一次运行",
        "status.no_older_runs_for_this_scenario" => "该场景没有更早的运行记录",
        "status.no_newer_runs_for_this_scenario" => "该场景没有更新的运行记录",
        "status.runner_already_active" => "运行器已在运行",
        "status.runner_exited_with_error" => "运行器异常退出",
        "status.runner_is_still_active_wait_for_its_owned_process_to_exit" => {
            "运行器仍在运行；请等待其所属进程退出"
        }
        "status.save_current_edits_and_finish_pending_work_before_switching" => {
            "切换功能前请保存当前编辑并完成待处理工作"
        }
        "status.saved_requirement_document" => "需求文档已保存",
        "status.saved_test_points" => "测试点已保存",
        "status.scenario_expanded" => "场景已展开",
        "status.scenario_folded" => "场景已折叠",
        "status.select_agent_move_enter_select_esc_close" => {
            "选择 Agent：↑↓ 移动 · Enter 选择 · Esc 关闭"
        }
        "status.select_a_feature_and_wait_for_it_to_load_before_editing" => {
            "请选择功能并等待加载完成后再编辑"
        }
        "status.select_a_feature_and_wait_for_it_to_load_before_running" => {
            "请选择功能并等待加载完成后再运行"
        }
        "status.select_a_requirement_document_to_set_its_iteration" => "请选择需求文档以设置迭代",
        "status.select_a_requirement_document_to_set_its_priority" => "请选择需求文档以设置优先级",
        "status.select_a_test_point_to_approve" => "请选择要批准的测试点",
        "status.select_a_test_point_to_reject" => "请选择要驳回的测试点",
        "status.select_non_empty_requirement_text_to_create_a_test_point" => {
            "请选择非空需求文本以创建测试点"
        }
        "status.select_step_keyword_enter_esc_cancel" => "选择步骤关键字（↑↓ Enter，Esc 取消）",
        "status.selected_teshi_native_remembered_for_new_sessions" => {
            "已选择 Teshi Native；将用于新会话"
        }
        "status.sending_mindmap_context_to_ai" => "正在向 AI 发送思维导图上下文...",
        "status.sending_message_to_ai" => "正在向 AI 发送消息...",
        "status.interrupting_and_sending" => "正在中断当前轮次并发送消息...",
        "status.daemon_session_not_ready" => "会话尚未就绪，请稍后重试",
        "status.sessions_for_the_active_project_sessions_legacy_shows_unassi" => {
            "当前项目的会话。旧版历史请用 /sessions legacy"
        }
        "status.showing_implemented_and_verified_requirements" => "正在显示已实现和已验证的需求",
        "status.showing_pending_requirements_only" => "仅显示未完成的需求",
        "status.showing_plaintext_secrets_p_to_hide" => "正在显示明文密钥（按 p 隐藏）",
        "status.step_cannot_move_further_down" => "步骤无法继续下移",
        "status.step_cannot_move_further_up" => "步骤无法继续上移",
        "status.step_copied" => "步骤已复制",
        "status.step_keyword_list_is_available_on_step_lines_only" => {
            "步骤关键字列表仅在步骤行可用"
        }
        "status.step_keyword_selection_canceled" => "已取消步骤关键字选择",
        "status.step_keyword_shortcuts_work_on_step_lines_only" => "步骤关键字快捷键仅在步骤行生效",
        "status.step_keyword_updated" => "步骤关键字已更新",
        "status.step_pasted" => "步骤已粘贴",
        "status.stop_requested_for_the_project_owned_runner_waiting_for_exit" => {
            "已请求停止项目运行器；正在等待退出"
        }
        "status.switched_back_to_strict_review_human_approval_required_resta" => {
            "已切回严格评审（需人工批准）。使用 /generate 重新开始以走评审流程。"
        }
        "status.switched_to_ai_tab" => "已切换到 AI 页",
        "status.switched_to_explore_tab" => "已切换到探索页",
        "status.switched_to_mindmap_tab" => "已切换到思维导图页",
        "status.switched_to_requirements_tab" => "已切换到需求页",
        "status.switched_to_test_points_tab" => "已切换到测试点页",
        "status.task_interrupted_retry_to_continue" => "任务已中断 — 使用 /retry 继续",
        "status.tasks_stopped_resolve_unsaved_state_before_switching" => {
            "任务已停止；请先处理未保存状态再切换"
        }
        "status.the_clipboard_holds_no_text_or_image" => "剪贴板中没有文本或图片",
        "status.the_project_directory_has_no_feature_files_add_one_to_begin" => {
            "项目目录中没有 .feature 文件。添加一个即可开始。"
        }
        "status.thinking_and_tool_details_toggled" => "已切换思考与工具详情",
        "status.chat_process_expanded" => "已展开本轮执行过程",
        "status.chat_process_collapsed" => "已折叠本轮执行过程",
        "status.no_foldable_chat_process" => "最近一轮没有可折叠的执行过程",
        "status.tool_call_limit_reached_requesting_final_response" => {
            "已达工具调用上限，正在请求最终回复…"
        }
        "status.type_a_project_directory_and_press_enter_to_open_it_esc_canc" => {
            "输入项目目录并按 Enter 打开；Esc 取消"
        }
        "status.type_q_w_wq_or_x" => "输入 q、w、wq 或 x",
        "status.unassigned_session_use_sessions_legacy_to_load_it_explicitly" => {
            "未分配会话：请用 /sessions legacy 显式加载"
        }
        "status.unknown_slash_command_try_new_exit_resume_retry_copy_copy_co" => {
            "未知斜杠命令。可尝试 /new、/exit、/resume、/retry、/copy、/copy-code、/models、/sessions、/project、/workspace、/approval、/agent、/preferences、/generate、/generate-direct、/review-strict、/continue"
        }
        "status.unlinked_requirement_from_current_project" => "已取消需求与当前项目的关联",
        "status.usage_acp_add_id_program_arg" => "用法：/acp add <id> [\"program\",\"arg\",...]",
        "status.usage_copy_n_where_n_is_a_positive_integer" => "用法：/copy [N]，N 为正整数",
        "status.usage_copy_code_n_where_n_is_a_positive_integer" => {
            "用法：/copy-code [N]，N 为正整数"
        }
        "status.usage_rename_title_rename_clear" => "用法：/rename <title> · /rename --clear",
        "status.usage_worktree_branch_path" => "用法：/worktree [<branch> [path]]",
        "status.vim_pending_command" => "Vim 待处理命令",
        "status.vim_pending_dd_delete" => "Vim 待处理：dd 删除",
        "status.vim_pending_gg_top" => "Vim 待处理：gg 顶部",
        "status.vim_pending_yy_yank" => "Vim 待处理：yy 复制",
        "status.waiting_for_project_owned_agent_backends_to_exit" => {
            "正在等待项目所属 Agent 后端退出"
        }
        "status.waiting_for_the_previous_agent_to_exit_before_loading_histor" => {
            "正在等待上一个 Agent 退出后再加载历史；Esc 取消"
        }
        "status.yanked_requirement_line" => "已复制需求行",
        "status.yanked_requirement_selection" => "已复制需求选区",
        "status.dd_to_delete" => "`dd` 删除",
        "status.yy_to_copy" => "`yy` 复制",
        "status.acp_registry_unavailable" => "ACP Registry 不可用：{error}",
        "status.acp_approval_preference_could_not_be_restored" => "无法恢复 ACP 审批偏好：{error}",
        "status.acp_install_failed" => "ACP 安装失败：{error}",
        "status.acp_installations_unavailable" => "ACP 安装信息不可用：{error}",
        "status.acp_storage_unavailable" => "ACP 存储不可用：{error}",
        "status.ai_applied_change_in" => "AI 已在 {arg1} 中应用变更“{arg0}”",
        "status.ai_applied_filter" => "AI 已应用筛选：{desc}",
        "status.ai_applied_highlight_rule_s" => "AI 已应用 {count} 条高亮规则",
        "status.ai_backend_unavailable" => "AI 后端不可用：{error}",
        "status.ai_created_file" => "AI 已创建文件：{file_name}",
        "status.ai_error" => "AI 错误：{error}",
        "status.ai_error_message" => "AI 错误：{message}",
        "status.ai_error_generic" => "AI 错误 — 请检查 TESHI_LLM_API_KEY 和网络连接。",
        "status.ai_response_received" => "已收到 AI 回复（{model}）",
        "status.ai_wants_to_y_accept_n_reject" => "AI 想要{arg0}。[Y] 接受 [N] 拒绝",
        "status.added_and_activated_profile" => "已添加并启用配置：{arg0}",
        "status.added_custom_acp_agent_use_agent_to_select_it" => {
            "已添加自定义 ACP Agent {name}。使用 /agent 选择。"
        }
        "status.advanced_to_scenario_planning_with_approved_test_point_s" => {
            "已进入场景规划，共批准 {arg0} 个测试点"
        }
        "status.agent_selected_but_preference_could_not_be_saved" => {
            "Agent 已选择，但偏好保存失败：{error}"
        }
        "status.approved_test_point" => "已批准测试点 {tp_id}",
        "status.batch_approved_test_point_s" => "已批量批准 {count} 个测试点",
        "status.cannot_derive_a_worktree_path_for_pass_one_explicitly" => {
            "无法为 {arg0} 推导 worktree 路径；请显式指定"
        }
        "status.cannot_open" => "无法打开 {noun}：{error}",
        "status.cannot_resolve_session_project" => "无法解析会话项目：{error}",
        "status.cannot_save_before_switching" => "切换前保存失败：{error}",
        "status.cannot_send_queued_message" => "无法发送排队消息：{error}",
        "status.change_summary_change_s_navigate_enter_jump_esc_close" => {
            "变更摘要 — {arg0} 项变更。↑↓ 导航，Enter 跳转，Esc 关闭。"
        }
        "status.closed" => "已关闭 {name}",
        "status.agent_settled" => "已收尾会话“{name}”",
        "status.agent_reopened" => "已恢复会话“{name}”",
        "status.cannot_settle_working" => "请等待当前任务运行结束后再收尾",
        "status.cannot_open_session_project" => "无法打开会话所属项目“{path}”：目录不存在",
        "status.context_compacted_message_s_summary_token_window" => {
            "上下文已压缩：{removed_count} 条消息 → 摘要（{arg0} token 窗口）"
        }
        "status.conversation_renamed_to" => "会话已重命名为“{title}”",
        "status.could_not_rename_conversation" => "无法重命名会话：{error}",
        "status.conversation_title_reset_to" => "会话标题已重置为“{arg0}”",
        "status.copied_code_block_line_s" => "已复制代码块（{lines} 行）",
        "status.copied_code_block_line_s_2" => "已复制代码块 {arg0}（{lines} 行）",
        "status.copied_message" => "已复制消息（{lines} 行）",
        "status.message_is_no_longer_available" => "该消息已不可用",
        "status.copied_last_assistant_response_s_to_clipboard" => {
            "已复制最近 {arg0} 条助手回复到剪贴板"
        }
        "status.copied_session_id" => "已复制会话 ID {id}",
        "status.copied_character_s" => "已复制 {arg0} 个字符",
        "status.copied_line_s" => "已复制 {line_count} 行",
        "status.clipboard_terminal_passthrough" => "已透传至终端剪贴板",
        "status.clipboard_terminal_too_large" => "超过 64 KiB，已跳过终端透传",
        "status.clipboard_terminal_unavailable" => "终端剪贴板透传不可用",
        "status.could_not_apply_acp_file_change" => "无法应用 ACP 文件变更：{error}",
        "status.could_not_checkpoint_project_a" => "无法检查点项目 A：{error}",
        "status.could_not_copy_to_clipboard" => "无法复制到剪贴板：{error}",
        "status.could_not_create_requirement" => "无法创建需求：{error}",
        "status.could_not_delete_requirement" => "无法删除需求：{error}",
        "status.could_not_prepare_project_b" => "无法准备项目 B：{error}",
        "status.could_not_reconnect_acp_for_profile" => "无法为配置 {arg0} 重连 ACP：{error}",
        "status.could_not_resolve_project" => "无法解析项目：{error}",
        "status.could_not_save_requirement" => "无法保存需求：{error}",
        "status.could_not_save_test_point" => "无法保存测试点：{error}",
        "status.created_agent" => "已创建 Agent {id}",
        "status.created_proposed_test_point" => "已创建待批准测试点 {id}",
        "status.created_requirement_document_md" => "已创建需求文档 {id}.md",
        "status.custom_acp_agent_failed" => "自定义 ACP Agent 失败：{error}",
        "status.cut_character_s" => "已剪切 {arg0} 个字符",
        "status.deleted_global_requirement" => "已删除全局需求 {document_id}",
        "status.deleted_profile" => "已删除配置：{name}",
        "status.deleted_session" => "已删除会话 {id}",
        "status.direct_no_review_generation_traceability_confirm_source_scop" => {
            "直接生成（免评审），可追溯性：{arg0} — 确认来源范围（Enter 确认 · Esc 取消 · i 修改迭代）"
        }
        "status.exploration_terminated_url_is_not_in_the_whitelist" => {
            "探索已终止：URL“{arg0}”不在白名单中"
        }
        "status.exploration_terminated_step_limit_exceeded" => "探索已终止：超过步骤上限（{arg0}）",
        "status.failed_to_activate_profile" => "启用配置失败：{e}",
        "status.failed_to_delete_profile" => "删除配置失败：{e}",
        "status.failed_to_delete_session" => "删除会话失败：{e}",
        "status.failed_to_reload" => "重新加载 {arg0} 失败：{err}",
        "status.failed_to_restore_generation_state" => "恢复生成状态失败：{e}",
        "status.failed_to_save_active_profile" => "保存当前配置失败：{e}",
        "status.failed_to_save_profile" => "保存配置失败：{e}",
        "status.feature_changed_on_disk_reload_enter_r_or_keep_local_esc_k" => {
            "功能在磁盘上已变更：{arg0}。重新加载 [Enter/r] 或保留本地 [Esc/k]。"
        }
        "status.feature_discovery_failed" => "功能发现失败：{error}",
        "status.feature_loading_failed" => "功能加载失败：{error}",
        "status.generation_paused" => "生成已暂停：{err}",
        "status.installed_use_agent_to_select_it" => "已安装 {arg0}。使用 /agent 选择。",
        "status.installing" => "正在安装 {arg0}...",
        "status.iteration_is_not_in_the_current_requirement_store_choose_ano" => {
            "迭代“{name}”不在当前需求库中；请选择其他范围"
        }
        "status.kept_local_buffer_for" => "已保留 {arg0} 的本地缓冲区",
        "status.llm_configured_model_base_url_provider" => {
            "LLM 已配置：model={arg0}，base_url={arg1}，provider={arg2}"
        }
        "status.llm_not_configured" => "LLM 未配置：{e}",
        "status.loaded_session_with_messages" => "已加载含 {arg0} 条消息的会话",
        "status.message_queued_unqueue_to_edit" => "消息已排队（{arg0}）— /unqueue 可编辑",
        "status.no_code_block_in_the_last_assistant_response" => {
            "最近一条助手回复中没有代码块 {arg0}"
        }
        "status.opened_requirement_excerpt_in" => "已在 {arg0} 中打开需求摘录",
        "status.opened_scenario_in" => "已在 {arg1} 中打开场景 {arg0}",
        "status.opened_in_the_system_viewer" => "已在系统查看器中打开 {noun}",
        "status.plaintext_expand_needs_a_running_api_sidecar" => {
            "展开明文需要运行中的 API sidecar：{err}"
        }
        "status.profile_has_no_api_key_set_one_or_use_teshi_llm_api_key" => {
            "配置“{arg0}”没有 API Key；请设置或使用 TESHI_LLM_API_KEY"
        }
        "status.profile_saved_but_failed_to_activate" => "配置已保存但启用失败：{e}",
        "status.project_directory_does_not_exist" => "项目目录不存在：{arg0}",
        "status.project_switch_could_not_continue" => "项目切换无法继续：{error}",
        "status.project_switch_stopped_owned_task_did_not_exit_within_s_proj" => {
            "项目切换已停止：所属任务未在 {arg0} 秒内退出；项目 A 仍处于活动状态"
        }
        "status.rejected_ai_change" => "已拒绝 AI 变更：{desc}",
        "status.rejected_test_point" => "已驳回测试点 {tp_id}",
        "status.reloaded_from_disk" => "已从磁盘重新加载：{arg0}",
        "status.requirement_library_refresh_failed" => "需求库刷新失败：{error}",
        "status.requirement_library_reload_failed" => "需求库重新加载失败：{error}",
        "status.requirement_scope" => "需求范围：{arg0}",
        "status.requirement_outside_workspace_switched_to_all" => {
            "该文档不属于当前工作区/项目，已切换至全部项目视图"
        }
        "status.issue_filter" => "需求筛选：{arg0}",
        "status.context_attached" => "已挂载上下文：{arg0}",
        "status.context_removed" => "已移除上下文：{arg0}",
        "status.mention_empty_last_fail" => "当前暂无失败记录",
        "status.mention_empty_source" => "{arg0} 中暂无可选项",
        "status.resumed_session_from_messages" => "已从 {arg0} 条消息恢复会话",
        "status.reused_blank_agent" => "已复用空白对话 {title}",
        "status.run_complete_passed_failed" => "运行完成：{passed} 通过，{failed} 失败",
        "status.run_complete_passed_failed_blocked" => {
            "运行完成：{passed} 通过，{failed} 失败，{blocked} 阻塞"
        }
        "status.run_not_started" => "运行未启动：{first_line}",
        "status.runner_error" => "运行器错误：{message}",
        "status.saved" => "已保存 {arg0}",
        "status.update_exit_requested" => "更新正在等待，Teshi 将退出以便替换文件",
        "status.selected_acp_agent_remembered_for_new_sessions" => {
            "已选择 ACP Agent {arg0}；将用于新会话"
        }
        "status.session_belongs_to_another_project" => "会话属于另一个项目：{arg0}",
        "status.settings_applied_but_not_saved" => "设置已应用但未保存：{error}",
        "status.step_keyword_set_to" => "步骤关键字已设为 {keyword}",
        "status.switched_project_but_recent_history_was_not_saved" => {
            "已切换项目，但最近记录未保存：{error}"
        }
        "status.switched_project" => "已切换项目：{arg0}",
        "status.switched_to_agent" => "已切换到 Agent：{arg0}",
        "status.switched_to_model" => "已切换到模型：{arg0}",
        "status.switched_to" => "已切换到 {arg0}",
        "status.jumped_to_attention_chat" => "已跳转到需关注会话：{arg0}",
        "status.jumped_to_attention_chat_more" => "已跳转到需关注会话：{arg0}（还有 {more} 个）",
        "status.no_attention_chat_waiting" => "暂无需要关注的会话",
        "status.unknown_auth_subcommand_try_auth_auth_add_auth_status_auth_r" => {
            "未知 auth 子命令：“{arg0}”。可尝试：auth、auth add、auth status、auth remove <provider>"
        }
        "status.unknown_command" => "未知命令：{other}",
        "status.unsaved_project_state_s_save_switch_d_discard_switch_esc_can" => {
            "未保存的项目状态：{arg0} · S 保存并切换 · D 放弃并切换 · Esc 取消"
        }
        "status.updated_profile" => "已更新配置：{arg0}",
        "status.view" => "视图：{arg0}",
        "status.workspace_has_a_single_member" => "工作区 {arg0} 只有一个目录",
        "status.worktree_not_created" => "未创建 worktree：{error}",
        "status.worktree_branch_cannot_be_empty" => "分支名不能为空",
        "status.worktree_created_and_entered" => "已创建并进入 worktree {label}（{path}）",
        "status.worktree_created_workspace_and_entered" => {
            "已创建并进入工作区 {workspace} 的 worktree {label}（{path}）"
        }
        "status.already_works_in_this_member_press_a_for_a_new_agent_in_anot" => {
            "{arg0} 已在此目录中工作；按 a 在其他目录中新建 Agent"
        }
        "status.belongs_to_no_workspace" => "{arg0} 不属于任何工作区",
        "status.is_already_installed_use_agent_to_select_it" => "{arg0} 已安装。使用 /agent 选择。",
        "status.now_works_in" => "{arg0} 现在工作于 {label}",
        "status.now_works_in_workspace_created_for_it" => {
            "{arg0} 现在工作于 {label}；已为其创建工作区 {arg1}"
        }
        "status.detail_with_error" => "{detail} — {error}",
        "status.images_attached" => "已附加 {count} 张图片",
        "status.opened_directory" => "已打开目录，共 {count} 个 Feature 文件",
        "status.undo" => "已撤销",
        "status.redo" => "已重做",
        "status.feature_refresh_requested" => {
            "已请求刷新 Feature；进行中的运行与未保存编辑会推迟同步"
        }
        _ => return None,
    })
}

/// Substitute `{name}` placeholders in one pass.
///
/// Substituted values are never re-scanned, so a session title that happens to
/// contain `{count}` stays literal instead of being replaced by a later pass.
pub fn fill(template: &str, pairs: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let Some(offset) = rest[start..].find('}') else {
            // Keep the unmatched brace and the remainder literal.
            out.push_str(&rest[start..]);
            return out;
        };
        let end = start + offset;
        let name = &rest[start + 1..end];
        match pairs.iter().find(|(key, _)| *key == name) {
            Some((_, value)) => out.push_str(value),
            None => out.push_str(&rest[start..=end]),
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Format one [`fill`] value for a status template.
///
/// Borrowing the value keeps field expressions such as `self.agent().title`
/// movable-free; the helper also avoids the `format!("{}", value)` pattern that
/// clippy flags as a useless format.
pub fn arg<T: std::fmt::Display + ?Sized>(value: &T) -> String {
    value.to_string()
}

/// Localized description for a slash command.
///
/// Returns `None` for commands the catalog does not know, so a caller can keep
/// its static English table entry instead of failing to render.
pub fn slash_description(name: &str) -> Option<&'static str> {
    let key = match name {
        "new" => "command.new",
        "help" => "command.help",
        "exit" => "command.exit",
        "resume" => "command.resume",
        "retry" => "command.retry",
        "copy" => "command.copy",
        "copy-code" => "command.copy-code",
        "auth" => "command.auth",
        "paste" => "command.paste",
        "details" => "command.details",
        "fold" => "command.fold",
        "unqueue" => "command.unqueue",
        "rename" => "command.rename",
        "models" => "command.models",
        "sessions" => "command.sessions",
        "project" => "command.project",
        "worktree" => "command.worktree",
        "workspace" => "command.workspace",
        "dir" => "command.dir",
        "approval" => "command.approval",
        "agent" => "command.agent",
        "acp" => "command.acp",
        "settings" => "command.settings",
        "preferences" => "command.preferences",
        "agent-profile" => "command.agent-profile",
        "generate" => "command.generate",
        "continue" => "command.continue",
        _ => return None,
    };
    Some(t(key))
}

/// Localized label for a persisted locale preference.
pub fn preference_label(preference: UiLocalePreference) -> &'static str {
    match preference {
        UiLocalePreference::System => t("settings.locale.system"),
        UiLocalePreference::En => t("settings.locale.en"),
        UiLocalePreference::ZhCn => t("settings.locale.zh_cn"),
    }
}

/// Localized label for a persisted TUI color theme preference.
pub fn theme_preference_label(preference: teshi_engine::UiThemePreference) -> &'static str {
    match preference {
        teshi_engine::UiThemePreference::Auto => t("settings.theme.auto"),
        teshi_engine::UiThemePreference::Dark => t("settings.theme.dark"),
        teshi_engine::UiThemePreference::Light => t("settings.theme.light"),
        teshi_engine::UiThemePreference::HighContrast => t("settings.theme.high_contrast"),
        teshi_engine::UiThemePreference::Ansi => t("settings.theme.ansi"),
        teshi_engine::UiThemePreference::NoColor => t("settings.theme.no_color"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chinese_catalog_covers_tabs_and_settings() {
        set_effective_locale(EffectiveUiLocale::ZhCn);
        assert_eq!(t("tab.requirements").trim(), "需求 [1]");
        assert_eq!(t("tab.ai").trim(), "灵犀 [3]");
        assert_eq!(t("tab.explore").trim(), "探索 [4]");
        assert_eq!(t("settings.ui_locale"), "界面语言");
        set_effective_locale(EffectiveUiLocale::En);
        assert_eq!(t("tab.requirements"), " Requirements [1] ");
        assert_eq!(t("tab.explore"), " Explore [4] ");
    }

    #[test]
    fn unknown_keys_fall_back_to_the_key() {
        set_effective_locale(EffectiveUiLocale::En);
        assert_eq!(t("missing.key"), "missing.key");
    }

    #[test]
    fn status_templates_fill_in_both_locales() {
        set_effective_locale(EffectiveUiLocale::ZhCn);
        assert_eq!(
            fill(t("status.ai_error"), &[("error", "boom")]),
            "AI 错误：boom"
        );
        assert_eq!(
            fill(
                t("status.run_complete_passed_failed"),
                &[("passed", "2"), ("failed", "1")]
            ),
            "运行完成：2 通过，1 失败"
        );
        set_effective_locale(EffectiveUiLocale::En);
        assert_eq!(
            fill(t("status.ai_error"), &[("error", "boom")]),
            "AI error: boom"
        );
        assert_eq!(
            fill(
                t("status.run_complete_passed_failed"),
                &[("passed", "2"), ("failed", "1")]
            ),
            "Run complete: 2 passed, 1 failed"
        );
    }

    #[test]
    fn fill_replaces_placeholders_in_one_pass() {
        assert_eq!(fill("{a}-{b}", &[("a", "1"), ("b", "2")]), "1-2");
        // Substituted values are not re-scanned for placeholders.
        assert_eq!(fill("{a}", &[("a", "{b}"), ("b", "2")]), "{b}");
        assert_eq!(fill("{missing}", &[]), "{missing}");
        assert_eq!(fill("plain", &[("a", "1")]), "plain");
        assert_eq!(fill("keep {unclosed", &[]), "keep {unclosed");
    }

    #[test]
    fn chinese_catalog_covers_action_bars_and_dialogs() {
        set_effective_locale(EffectiveUiLocale::ZhCn);
        for (key, expected) in [
            ("mode.normal", "[普通] "),
            ("tp.approve.key", " 批准 [a]"),
            ("explore.run.key", " 运行 [r]"),
            ("editor.hint.save", " 保存 [Ctrl+s] "),
            ("dialog.delete.confirm", "删除 [Enter/y]"),
            ("dialog.cancel.esc", "取消 [Esc]"),
            ("dialog.close.esc", "关闭 [Esc]"),
            ("req.new.doc.key", " 新建文档 [n]"),
            ("change_summary.title", "变更摘要"),
            ("features.title.search", "功能 [/] 搜索"),
            ("scenarios.title", "场景（{count}）"),
            ("sessions.title.legacy", " 旧版 / 未分配 · {count} "),
            ("age.minutes", "{n} 分钟前"),
            ("tp.tree.title", "测试点（{filter}）"),
            ("tp.field.expected", "预期结果"),
            ("model.field.name", "名称"),
            ("auth.active_id", "  当前 ID："),
            ("project.dirty.body", "需先处理未保存的项目状态。"),
            ("req.tree.status", "{scope} · {view} · 迭代：{iteration}"),
            ("req.priority.title", " 优先级：{value} "),
            ("agent.panel.select", " 为本次会话选择 Agent "),
            ("agent.profile.name", "  名称："),
            ("agent.tools.enabled", "已启用 {count} 个"),
            ("chat.panel.title", " AI 对话 "),
            ("chat.role.you", "你"),
            ("chat.queue.more", "Enter 继续排队 · Alt+Enter 立即发送"),
            ("chat.permission.reject", " 拒绝 [Esc]"),
            ("req.overlay.unsaved.title", "需求未保存"),
            ("req.overlay.tags.title", "{title} 的标签"),
            ("req.overlay.query.matches", "匹配 {count} 条需求"),
            ("req.overlay.folder.delete.many", "{n} 条需求回到 Inbox。"),
            ("req.overlay.scope.store", "需求库：{path}"),
            ("mode.input", "[输入] "),
            ("req.iteration.unassigned", "未分配"),
        ] {
            assert_eq!(t(key), expected, "{key}");
        }
        set_effective_locale(EffectiveUiLocale::En);
    }

    #[test]
    fn slash_descriptions_follow_the_locale() {
        set_effective_locale(EffectiveUiLocale::En);
        assert_eq!(
            slash_description("preferences"),
            Some(t("command.preferences"))
        );
        assert_eq!(slash_description("paste"), Some(t("command.paste")));
        assert_eq!(
            slash_description("generate"),
            Some("Start requirements → test points → scenarios generation")
        );
        assert_eq!(slash_description("not-a-command"), None);

        set_effective_locale(EffectiveUiLocale::ZhCn);
        assert_eq!(
            slash_description("preferences"),
            Some("Teshi 设置：界面语言与 AI 提示附加段")
        );
        assert_eq!(slash_description("continue"), Some("批准测试点后继续生成"));
        set_effective_locale(EffectiveUiLocale::En);
    }
}
